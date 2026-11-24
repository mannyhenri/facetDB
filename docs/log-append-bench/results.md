# Log append throughput: results

Appends per second to one `GroupCommitLog` with 1, 8 and 64 writer threads, each append one
single-row orders batch (one small change), in **plain-fsync mode** (`SyncMode::Fsync`: survives a
process or OS crash, not power loss on macOS, because plain `fsync` does not flush the drive
cache). The default durability mode, `SyncMode::Full` (`F_FULLFSYNC`), is not measured here; on
this machine a full sync takes about 22 ms.

## Command

```sh
cargo bench -p facet-log --bench append_throughput
```

Benchmark: `crates/log/benches/append_throughput.rs` (group `log_append`, ids `writers/1`,
`writers/8`, `writers/64`; 256 appends per writer per iteration; 10 samples, 1 s warm-up, 3 s
measurement per id; one fresh log per sample in the system temp directory). appends/s = appends per
iteration (criterion `Throughput::Elements`) / criterion's mean time per iteration, read from
`target/criterion/log_append/writers/<n>/new/{benchmark,estimates}.json`, the same formula the
locked acceptance tests use.

The benchmark lives in `crates/log/benches`, not `crates/bench`: the dependency rules let
facet-bench depend only on facet-engine (and facet-core), so a direct facet-log edge would break
them.

## Environment

- Date: 2026-11-24, runs started 23:14:03, 23:14:21 and 23:14:37 UTC
- Commit: 5030c04 (benchmark code from eb0b5ce), clean tree, branch feature/log-append-bench
- Machine: Mac Pro (MacPro7,1), Intel Xeon W-3265M 2.70 GHz, 48 logical CPUs, 96 GiB, Apple
  PCIe SSD, macOS 26.7; rustc 1.94.0, `bench` profile (optimized)
- Load average (1 min) before each run: 4.85, 4.65, 4.35; after the last: 4.83
- Three consecutive invocations, warm cache, nothing else changed between them

## Results (appends/s, sync=fsync)

| Writers | Run 1 | Run 2 | Run 3 | **Median** |
|---|---|---|---|---|
| 1 | 19,628 | 19,342 | 19,107 | **19,342** |
| 8 | 106,505 | 106,973 | 106,083 | **106,505** |
| 64 | 301,010 | 290,239 | 302,113 | **301,010** |

Target: at least 200,000 small changes/s with 64 writers. **Met**: median 301,010 appends/s, and
every run is above it (lowest 290,239).

Mean time per iteration (95% confidence interval), 64 writers × 256 appends = 16,384 appends:
run 1 54.430 ms [53.455, 55.426], run 2 56.450 ms [53.039, 62.034], run 3 54.231 ms
[53.304, 55.268]. Run 2's wider interval is one slow sample; it still clears the target.

criterion's own printed estimates (`thrpt`, its typical-time estimate rather than the mean) agree
within a few percent: 64 writers 307.98, 277.32 and 304.21 Kelem/s.

## Reading the numbers

- 1 writer is bounded by one plain fsync per append (~19,000 syncs/s on this disk).
- 8 and 64 writers share each sync among the appends queued while the previous group was being
  written (group commit), so throughput grows with writers: about 5.5× at 8 and 15.6× at 64.
- The group-commit runner (`cargo run --release -p facet-log --example group_commit_throughput --
  --writers 64 --seconds 5 --sync fsync`) measured 285,526–320,546 changes/s on the same machine
  in earlier sessions; this benchmark agrees.
- These numbers are load-sensitive: under heavy contention the same runner has measured 36,821/s.
  Re-measure on a quiet machine before comparing.
