// Port of legacy/swift/Binate/Views/ScriptEditorView.swift PythonSyntaxHighlighter.
// Produces a sorted list of non-overlapping highlight ranges. The caller
// renders tokens as coloured <span>s with the gaps between them as default
// text.

export type PyTokenType =
  | "string"
  | "comment"
  | "number"
  | "decorator"
  | "keyword"
  | "builtin";

export interface PyToken {
  start: number;
  end: number; // exclusive
  type: PyTokenType;
}

const KEYWORDS = new Set([
  "False", "None", "True", "and", "as", "assert", "async", "await",
  "break", "class", "continue", "def", "del", "elif", "else", "except",
  "finally", "for", "from", "global", "if", "import", "in", "is",
  "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
  "try", "while", "with", "yield",
]);

const BUILTINS = new Set([
  "print", "len", "range", "int", "str", "float", "list", "dict",
  "set", "tuple", "bool", "type", "isinstance", "hasattr", "getattr",
  "setattr", "open", "input", "enumerate", "zip", "map", "filter",
  "sorted", "reversed", "any", "all", "min", "max", "sum", "abs",
  "round", "repr", "super", "property", "staticmethod", "classmethod",
  "Exception", "ValueError", "TypeError", "KeyError", "IndexError",
  "RuntimeError", "StopIteration", "AttributeError", "ImportError",
  "FileNotFoundError", "OSError", "IOError",
]);

// Patterns must match the Swift regexes byte-for-byte.
const TRIPLE_DOUBLE = /"""[\s\S]*?"""/g;
const TRIPLE_SINGLE = /'''[\s\S]*?'''/g;
const DOUBLE_STRING = /"(?:[^"\\]|\\.)*"/g;
const SINGLE_STRING = /'(?:[^'\\]|\\.)*'/g;
const COMMENT = /#[^\n]*/g;
const DECORATOR = /@\w+/g;
const NUMBER =
  /\b(?:0[xXoObB][\da-fA-F_]+|\d[\d_]*\.?\d*(?:[eE][+-]?\d+)?)\b/g;
const WORD = /\b\w+\b/g;

function overlapsAny(
  start: number,
  end: number,
  ranges: Array<{ start: number; end: number }>,
): boolean {
  for (const r of ranges) {
    if (start < r.end && r.start < end) return true;
  }
  return false;
}

function collectMatches(
  source: string,
  re: RegExp,
  type: PyTokenType,
  protect: boolean,
  protectedRanges: Array<{ start: number; end: number }>,
  out: PyToken[],
) {
  re.lastIndex = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(source)) !== null) {
    const start = m.index;
    const end = start + m[0].length;
    if (end === start) {
      re.lastIndex++;
      continue;
    }
    if (overlapsAny(start, end, protectedRanges)) continue;
    out.push({ start, end, type });
    if (protect) protectedRanges.push({ start, end });
  }
}

/**
 * Tokenize `source` into non-overlapping highlight ranges. Unhighlighted
 * stretches are returned as gaps between consecutive tokens — the caller
 * fills them with default-coloured text.
 */
export function highlightPython(source: string): PyToken[] {
  const tokens: PyToken[] = [];
  const protectedRanges: Array<{ start: number; end: number }> = [];

  // 1. Triple-quoted strings first (greedy, highest priority).
  collectMatches(source, TRIPLE_DOUBLE, "string", true, protectedRanges, tokens);
  collectMatches(source, TRIPLE_SINGLE, "string", true, protectedRanges, tokens);

  // 2. Single-line strings (skip if overlapping a triple-quoted range).
  collectMatches(source, DOUBLE_STRING, "string", true, protectedRanges, tokens);
  collectMatches(source, SINGLE_STRING, "string", true, protectedRanges, tokens);

  // 3. Comments (also protect so keywords inside don't colour).
  collectMatches(source, COMMENT, "comment", true, protectedRanges, tokens);

  // 4. Decorators (don't protect — we just skip if already inside strings).
  collectMatches(source, DECORATOR, "decorator", false, protectedRanges, tokens);

  // 5. Numbers.
  collectMatches(source, NUMBER, "number", false, protectedRanges, tokens);

  // 6. Words → keyword or builtin classification.
  WORD.lastIndex = 0;
  let m: RegExpExecArray | null;
  while ((m = WORD.exec(source)) !== null) {
    const start = m.index;
    const end = start + m[0].length;
    if (end === start) {
      WORD.lastIndex++;
      continue;
    }
    if (overlapsAny(start, end, protectedRanges)) continue;
    const word = m[0];
    if (KEYWORDS.has(word)) {
      tokens.push({ start, end, type: "keyword" });
    } else if (BUILTINS.has(word)) {
      tokens.push({ start, end, type: "builtin" });
    }
  }

  // Sort and drop any tokens that overlap earlier (higher-priority) tokens.
  tokens.sort((a, b) => a.start - b.start || a.end - b.end);
  const deduped: PyToken[] = [];
  let lastEnd = -1;
  for (const t of tokens) {
    if (t.start < lastEnd) continue;
    deduped.push(t);
    lastEnd = t.end;
  }
  return deduped;
}
