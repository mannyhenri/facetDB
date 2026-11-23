# Log records and segment files: plan

No Phase 2 plan doc exists (`docs/log-segments/plan.md`); the scope brief is the plan.

- Branch: `feature/log-segments` from `feature/progress-tracking` @ 75a2de7, because `main`
  (220a393) has neither `run_gates.sh` nor `scripts/record_gate.sh`.
- Work happens in `/Users/mannyhenri/code/facetDB` itself (NeonCore runs the locked tests here).
- Locked acceptance tests: `acceptance/log-segments/{ac-1..ac-4}*.{test.mjs,rs}` +
  `log-harness.mjs`, committed unchanged. AC-5 (sync before ack) is a checklist item for the
  independent reviewer; AC-6 is `./run_gates.sh 0`.

## Steps

1. **Commit the locked tests and this plan** unchanged.
2. **Failing unit tests in crates/log** (plus `proptest` as a dev-dependency from
   `[workspace.dependencies]`):
   - CRC32C check value `0xE3069283`, and plain CRC32 (`0xCBF43926`) is not accepted;
   - codec round trip for every Value kind, floats compared bitwise (NaN payloads, -0.0, ±inf);
   - malformed payloads return Err, never panic: unknown tag, truncated value, length past the end,
     invalid UTF-8, huge u32 lengths (no huge allocation), trailing bytes;
   - proptest: random batches round-trip;
   - LSNs keep counting across rotation; an empty batch round-trips;
   - a record larger than `segment_bytes` gets its own segment; rotation with a small size;
   - `create()` refuses a directory that already holds `.log` files, creates a missing one;
   - `read_segment` errors name the byte offset (and LSN when the header is readable).
3. **`crc` module**: table-driven CRC32C (reflected 0x82F63B78), `pub fn crc32c`.
4. **`codec` module**: encode/decode the ChangeBatch payload (inserts, updates, deletes), tags
   0..5 for Int, Float, Str, Bytes, Vector, Null; u32 lengths; checked arithmetic on every
   decoded length; trailing bytes are an error.
5. **`error` module**: `LogError` (Io, ChecksumMismatch, TruncatedRecord, BadPayload,
   DirectoryNotEmpty, plus TooLarge for values that do not fit a u32 length), Display +
   std::error::Error; variant names and messages contain "checksum" and "truncated" (the locked
   AC-3 matches on that text).
6. **`segment` module**: `SEGMENT_BYTES`, `LogWriter::{create, append}` (LSN assignment, rotation,
   `sync_data` before Ok, directory fsync after creating a segment), `read_segment`.
7. **lib.rs** re-exports; crate doc comment; simplify pass (`/ce-simplify-code`).
8. **Verify**: unit tests, the 4 locked tests one by one, `./run_gates.sh 0`, clippy, fmt.
9. **Build summary** `todos/log-segments/build-summary.md`, including the AC-5 evidence
   (file:line of every sync) for the independent reviewer.

## Not in this stage

Group commit, concurrent writers, last_durable/read_from, opening/recovery, crash test, benchmark,
segment deletion, the Phase 1 entry in run_gates.sh, Phase 4 review.
