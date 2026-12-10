# Log append throughput benchmark: build summary

Verdict: **done; Phase 1 closed.** Branch feature/log-append-bench (from feature/log-recovery, not
merged into main). Run log: `docs/log-append-bench/runlog.md`. Results:
`docs/log-append-bench/results.md`. Progress: `docs/progress/log-append-bench.md`.

## What was built

- `crates/log/benches/append_throughput.rs` (criterion, group `log_append`, ids `writers/1`,
  `writers/8`, `writers/64`): one iteration is 256 appends per writer, each a single-row orders
  batch; `Throughput::Elements(n × 256)`; `iter_custom` times only the appends; one
  `GroupCommitLog` per sample in `SyncMode::Fsync` in a fresh temp directory; 10 samples, 1 s
  warm-up, 3 s measurement. After each sample it asserts that every append it claims happened and
  is durable (`append_throughput.rs:86-87`), so the reported Elements cannot overstate the work.
- `crates/log/Cargo.toml`: `criterion.workspace = true` (dev) and `[[bench]] append_throughput`,
  `harness = false`. No change to facet-log source; no new dependency edge.
- `run_gates.sh`: phase 1 runs log-segments, group-commit, log-api, log-recovery and
  log-append-bench after the shared checks. README "Phase gates" and `scripts/run-gates.test.mjs`
  (phase 1 defined, phases 2-7 undefined, two new phase-1 tests) changed in the same commit.
- `PROGRESS.md`: `### Phase 1` gate entry and three decisions, via `scripts/record_gate.sh 1`.

## Results (`cargo bench -p facet-log --bench append_throughput`, sync=fsync)

Three runs at 5030c04, load 4.35-4.85, MacPro7,1 (Xeon W-3265M, 48 logical CPUs), macOS 26.7:

| Writers | Median appends/s | Runs |
|---|---|---|
| 1 | 19,342 | 19,628 / 19,342 / 19,107 |
| 8 | 106,505 | 106,505 / 106,973 / 106,083 |
| 64 | **301,010** | 301,010 / 290,239 / 302,113 |

Target ≥ 200,000 at 64 writers: met by the median and every run.

## Checks

- Locked AC-1 and AC-2 (`node --test acceptance/log-append-bench/...`): pass (eb0b5ce; again inside
  both phase 1 gate runs).
- AC-3 `./run_gates.sh 1`: exit 0, `phase 1: PASS`, 22 checks, cargo test 156 passed 0 failed
  (db6680d, and again inside record_gate.sh).
- `./run_gates.sh 0`: PASS. fmt, clippy -D warnings: clean. Every acceptance file one by one at
  eb0b5ce: 35/35. `node --test scripts/run-gates.test.mjs`: 18/18 (the two new tests fail against
  the old script).

## Commits

80d1fd3, eb0b5ce (benchmark), 08557a3 [T1]; 5030c04, d684dc7 [T2], 7aa2b9f; c20b513, db6680d (gate
definition), 3dfcce1 [T3], 7341f4f `Phase 1: gate passed`, plus this summary. Nothing pushed.

## Notes for review

- Locked AC-2 cannot tell from criterion's output whether Elements matches the appends really made
  (a one-thread mutant passed it when the tests were written). The benchmark's own assertions close
  that: the mutant now fails at `append_throughput.rs:86`.
- Throughput is load-sensitive on this Mac; the gate's throughput checks (group-commit AC-3 and
  log-append-bench AC-2) should run on a quiet machine.
- `SyncMode::Full` throughput is not measured (out of scope).
