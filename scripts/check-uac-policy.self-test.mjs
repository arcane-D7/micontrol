import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { scanRustSources } from './check-uac-policy.mjs';

const root = mkdtempSync(path.join(os.tmpdir(), 'uac-policy-'));
const src = path.join(root, 'src-tauri', 'src');
mkdirSync(path.join(src, 'hw'), { recursive: true });
try {
  const forbidden = path.join(src, 'hw', 'background.rs');
  writeFileSync(forbidden, 'fn worker() { run_elevated("cmd", args); }\n');
  assert.deepEqual(scanRustSources(src, root, []), [
    { file: 'src-tauri/src/hw/background.rs', line: 1, function: 'worker' },
  ]);
  writeFileSync(
    forbidden,
    'fn worker() { run_elevated_no_prompt("a", args); run_elevated_strict("b", args); run_elevated_bridge_only("c", args); }\n',
  );
  assert.deepEqual(scanRustSources(src, root, []), []);
  console.log('UAC policy self-test passed: forbidden call rejected; non-UAC variants ignored.');
} finally {
  rmSync(root, { recursive: true, force: true });
}
