// AC-1: a torn write at the end of the newest segment (a flipped payload byte, a header cut after 7
// bytes, a payload cut halfway) is truncated on open; inspect reports exactly that cut first and
// changes nothing on disk.
// The assertions are in ac-1-torn-tail.rs; lr-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './lr-harness.mjs';

test('AC-1: a torn tail is reported by inspect and truncated by open', () => {
  runRustTest('ac-1-torn-tail.rs', 'ac_1_torn_tail', 1);
});
