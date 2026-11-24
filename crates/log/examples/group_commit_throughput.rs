//! Group commit throughput runner: `--writers` threads each commit one-row orders batches to a
//! [`GroupCommitLog`] in a fresh temp directory for `--seconds`, then print one line. The last
//! stdout line is `changes_per_sec=<n> commits=<c> syncs=<s> writers=<w> seconds=<t> sync=<mode>`,
//! so the durability mode is always printed beside the number.
//!
//!     cargo run --release -p facet-log --example group_commit_throughput -- \
//!         --writers 64 --seconds 5 --sync fsync

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use facet_core::{ChangeBatch, Lsn, Row, Value};
use facet_log::{CommitOptions, GroupCommitLog, LogError, SyncMode};

const USAGE: &str =
    "usage: group_commit_throughput [--writers N] [--seconds S] [--sync fsync|full]";

#[derive(Debug, PartialEq)]
struct Args {
    writers: u64,
    seconds: f64,
    sync: SyncMode,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args {
        writers: 64,
        seconds: 5.0,
        sync: SyncMode::Fsync,
    };
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it
            .next()
            .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))?;
        match flag.as_str() {
            "--writers" => {
                parsed.writers =
                    value.parse().ok().filter(|&n| n > 0).ok_or_else(|| {
                        format!("--writers needs a positive integer, got {value:?}")
                    })?
            }
            "--seconds" => {
                parsed.seconds = value
                    .parse::<f64>()
                    .ok()
                    .filter(|s| s.is_finite() && *s > 0.0)
                    .ok_or_else(|| format!("--seconds needs a positive number, got {value:?}"))?
            }
            "--sync" => {
                parsed.sync = match value.as_str() {
                    "fsync" => SyncMode::Fsync,
                    "full" => SyncMode::Full,
                    _ => return Err(format!("--sync must be fsync or full, got {value:?}")),
                }
            }
            _ => return Err(format!("unexpected argument {flag:?}\n{USAGE}")),
        }
    }
    Ok(parsed)
}

fn mode_name(sync: SyncMode) -> &'static str {
    match sync {
        SyncMode::Fsync => "fsync",
        SyncMode::Full => "full",
    }
}

/// The result line; `changes_per_sec` is commits / seconds (one change per commit).
fn result_line(commits: u64, syncs: u64, writers: u64, seconds: f64, sync: SyncMode) -> String {
    format!(
        "changes_per_sec={:.0} commits={commits} syncs={syncs} writers={writers} seconds={seconds:.3} sync={}",
        commits as f64 / seconds,
        mode_name(sync)
    )
}

/// One small change: one orders-table row (order_id, customer_id, product_id, quantity, price,
/// status), as a single-row batch.
fn order(id: u64) -> ChangeBatch {
    let mut batch = ChangeBatch::new(Lsn(0));
    batch.inserts.push(Row::new(vec![
        Value::Int(id as i64),
        Value::Int((id % 200_000) as i64),
        Value::Int((id % 20_000) as i64),
        Value::Int((id % 10 + 1) as i64),
        Value::Float(1.99 + (id % 500) as f64),
        Value::Str("paid".into()),
    ]));
    batch
}

struct Report {
    commits: u64,
    syncs: u64,
    seconds: f64,
}

/// A fresh directory under the system temp dir; removed on drop.
struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(args: &Args) -> Result<Report, LogError> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = TempDir(std::env::temp_dir().join(format!(
        "facet-group-commit-throughput-{}-{nanos}",
        std::process::id()
    )));
    let log = GroupCommitLog::open(
        &dir.0,
        CommitOptions {
            sync: args.sync,
            ..Default::default()
        },
    )?;
    let commits = AtomicU64::new(0);
    let start = Instant::now();
    let deadline = start + Duration::from_secs_f64(args.seconds);
    std::thread::scope(|s| -> Result<(), LogError> {
        let writers: Vec<_> = (0..args.writers)
            .map(|w| {
                let (log, commits) = (&log, &commits);
                s.spawn(move || -> Result<(), LogError> {
                    let mut i = 0;
                    while Instant::now() < deadline {
                        log.commit(&order(w << 40 | i))?;
                        commits.fetch_add(1, Ordering::Relaxed);
                        i += 1;
                    }
                    Ok(())
                })
            })
            .collect();
        for writer in writers {
            writer.join().expect("writer thread panicked")?;
        }
        Ok(())
    })?;
    let seconds = start.elapsed().as_secs_f64();
    let syncs = log.syncs();
    log.close()?;
    Ok(Report {
        commits: commits.into_inner(),
        syncs,
        seconds,
    })
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&raw) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("group_commit_throughput: {e}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(r) => {
            println!(
                "{}",
                result_line(r.commits, r.syncs, args.writers, r.seconds, args.sync)
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("group_commit_throughput: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(xs: &[&str]) -> Result<Args, String> {
        parse_args(&xs.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn defaults_are_64_writers_5_seconds_fsync() {
        assert_eq!(
            args(&[]).unwrap(),
            Args {
                writers: 64,
                seconds: 5.0,
                sync: SyncMode::Fsync
            }
        );
    }

    #[test]
    fn every_flag_is_read_in_any_order() {
        assert_eq!(
            args(&["--sync", "full", "--seconds", "0.5", "--writers", "8"]).unwrap(),
            Args {
                writers: 8,
                seconds: 0.5,
                sync: SyncMode::Full
            }
        );
        assert_eq!(args(&["--sync", "fsync"]).unwrap().sync, SyncMode::Fsync);
    }

    #[test]
    fn bad_arguments_are_errors() {
        for bad in [
            &["--writers"][..],
            &["--writers", "0"],
            &["--writers", "x"],
            &["--seconds", "0"],
            &["--seconds", "-1"],
            &["--seconds", "nan"],
            &["--sync", "none"],
            &["--bogus", "1"],
            &["extra"],
        ] {
            assert!(args(bad).is_err(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn the_result_line_has_the_exact_format() {
        assert_eq!(
            result_line(1_234_567, 7, 64, 5.0004, SyncMode::Fsync),
            "changes_per_sec=246894 commits=1234567 syncs=7 writers=64 seconds=5.000 sync=fsync"
        );
        assert_eq!(
            result_line(10, 3, 2, 2.0, SyncMode::Full),
            "changes_per_sec=5 commits=10 syncs=3 writers=2 seconds=2.000 sync=full"
        );
    }

    #[test]
    fn a_short_run_commits_and_reports_consistently() {
        let report = run(&Args {
            writers: 4,
            seconds: 0.2,
            sync: SyncMode::Fsync,
        })
        .unwrap();
        assert!(report.commits > 0 && report.syncs > 0 && report.syncs <= report.commits);
        assert!(report.seconds >= 0.2);
    }
}
