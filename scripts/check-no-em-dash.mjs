#!/usr/bin/env node
/** Reject U+2014 in i18n values, TypeScript text tokens, and source comments. */
import { readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';
import ts from 'typescript';

const ROOT = path.resolve(import.meta.dirname, '..');
const DASH = String.fromCodePoint(0x2014);
const LOCALES = ['en', 'pt', 'es', 'fr'];
const COMMENT_ALLOWLIST = [];
const failures = [];

function checkJsonValue(value, file, keyPath = '') {
  if (typeof value === 'string') {
    const count = value.split(DASH).length - 1;
    if (count) failures.push(`${file}${keyPath ? `:${keyPath}` : ''}: ${count} occurrence(s)`);
  } else if (Array.isArray(value)) {
    value.forEach((item, index) => checkJsonValue(item, file, `${keyPath}[${index}]`));
  } else if (value && typeof value === 'object') {
    for (const [key, item] of Object.entries(value)) {
      checkJsonValue(item, file, keyPath ? `${keyPath}.${key}` : key);
    }
  }
}

for (const locale of LOCALES) {
  const file = path.join(ROOT, 'src', 'i18n', `${locale}.json`);
  checkJsonValue(JSON.parse(readFileSync(file, 'utf8')), path.relative(ROOT, file));
}

function checkComment(file, text, start, end) {
  const comment = text.slice(start, end);
  const count = comment.split(DASH).length - 1;
  if (!count) return;
  const line = text.slice(0, start).split('\n').length;
  const relative = path.relative(ROOT, file).replaceAll(path.sep, '/');
  const exception = COMMENT_ALLOWLIST.find((entry) => entry.file === relative && entry.line === line);
  if (!exception) failures.push(`${relative}:${line}: comment contains ${count} U+2014 occurrence(s)`);
}

function checkTypeScriptComments(file, text) {
  const scanner = ts.createScanner(ts.ScriptTarget.Latest, false, ts.LanguageVariant.Standard, text);
  for (let kind = scanner.scan(); kind !== ts.SyntaxKind.EndOfFileToken; kind = scanner.scan()) {
    if (kind === ts.SyntaxKind.SingleLineCommentTrivia || kind === ts.SyntaxKind.MultiLineCommentTrivia) {
      checkComment(file, text, scanner.getTokenPos(), scanner.getTextPos());
    }
  }
}

function checkCssComments(file, text) {
  scanNonCodeComments(file, text, false);
}

function checkRustComments(file, text) {
  scanNonCodeComments(file, text, true);
}

/// Rust string literals are user-visible text in this app: error messages,
/// protocol replies, log lines. A literal U+2014 or its escape forms
/// (`\u{2014}`, `\u2014`) must fail here, otherwise the gate only proves the
/// byte is absent from the source file while the runtime string still carries
/// the dash.
const RUST_DASH_ESCAPES = ['\\u{2014}', '\\u2014', '\\U00002014'];

function checkRustStrings(file, text) {
  let i = 0;
  while (i < text.length) {
    const isRaw = text.startsWith('r"', i) || text.startsWith('r#', i)
      || text.startsWith('br"', i) || text.startsWith('br#', i);
    if (isRaw) {
      const prefix = text.startsWith('br', i) ? 2 : 1;
      let quote = i + prefix;
      let hashes = 0;
      while (text[quote] === '#') { hashes += 1; quote += 1; }
      if (text[quote] === '"') {
        const terminator = `"${'#'.repeat(hashes)}`;
        const end = text.indexOf(terminator, quote + 1);
        const stop = end < 0 ? text.length : end;
        reportRustString(file, text, quote + 1, stop);
        i = end < 0 ? text.length : end + terminator.length;
        continue;
      }
    }
    if (text[i] === '"') {
      let j = i + 1;
      while (j < text.length) {
        if (text[j] === '\\') j += 2;
        else if (text[j] === '"') break;
        else j += 1;
      }
      reportRustString(file, text, i + 1, j);
      i = j + 1;
      continue;
    }
    // Skip line and block comments so a dash in prose is reported by
    // checkRustComments with the right rule, not twice.
    if (text.startsWith('//', i)) {
      const newline = text.indexOf('\n', i);
      i = newline < 0 ? text.length : newline;
      continue;
    }
    if (text.startsWith('/*', i)) {
      let depth = 1;
      i += 2;
      while (i < text.length && depth > 0) {
        if (text.startsWith('/*', i)) { depth += 1; i += 2; }
        else if (text.startsWith('*/', i)) { depth -= 1; i += 2; }
        else i += 1;
      }
      continue;
    }
    i += 1;
  }
}

function reportRustString(file, text, start, end) {
  const body = text.slice(start, end);
  const literal = body.split(DASH).length - 1;
  const escaped = RUST_DASH_ESCAPES.reduce(
    (total, needle) => total + body.split(needle).length - 1,
    0,
  );
  if (!literal && !escaped) return;
  const line = text.slice(0, start).split('\n').length;
  const relative = path.relative(ROOT, file).replaceAll(path.sep, '/');
  const detail = [literal ? `${literal} literal` : null, escaped ? `${escaped} escape` : null]
    .filter(Boolean)
    .join(' + ');
  failures.push(`${relative}:${line}: string literal contains U+2014 (${detail})`);
}

function scanNonCodeComments(file, text, rust) {
  let i = 0;
  while (i < text.length) {
    if (rust && (text.startsWith('r"', i) || text.startsWith('r#', i) || text.startsWith('br"', i) || text.startsWith('br#', i))) {
      const prefix = text.startsWith('br', i) ? 2 : 1;
      let quote = i + prefix;
      while (text[quote] === '#') quote += 1;
      if (text[quote] === '"') {
        const terminator = `"${'#'.repeat(quote - i - prefix)}`;
        const end = text.indexOf(terminator, quote + 1);
        i = end < 0 ? text.length : end + terminator.length;
        continue;
      }
    }
    if (text[i] === '"' || (!rust && text[i] === "'")) {
      const quote = text[i++];
      while (i < text.length) {
        if (text[i] === '\\') i += 2;
        else if (text[i++] === quote) break;
      }
      continue;
    }
    if (rust && text[i] === "'") {
      let end = i + 1;
      if (text[end] === '\\') {
        end += 1;
        while (end < text.length && end - i < 12 && text[end] !== "'" && text[end] !== '\n') end += 1;
        if (text[end] === "'") { i = end + 1; continue; }
      } else if (end < text.length && text[end] !== "'" && text[end] !== '\n' && text[end + 1] === "'") {
        i = end + 2;
        continue;
      }
    }
    if (rust && text.startsWith('//', i)) {
      const start = i;
      const newline = text.indexOf('\n', i);
      i = newline < 0 ? text.length : newline;
      checkComment(file, text, start, i);
      continue;
    }
    if (text.startsWith('/*', i)) {
      const start = i;
      let depth = 1;
      i += 2;
      while (i < text.length && depth > 0) {
        if (rust && text.startsWith('/*', i)) { depth += 1; i += 2; }
        else if (text.startsWith('*/', i)) { depth -= 1; i += 2; }
        else i += 1;
      }
      checkComment(file, text, start, i);
      continue;
    }
    i += 1;
  }
}

function visitSourceFiles(dir, extension, check) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const file = path.join(dir, entry.name);
    if (entry.isDirectory()) visitSourceFiles(file, extension, check);
    else if (entry.isFile() && entry.name.endsWith(extension)) check(file, readFileSync(file, 'utf8'));
  }
}

function checkTypeScript(file, text) {
  const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true);
  function visit(node) {
    const isTextToken =
      ts.isStringLiteralLike(node) ||
      ts.isTemplateHead(node) ||
      ts.isTemplateMiddle(node) ||
      ts.isTemplateTail(node) ||
      ts.isJsxText(node) ||
      ts.isRegularExpressionLiteral(node);
    if (isTextToken && node.text.includes(DASH)) {
      const { line } = source.getLineAndCharacterOfPosition(node.getStart(source));
      failures.push(`${path.relative(ROOT, file)}:${line + 1}: text token contains U+2014`);
    }
    ts.forEachChild(node, visit);
  }
  visit(source);
  checkTypeScriptComments(file, text);
}

visitSourceFiles(path.join(ROOT, 'src'), '.ts', checkTypeScript);
visitSourceFiles(path.join(ROOT, 'src'), '.tsx', checkTypeScript);
visitSourceFiles(path.join(ROOT, 'src'), '.css', checkCssComments);
const rustSource = path.join(ROOT, 'src-tauri', 'src');
try {
  visitSourceFiles(rustSource, '.rs', (file, text) => {
    checkRustComments(file, text);
    checkRustStrings(file, text);
  });
} catch (error) {
  if (error.code !== 'ENOENT') throw error;
}

if (failures.length) {
  console.error(`Found U+2014 in ${failures.length} source location(s):`);
  for (const failure of failures) console.error(`  ${failure}`);
  process.exit(1);
}
console.log('No U+2014 found in i18n values, TypeScript text tokens, or source comments.');
