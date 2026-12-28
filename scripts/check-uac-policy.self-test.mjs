import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { scanForbiddenUacApis, scanRustSources } from './check-uac-policy.mjs';

const root = mkdtempSync(path.join(os.tmpdir(), 'uac-policy-'));
const src = path.join(root, 'src-tauri', 'src');
mkdirSync(path.join(src, 'hw'), { recursive: true });
try {
  const forbidden = path.join(src, 'hw', 'background.rs');
  writeFileSync(forbidden, 'fn worker() { run_elevated("cmd", args); }\n');
  assert.deepEqual(scanRustSources(src, root, []), [
    { file: 'src-tauri/src/hw/background.rs', line: 1, function: 'worker' },
  ]);
  assert.deepEqual(scanForbiddenUacApis(src, root, []), []);
  writeFileSync(forbidden, 'fn worker() { ShellExecuteExW(&mut info); }\n');
  assert.deepEqual(scanForbiddenUacApis(src, root, []), [
    { file: 'src-tauri/src/hw/background.rs', line: 1, pattern: 'ShellExecuteExW' },
  ]);
  writeFileSync(forbidden, 'fn worker() { let verb = "runas"; }\n');
  assert.deepEqual(scanForbiddenUacApis(src, root, []), [
    { file: 'src-tauri/src/hw/background.rs', line: 1, pattern: 'runas' },
  ]);
  writeFileSync(
    forbidden,
    'fn worker() { run_elevated_no_prompt("a", args); run_elevated_strict("b", args); run_elevated_bridge_only("c", args); }\n',
  );
  assert.deepEqual(scanRustSources(src, root, []), []);
  assert.deepEqual(scanForbiddenUacApis(src, root, []), []);
  console.log('UAC policy self-test passed: forbidden elevation APIs rejected; non-UAC variants ignored.');
} finally {
  rmSync(root, { recursive: true, force: true });
}
