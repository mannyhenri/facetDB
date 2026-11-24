// AC-3: damage that a torn write cannot explain (a bad record in an older segment, a missing
// segment, a checksum-valid record that does not decode) makes open and inspect refuse with
// LogError::CorruptLog, and nothing on disk changes.
// The assertions are in ac-3-refuse-older-damage.rs; lr-harness.mjs compiles it against crates/log.
import { test } from 'node:test';
import { runRustTest } from './lr-harness.mjs';

test('AC-3: damage outside the newest segment tail is refused and nothing changes', () => {
  runRustTest('ac-3-refuse-older-damage.rs', 'ac_3_refuse_older_damage', 1);
});
