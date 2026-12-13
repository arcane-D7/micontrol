#!/usr/bin/env node
/** Reject U+2014 in translation values and TypeScript user-facing text tokens. */
import { readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';
import ts from 'typescript';

const ROOT = path.resolve(import.meta.dirname, '..');
const DASH = String.fromCodePoint(0x2014);
const LOCALES = ['en', 'pt', 'es', 'fr'];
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

function visitSourceFiles(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const file = path.join(dir, entry.name);
    if (entry.isDirectory()) visitSourceFiles(file);
    else if (/\.tsx?$/.test(entry.name)) checkSourceFile(file);
  }
}

function checkSourceFile(file) {
  const text = readFileSync(file, 'utf8');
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
}

visitSourceFiles(path.join(ROOT, 'src'));
if (failures.length) {
  console.error(`Found U+2014 in ${failures.length} user-facing text location(s):`);
  for (const failure of failures) console.error(`  ${failure}`);
  process.exit(1);
}
console.log('No U+2014 found in i18n values or TypeScript text tokens.');
