#!/usr/bin/env node
/** Keep UAC-allowing elevation out of background Rust modules. */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const SRC = path.join(ROOT, 'src-tauri', 'src');
const ALLOW = path.join(ROOT, 'scripts', 'uac-policy-allowlist.json');

function walk(dir, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, out);
    else if (entry.name.endsWith('.rs')) out.push(full);
  }
  return out;
}

function functionAt(text, index) {
  const prefix = text.slice(0, index);
  const matches = [...prefix.matchAll(/\bfn\s+([A-Za-z_][A-Za-z0-9_]*)\s*(?:<[^>{}]*>)?\s*\(/g)];
  return matches.at(-1)?.[1] ?? null;
}

/** Return UAC-allowing helper calls outside commands and explicit exceptions. */
export function scanRustSources(srcDir, root, entries) {
  const allowed = new Set(entries.map((entry) => `${entry.file}#${entry.function}`));
  const violations = [];
  const call = /\brun_elevated\s*\(/g;
  for (const filePath of walk(srcDir)) {
    const text = fs.readFileSync(filePath, 'utf8');
    const rel = path.relative(root, filePath).replace(/\\/g, '/');
    if (rel.startsWith('src-tauri/src/commands/')) continue;
    call.lastIndex = 0;
    let match;
    while ((match = call.exec(text)) !== null) {
      if (text.slice(Math.max(0, match.index - 80), match.index).trimEnd().endsWith('fn')) continue;
      const fn = functionAt(text, match.index);
      if (allowed.has(`${rel}#${fn}`)) continue;
      violations.push({ file: rel, line: text.slice(0, match.index).split('\n').length, function: fn });
    }
  }
  return violations;
}

/** Rejects ShellExecuteExW and runas in Rust code; the exception list stays empty. */
export function scanForbiddenUacApis(srcDir, root, entries = []) {
  const allowed = new Set(entries.map((entry) => `${entry.file}#${entry.pattern}`));
  const violations = [];
  const forbidden = [
    ['ShellExecuteExW', /\bShellExecuteExW\b/g],
    ['runas', /\brunas\b/g],
  ];
  for (const filePath of walk(srcDir)) {
    const text = fs.readFileSync(filePath, 'utf8');
    const rel = path.relative(root, filePath).replace(/\\/g, '/');
    for (const [pattern, regex] of forbidden) {
      regex.lastIndex = 0;
      let match;
      while ((match = regex.exec(text)) !== null) {
        if (allowed.has(`${rel}#${pattern}`)) continue;
        violations.push({ file: rel, line: text.slice(0, match.index).split('\n').length, pattern });
      }
    }
  }
  return violations;
}

function main() {
  let policy;
  try {
    policy = JSON.parse(fs.readFileSync(ALLOW, 'utf8'));
  } catch (error) {
    console.error(`UAC policy allowlist could not be read: ${error.message}`);
    process.exit(1);
  }
  const entries = policy.entries ?? [];
  const invalid = entries.filter((entry) => !entry.file || !entry.function || !entry.reason);
  if (invalid.length) {
    console.error('UAC policy allowlist entries require file, function, and reason.');
    process.exit(1);
  }
  const violations = scanRustSources(SRC, ROOT, entries);
  const forbiddenApis = scanForbiddenUacApis(SRC, ROOT, policy.forbiddenApiAllowlist ?? []);
  if (violations.length || forbiddenApis.length) {
    console.error(`UAC policy FAILED (${violations.length + forbiddenApis.length} forbidden occurrence(s)):`);
    for (const item of violations) console.error(`  ${item.file}:${item.line} (${item.function ?? 'outside function'})`);
    for (const item of forbiddenApis) console.error(`  ${item.file}:${item.line} (forbidden ${item.pattern})`);
    process.exit(1);
  }
  console.log(`UAC policy OK: ${entries.length} explicit exception(s), no forbidden calls or APIs.`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
