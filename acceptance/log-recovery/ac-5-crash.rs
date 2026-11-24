// AC-5: the Phase 1 crash test. 50 consecutive runs on one log directory (Fsync, 64 KiB segments
// so kills also land around rotations). Each run:
//   - re-executes this test binary as the child (test `crash_child_process`, env
//     FACET_CRASH_CHILD_DIR): it opens (recovering) the log and appends orders from 8 threads,
//     writing `acked <lsn> <id>` to stdout after each append returns Ok;
//   - the parent SIGKILLs the child once it has read K acknowledgements (K from a seeded xorshift;
//     K = 0, a kill right after spawn that can land during recovery, on runs 10, 20, ..., 50),
//     then reads the rest of the pipe (complete lines only);
//   - the parent reopens the log and checks: every acknowledged LSN <= last_durable(); read_from(1)
//     is exactly 1..=last_durable(); each acknowledged record holds the order the child wrote;
//     last_durable() >= the LSN the parent appended in the previous run; append →
//     last_durable() + 1; close is Ok.
// At least 45 of the 50 runs must see an acknowledgement. Replay with FACET_CRASH_SEED=<seed>.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs, thread};

use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{CommitOptions, GroupCommitLog, SyncMode};

const RUNS: u64 = 50;
const CHILD_THREADS: u64 = 8;
const SEGMENT_BYTES: u64 = 64 * 1024;
const CHILD_DIR_VAR: &str = "FACET_CRASH_CHILD_DIR";

fn order(id: u64) -> ChangeBatch {
    let mut b = ChangeBatch::new(Lsn(0));
    b.inserts.push(Row::new(vec![
        Value::Int(id as i64),
        Value::Int((id % 997) as i64),
        Value::Int((id % 89) as i64),
        Value::Int((id % 10 + 1) as i64),
        Value::Float(1.25 * (id % 400) as f64),
        Value::Str(["paid", "shipped", "delivered"][(id % 3) as usize].into()),
    ]));
    b
}

fn options() -> CommitOptions {
    CommitOptions { sync: SyncMode::Fsync, segment_bytes: SEGMENT_BYTES, ..Default::default() }
}

struct XorShift(u64);
impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// The child: a no-op unless re-executed by the parent with FACET_CRASH_CHILD_DIR set.
#[test]
fn crash_child_process() {
    let Ok(dir) = env::var(CHILD_DIR_VAR) else { return };
    let log = match GroupCommitLog::open(Path::new(&dir), options()) {
        Ok(log) => log,
        Err(e) => {
            println!("open-failed {e}");
            std::process::exit(3);
        }
    };
    let run: u64 = env::var("FACET_CRASH_RUN").unwrap().parse().unwrap();
    thread::scope(|s| {
        for t in 0..CHILD_THREADS {
            let log = &log;
            s.spawn(move || {
                for i in 0.. {
                    let id = (run << 40) | (t << 32) | i;
                    let lsn = log.append(&order(id)).expect("append in the child");
                    let mut out = std::io::stdout().lock();
                    writeln!(out, "acked {} {}", lsn.0, id).unwrap();
                    out.flush().unwrap();
                }
            });
        }
    });
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn every_acknowledged_write_survives_50_consecutive_sigkill_crashes() {
    if env::var(CHILD_DIR_VAR).is_ok() {
        return; // never run the parent inside a child
    }
    let seed = env::var("FACET_CRASH_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64 | 1);
    eprintln!("crash test seed: {seed} (replay with FACET_CRASH_SEED={seed})");
    let mut rng = XorShift(seed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = TempDir(env::temp_dir().join(format!("facet-lr-crash-{}-{nanos}", std::process::id())));
    let exe = env::current_exe().unwrap();

    let mut runs_with_acks = 0;
    let mut parent_appended = 0u64;
    for run in 1..=RUNS {
        let kill_after = if run % 10 == 0 { 0 } else { 1 + rng.next() % 3000 };
        let mut child = Command::new(&exe)
            .args(["--exact", "crash_child_process", "--nocapture", "--test-threads=1"])
            .env(CHILD_DIR_VAR, &dir.0)
            .env("FACET_CRASH_RUN", run.to_string())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn the child");
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel::<String>();
        let reader = thread::spawn(move || {
            // Only complete lines arrive here: read_line returns a final partial line without
            // its newline, which is dropped below.
            let mut r = BufReader::new(stdout);
            let mut line = String::new();
            while r.read_line(&mut line).map(|n| n > 0).unwrap_or(false) {
                if line.ends_with('\n') && tx.send(line.trim_end().to_string()).is_err() {
                    break;
                }
                line.clear();
            }
        });
        let mut lines = Vec::new();
        let mut acks = 0u64;
        while acks < kill_after {
            match rx.recv() {
                Ok(l) => {
                    if l.starts_with("acked ") {
                        acks += 1;
                    }
                    lines.push(l);
                }
                Err(_) => panic!("seed {seed}, run {run}: the child exited before it was killed; output: {lines:?}"),
            }
        }
        child.kill().expect("SIGKILL the child");
        child.wait().expect("reap the child");
        reader.join().unwrap();
        lines.extend(rx.try_iter());
        assert!(
            !lines.iter().any(|l| l.starts_with("open-failed")),
            "seed {seed}, run {run}: the child could not open the log: {lines:?}"
        );
        let acked: BTreeMap<u64, u64> = lines
            .iter()
            .filter_map(|l| l.strip_prefix("acked "))
            .map(|rest| {
                let mut it = rest.split(' ');
                (it.next().unwrap().parse().unwrap(), it.next().unwrap().parse().unwrap())
            })
            .collect();
        if !acked.is_empty() {
            runs_with_acks += 1;
        }

        let log = GroupCommitLog::open(&dir.0, options())
            .unwrap_or_else(|e| panic!("seed {seed}, run {run}: reopen after the crash failed: {e}"));
        let last = log.last_durable().0;
        assert!(last >= parent_appended, "seed {seed}, run {run}: last_durable {last} lost the parent's LSN {parent_appended}");
        if let Some((&max_acked, _)) = acked.last_key_value() {
            assert!(max_acked <= last, "seed {seed}, run {run}: acknowledged LSN {max_acked} > last_durable {last}");
        }
        let records: Vec<ChangeBatch> = log
            .read_from(Lsn(1))
            .expect("read_from")
            .map(|r| r.unwrap_or_else(|e| panic!("seed {seed}, run {run}: unreadable record: {e}")))
            .collect();
        let lsns: Vec<u64> = records.iter().map(|b| b.lsn.0).collect();
        assert_eq!(lsns, (1..=last).collect::<Vec<_>>(), "seed {seed}, run {run}: the log is gapless 1..=last_durable");
        for (&lsn, &id) in &acked {
            let mut expected = order(id);
            expected.lsn = Lsn(lsn);
            assert_eq!(records[lsn as usize - 1], expected, "seed {seed}, run {run}: acknowledged record {lsn} differs");
        }
        let next = log.append(&order(u64::MAX - run)).expect("append after recovery");
        assert_eq!(next, Lsn(last + 1), "seed {seed}, run {run}: appends continue at last_durable + 1");
        parent_appended = next.0;
        log.close().unwrap_or_else(|e| panic!("seed {seed}, run {run}: close failed: {e}"));
    }
    assert!(runs_with_acks >= 45, "seed {seed}: only {runs_with_acks} of {RUNS} runs saw an acknowledgement");
}
