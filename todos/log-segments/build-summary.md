# Log records and segment files: build summary

- Branch: `feature/log-segments` in `/Users/mannyhenri/code/facetDB`, base `feature/progress-tracking`
  @ 75a2de7 (main 220a393 has neither run_gates.sh nor scripts/record_gate.sh). Not pushed.
- Plan: `todos/log-segments/plan.md` (no Phase 2 plan doc; the scope brief is the plan).
- Commits: 00b813a (locked tests + plan), 1f638f6 (failing tests), 22643dd (crc), c928a68 (codec),
  8ee799a (LogError), 191716a (LogWriter, rotation, read_segment), ab5e359 (crate docs),
  15aac4e (simplify + lib.rs unit test).

## Pre-merge verification (at fa00a81)

- **Tests:** 176 passing / 0 failing. Rust: 106 (`cargo test --workspace`, summed by awk, including
  facet-log's 20). Node: 70 (all 22 acceptance files run alone, plus `scripts/*.test.mjs`; summed by
  script). Locked log-segments AC-1 to AC-4 pass 1/1 each; `./run_gates.sh 0` (AC-6): 20 PASS / 0 FAIL.
- **Type check:** clean. `cargo check --workspace --all-targets` exit 0; `node --check` on the 5
  log-segments `.mjs` files.
- **Lint:** clean. `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check`
  and `RUSTDOCFLAGS="-D warnings" cargo doc -p facet-log` all exit 0.
- **Coverage:** no percentage (no coverage tool; no project threshold). See the manual audit below:
  every codec arm is reached except overflow branches that only exist on 32-bit targets or need
  values over 4 GiB. The poisoned-writer and I/O-error paths need a failing disk.
- **Scope:** the locked files appear only in 00b813a; facet-log depends on facet-core only; no
  new external crates; `run_gates.sh` and the earlier features' code are untouched.
- **Review findings (non-blocking):**
  - P3 `crates/log/src/segment.rs:64`: a poisoned writer reports `LogError::Io(io::Error::other(..))`,
    so callers cannot tell "writer unusable after an earlier failure" from a fresh I/O error. A
    dedicated variant (e.g. `Poisoned`) would be clearer once Group commit or the Log API handles
    errors.
  - P3 `crates/log/src/segment.rs:126`: `read_segment` reads the whole segment into memory (up to
    64 MiB, more for a single oversize record). That is fine for these tests and for recovery, but
    `read_from` (Log API) will want a streaming reader.

## Results at 15aac4e (clean tree)

| Check | Result |
|---|---|
| Locked AC-1 `ac-1-record-format.test.mjs` | pass 1, fail 0 (1.6 s) |
| Locked AC-2 `ac-2-round-trip.test.mjs` | pass 1, fail 0 (1.7 s) |
| Locked AC-3 `ac-3-corruption.test.mjs` | pass 1, fail 0 (1.8 s) |
| Locked AC-4 `ac-4-rotation.test.mjs` | pass 1, fail 0 (4.5 s, 70 × 1 MiB appends) |
| AC-6 `./run_gates.sh 0` | exit 0, 20 PASS / 0 FAIL, `phase 0: PASS`; cargo test 106 passed, 0 failed |
| `cargo test -p facet-log` | 20 passed, 0 failed (16 integration in `tests/segments.rs`, 4 unit) |
| `cargo test --workspace` | 106 passed, 0 failed (summed by awk) |
| clippy `-D warnings`, `cargo fmt --check`, `cargo doc -D warnings` | clean |
| `cargo tree -p facet-log -e normal` | facet-log → facet-core only; no new external crates |

## AC-5 evidence for the independent reviewer (sync before ack)

`crates/log/src/segment.rs`:
- `append` (`:62-77`) returns `Ok(lsn)` (`:76`) only after `write_synced` returned Ok. On any error
  the writer is poisoned (`:72`) and later appends fail (`:63-67`), so no record can be written,
  and acknowledged, after a failed or partial one. The LSN advances only on success (`:75`).
- `write_synced` (`:81-103`): `file.write_all(record)` then `file.sync_data()` (`:101`) before
  returning Ok.
- A new segment is opened with `create_new` (`:91`), and its directory is fsynced
  (`File::open(&self.dir)?.sync_all()`, `:96`) before the first record is written.
- No other code path returns an LSN.

## Coverage audit (manual; no coverage tool, no threshold)

`crates/log/src/codec.rs`:
- encode arms `:66-91` (all six Value kinds): `every_value_kind_round_trips…`, `floats_round_trip…`,
  proptest, locked AC-1/AC-2.
- decode arms `:140-161`: the same round trips.
- `_ => unknown value tag` `:162`, past-end `:106`, invalid UTF-8 `:145`, trailing bytes `:42`:
  `malformed_payloads_are_bad_payload_errors`.
- Huge counts and lengths: `huge_lengths_and_counts_fail_without_allocating_them`, which checks
  the largest single allocation stays under 64 MiB with a tracking global allocator.
- Not reached on this 64-bit machine: `checked_mul` overflow `:153` and `usize::try_from` `:122`
  (only possible where usize is 32-bit), and `put_len` overflow `:48` (needs a > 4 GiB value).

`crates/log/src/segment.rs`:
- Rotation, the oversize record, no empty segments and lazy file creation: four tests in
  `tests/segments.rs` plus locked AC-4.
- `create` refusal: `create_makes_missing_directories…`.
- `read_segment` truncation, checksum and bad payload with offsets: four tests plus locked AC-3.
- Not reached by tests: the poisoned-writer path `:63-67,72` and I/O errors (they need a failing
  disk; the crash test feature is the natural home).

`crates/log/src/crc.rs`: the RFC 3720 vectors and the check value, in the unit and integration tests.

## Deviations from the brief and plan

1. Worked in the repo path, not `../log-segments-work` (stage focus).
2. Added a poisoned state to `LogWriter`: after a failed write or sync it refuses further appends.
   The brief did not ask for it, but without it a record could be acknowledged after a partial
   one. It is not tested, because that needs a failing disk.
3. `LogError::TooLarge(&'static str)` and `BadPayload { reason }`: one extra variant and field
   beyond the brief's list, for values that do not fit the u32 fields and to say why a payload
   is bad.
4. Codec tags are fixed as 0 Int, 1 Float, 2 Str, 3 Bytes, 4 Vector, 5 Null (the brief said "a
   one-byte tag"); `crates/log/tests/segments.rs` pins them.
5. `lib.rs` keeps a unit test (`segment_bytes_is_64_mib`): the locked cargo-workspace test requires
   a `#[test]` in every crate's `lib.rs`. The first gate run failed on this and the fix restored it.
6. The test step added a tracking global allocator to `tests/segments.rs` after a mutation check
   showed that pre-allocating from an untrusted count went unnoticed under macOS overcommit.
7. Simplify pass:
   - Applied: one record buffer (no payload copies), `f64`/`f32::to_le_bytes`/`from_le_bytes`,
     `Row::values()`, removed a dead `starts_empty` branch, built the truncation error in one
     place, and a why-comment on the directory fsync.
   - Skipped: a slicing-by-8 CRC (noise next to an fsync per append) and deleting an empty segment
     after a failed first write (the writer is poisoned; recovery owns damaged tails). The
     latter is documented in a comment.
8. No Phase 1 entry in `run_gates.sh`: the feature that closes Phase 1 adds it, including
   `log-segments`.
