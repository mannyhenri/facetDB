// AC-1: appending a batch to a new log writes one record of length, CRC32C, LSN and payload to
// `00000000000000000001.log`, and facet_log::crc32c("123456789") = 0xE3069283.
// The assertions are in ac-1-record-format.rs; log-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './log-harness.mjs';

test('AC-1: one append writes [len, crc32c, lsn] + payload to the first segment', () => {
  runRustTest('ac-1-record-format.rs', 'ac_1_record_format', 2);
});
