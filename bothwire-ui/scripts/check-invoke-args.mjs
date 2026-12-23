#!/usr/bin/env node
// UI-to-Rust contract check — every `invoke()` has to name a registered command
// and pass the arguments that command takes (gh #356).
//
// Tauri matches arguments by name and rejects the call when one is missing.
// Nothing else notices: tsc types the arguments as a loose record, and unit
// tests mock `invoke`, so they accept whatever the page sends. Two bugs shipped
// that way: `log_start` was sent `format` instead of `timestamped` (gh #265),
// and `update_settings` was sent `settings` instead of `newSettings`, so no
// setting was ever saved.
//
// What is compared with the `#[tauri::command]` signatures:
//
//   - App code: each `invoke()`. TypeScript's checker supplies the command name
//     and the argument names, so `const cmd = router ? "a" : "b"` and spreads
//     are covered. A call it cannot resolve is an error, not a skip.
//   - Tests: the arguments in `invoke(…)` and `toHaveBeenCalledWith(…)`, and in
//     the browser mocks (`devMocks.ts`) the arguments each handler reads.
//     Unknown names only: a test may leave arguments out.
//
// Usage: node scripts/check-invoke-args.mjs [bothwire-ui directory]

import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

const root = resolve(process.argv[2] ?? join(dirname(fileURLToPath(import.meta.url)), '..'));

const filesUnder = (dir, pattern) =>
  readdirSync(join(root, dir), { recursive: true })
    .map((f) => join(root, dir, f))
    .filter((f) => pattern.test(f));

const errors = [];

// ── Rust: command name → its arguments ──────────────────────────────────────

/** Parameter types Tauri fills in itself. A `Channel` is not one: the page sends it. */
const INJECTED = /^(tauri::)?(ipc::)?(State|AppHandle|Window|Webview|WebviewWindow|Request|CommandScope|GlobalScope)\b/;

const camelCase = (s) => s.replace(/_+([a-z0-9])/g, (_, c) => c.toUpperCase());

/** Split at commas that are not inside brackets. */
function splitTopLevel(s) {
  const parts = [''];
  let depth = 0;
  for (const c of s) {
    if ('<([{'.includes(c)) depth++;
    if ('>)]}'.includes(c)) depth--;
    if (c === ',' && depth === 0) parts.push('');
    else parts[parts.length - 1] += c;
  }
  return parts.map((p) => p.trim()).filter(Boolean);
}

/** The text from `start` up to the bracket that closes the one before it. */
function untilClosed(s, start, open, close) {
  let depth = 1;
  let i = start;
  for (; i < s.length && depth > 0; i++) depth += (s[i] === open) - (s[i] === close);
  return s.slice(start, i - 1);
}

/** command → Map(argument name → required?) */
const commands = new Map();
const registered = new Set();

for (const file of filesUnder('src-tauri/src', /\.rs$/)) {
  // Without comments (they hold brackets and commented-out code) and without
  // the test module (it may register commands the app does not).
  const source = readFileSync(file, 'utf8')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/\/\/[^\n]*/g, '')
    .split(/#\[cfg\(test\)\]\s*mod\s+\w+\s*\{/)[0];

  for (const m of source.matchAll(/generate_handler!\s*\[/g)) {
    for (const path of splitTopLevel(untilClosed(source, m.index + m[0].length, '[', ']'))) {
      registered.add(path.split('::').pop());
    }
  }

  const signature =
    /#\[(?:tauri::)?command\b([^\]]*)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)\s*(?:<[^>]*>)?\s*\(/g;
  for (const m of source.matchAll(signature)) {
    const args = new Map();
    for (const param of splitTopLevel(untilClosed(source, m.index + m[0].length, '(', ')'))) {
      const [, name, type] = param.match(/^(?:#\[[^\]]*\]\s*)*(?:mut\s+)?(\w+)\s*:\s*([\s\S]+)$/) ?? [];
      if (!name || INJECTED.test(type)) continue;
      args.set(m[1].includes('snake_case') ? name : camelCase(name), !/^(std::option::)?Option\b/.test(type));
    }
    commands.set(m[2], args);
  }
}

if (commands.size === 0 || registered.size === 0) {
  console.error(`✗ found no Tauri commands under ${join(root, 'src-tauri/src')} — this script can no longer read them`);
  process.exit(1);
}

const signatureOf = (cmd) =>
  `${cmd}(${[...commands.get(cmd)].map(([name, required]) => (required ? name : `${name}?`)).join(', ')})`;

// ── TypeScript ──────────────────────────────────────────────────────────────

const program = ts.createProgram(filesUnder('src', /\.tsx?$/), {
  strict: true,
  noEmit: true,
  skipLibCheck: true,
  jsx: ts.JsxEmit.Preserve,
  target: ts.ScriptTarget.ES2022,
  module: ts.ModuleKind.ESNext,
  moduleResolution: ts.ModuleResolutionKind.Bundler,
});
const checker = program.getTypeChecker();

const calleeName = (call) =>
  ts.isPropertyAccessExpression(call.expression) ? call.expression.name.text : call.expression.getText();

function report(node, message) {
  const file = node.getSourceFile();
  const { line } = file.getLineAndCharacterOfPosition(node.getStart());
  errors.push(`${relative(root, file.fileName).split(sep).join('/')}:${line + 1} ${message}`);
}

function checkUnknown(node, cmd, names) {
  const unknown = names.filter((n) => !commands.get(cmd).has(n));
  if (unknown.length) report(node, `unknown argument ${unknown.join(', ')} — the command is ${signatureOf(cmd)}`);
}

/** The local names `invoke` is imported under. */
function invokeNames(file) {
  const names = new Set();
  for (const s of file.statements) {
    if (!ts.isImportDeclaration(s) || s.moduleSpecifier.text !== '@tauri-apps/api/core') continue;
    const bindings = s.importClause?.namedBindings;
    if (!bindings || !ts.isNamedImports(bindings)) continue;
    for (const e of bindings.elements) {
      if ((e.propertyName ?? e.name).text === 'invoke') names.add(e.name.text);
    }
  }
  return names;
}

const constituents = (type) => (type.isUnion() ? type.types : [type]);

let calls = 0;

function checkInvoke(call) {
  calls++;
  const [cmdArg, argsArg] = call.arguments;
  const names = cmdArg ? constituents(checker.getTypeAtLocation(cmdArg)) : [];
  if (!names.length || !names.every((t) => t.isStringLiteral())) {
    report(call, 'cannot tell which command this calls: give it a literal, or a const chosen from literals');
    return;
  }
  const argTypes = argsArg ? constituents(checker.getTypeAtLocation(argsArg)) : [null];
  for (const cmd of names.map((t) => t.value)) {
    if (cmd.startsWith('plugin:')) continue;
    if (!commands.has(cmd)) {
      report(call, `${cmd}: no such command`);
      continue;
    }
    if (!registered.has(cmd)) {
      report(call, `${cmd} is not in generate_handler![], so the call fails`);
    }
    for (const type of argTypes) {
      if (type && (type.flags & ts.TypeFlags.Any || type.getStringIndexType())) {
        report(call, `cannot tell which arguments this passes to ${cmd}: pass an object with known keys`);
        continue;
      }
      const passed = type ? checker.getPropertiesOfType(type) : [];
      checkUnknown(call, cmd, passed.map((p) => p.name));
      const sure = new Set(passed.filter((p) => !(p.flags & ts.SymbolFlags.Optional)).map((p) => p.name));
      const missing = [...commands.get(cmd)].filter(([n, required]) => required && !sure.has(n)).map(([n]) => n);
      if (missing.length) report(call, `missing argument ${missing.join(', ')} — the command is ${signatureOf(cmd)}`);
    }
  }
}

const literalKeys = (object) =>
  object.properties.filter((p) => p.name && !ts.isComputedPropertyName(p.name)).map((p) => p.name.text);

/** `invoke("cmd", {…})`, `toHaveBeenCalledWith("cmd", {…})`, or with `expect.objectContaining({…})`. */
function checkTestCall(call) {
  if (!/^(\w*invoke|toHaveBeen\w*CalledWith)$/i.test(calleeName(call))) return;
  const at = call.arguments.findIndex((a) => ts.isStringLiteral(a) && commands.has(a.text));
  let args = call.arguments[at + 1];
  if (at < 0 || !args) return;
  if (ts.isCallExpression(args) && calleeName(args) === 'objectContaining') args = args.arguments[0];
  if (args && ts.isObjectLiteralExpression(args)) checkUnknown(args, call.arguments[at].text, literalKeys(args));
}

/** `cmd: (args) => … args.name …` in the browser mocks. */
function checkMockHandler(property) {
  const cmd = property.name.text;
  const handler = property.initializer;
  if (!commands.has(cmd) || !ts.isArrowFunction(handler) || !handler.parameters[0]) return;
  const param = handler.parameters[0].name.getText();
  const visit = (node) => {
    if (ts.isPropertyAccessExpression(node) && node.expression.getText() === param) {
      checkUnknown(node, cmd, [node.name.text]);
    }
    ts.forEachChild(node, visit);
  };
  visit(handler.body);
}

for (const file of program.getSourceFiles()) {
  if (!resolve(file.fileName).startsWith(join(root, 'src') + sep)) continue;
  const isTest = /\/__tests__\//.test(file.fileName);
  const isMock = /\/devMocks\.ts$/.test(file.fileName);
  const invokes = invokeNames(file);
  const visit = (node) => {
    if (ts.isCallExpression(node)) {
      if (isTest) checkTestCall(node);
      else if (invokes.has(node.expression.getText())) checkInvoke(node);
    }
    if (isMock && ts.isPropertyAssignment(node)) checkMockHandler(node);
    ts.forEachChild(node, visit);
  };
  visit(file);
}

if (calls === 0) errors.push(`found no invoke() calls under ${join(root, 'src')}: this script can no longer read them`);

if (errors.length) {
  console.error('✗ invoke() calls do not match the Rust commands:');
  for (const e of errors) console.error(`  - ${e}`);
  process.exit(1);
}

console.log(`✓ invoke contract: ${calls} calls match ${commands.size} Rust commands`);
