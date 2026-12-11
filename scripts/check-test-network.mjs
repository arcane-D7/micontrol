#!/usr/bin/env node
/**
 * Test network isolation gate.
 *
 * Windows raises a firewall prompt for every new executable that binds a
 * wildcard socket. Rust test binaries get a new hash on every build, so a
 * single `0.0.0.0` bind in a test module produces a fresh prompt on every
 * `cargo test`. Tests must use loopback, or be explicitly ignored/opt-in.
 *
 * This gate scans the `#[cfg(test)]` tail of every Rust source file and fails
 * on an actual bind to `0.0.0.0` or `[::]`. Comments are stripped first so the
 * explanatory comments in the discovery modules do not trip it.
 */
import { readdirSync, readFileSync, statSync } from 'node:fs';
import path from 'node:path';
import process from 'node:process';

const ROOT = path.resolve(import.meta.dirname, '..');
const SRC = path.join(ROOT, 'src-tauri', 'src');

function walk(dir) {
  const out = [];
  for (const entry of readdirSync(dir)) {
    const full = path.join(dir, entry);
    const st = statSync(full);
    if (st.isDirectory()) out.push(...walk(full));
    else if (entry.endsWith('.rs')) out.push(full);
  }
  return out;
}

function stripComments(text) {
  return text
    .replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, ' '))
    .replace(/\/\/[^\n]*/g, '');
}

const offenders = [];
let modules = 0;

for (const file of walk(SRC)) {
  const source = readFileSync(file, 'utf8');
  const marker = source.indexOf('#[cfg(test)]');
  if (marker < 0) continue;
  modules += 1;
  const before = source.slice(0, marker);
  const baseLine = before.split('\n').length;
  const testCode = stripComments(source.slice(marker));
  const lines = testCode.split('\n');
  lines.forEach((line, i) => {
    if (/\bbind\b/.test(line) && /0\.0\.0\.0|\[::\]/.test(line)) {
      offenders.push(`${path.relative(ROOT, file)}:${baseLine + i}: ${line.trim()}`);
    }
  });
}

if (offenders.length > 0) {
  console.error('test-network: wildcard bind found in test code.');
  console.error('Use loopback (127.0.0.1/[::1]) or gate the live test behind');
  console.error('MI_ALLOW_LIVE_LAN_TESTS=1 and #[ignore].');
  for (const line of offenders) console.error(`  ${line}`);
  process.exit(1);
}

console.log(`test-network: ok (${modules} test modules scanned)`);
