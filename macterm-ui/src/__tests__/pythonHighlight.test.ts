import { describe, it, expect } from "vitest";
import { highlightPython } from "../utils/pythonHighlight";

function tok(source: string, text: string, type: string) {
  const idx = source.indexOf(text);
  return { start: idx, end: idx + text.length, type };
}

describe("highlightPython", () => {
  it("returns no tokens for empty source", () => {
    expect(highlightPython("")).toEqual([]);
  });

  it("tags keywords", () => {
    const src = "def foo(): pass";
    const tokens = highlightPython(src);
    expect(tokens).toContainEqual(tok(src, "def", "keyword"));
    expect(tokens).toContainEqual(tok(src, "pass", "keyword"));
  });

  it("tags builtins but not user identifiers", () => {
    const src = "print(len(items))";
    const tokens = highlightPython(src);
    expect(tokens).toContainEqual(tok(src, "print", "builtin"));
    expect(tokens).toContainEqual(tok(src, "len", "builtin"));
    expect(tokens.find((t) => t.type === "builtin" && t.start === src.indexOf("items")))
      .toBeUndefined();
  });

  it("tags double-quoted strings", () => {
    const src = 'x = "hello"';
    const tokens = highlightPython(src);
    expect(tokens).toContainEqual(tok(src, '"hello"', "string"));
  });

  it("tags triple-quoted strings across multiple lines", () => {
    const src = 'x = """a\nb\nc"""';
    const tokens = highlightPython(src);
    const strTok = tokens.find((t) => t.type === "string");
    expect(strTok).toBeDefined();
    expect(src.slice(strTok!.start, strTok!.end)).toBe('"""a\nb\nc"""');
  });

  it("does not tag keywords inside strings", () => {
    const src = '"def not_a_keyword"';
    const tokens = highlightPython(src);
    // Only one token — the string itself.
    expect(tokens).toHaveLength(1);
    expect(tokens[0].type).toBe("string");
  });

  it("tags comments until end of line", () => {
    const src = "x = 1  # def hello";
    const tokens = highlightPython(src);
    const commentTok = tokens.find((t) => t.type === "comment");
    expect(commentTok).toBeDefined();
    expect(src.slice(commentTok!.start, commentTok!.end)).toBe("# def hello");
    // def inside the comment should NOT be tagged as keyword.
    expect(tokens.find((t) => t.type === "keyword" && src.slice(t.start, t.end) === "def"))
      .toBeUndefined();
  });

  it("tags numbers including hex and exponent forms", () => {
    const src = "a = 0xFF\nb = 1_000\nc = 3.14e-2";
    const tokens = highlightPython(src);
    const numbers = tokens.filter((t) => t.type === "number");
    const texts = numbers.map((t) => src.slice(t.start, t.end));
    expect(texts).toContain("0xFF");
    expect(texts).toContain("1_000");
    expect(texts).toContain("3.14e-2");
  });

  it("tags decorators", () => {
    const src = "@staticmethod\ndef foo(): pass";
    const tokens = highlightPython(src);
    expect(tokens).toContainEqual(tok(src, "@staticmethod", "decorator"));
  });

  it("produces sorted non-overlapping tokens", () => {
    const src =
      'import os\n@app.route("/x")\ndef handler():\n    """doc"""\n    return 42\n';
    const tokens = highlightPython(src);
    let lastEnd = -1;
    for (const t of tokens) {
      expect(t.start).toBeGreaterThanOrEqual(lastEnd);
      expect(t.end).toBeGreaterThan(t.start);
      lastEnd = t.end;
    }
  });

  it("escaped quotes inside a string do not terminate it early", () => {
    const src = 'x = "a\\"b"';
    const tokens = highlightPython(src);
    const s = tokens.find((t) => t.type === "string");
    expect(s).toBeDefined();
    expect(src.slice(s!.start, s!.end)).toBe('"a\\"b"');
  });

  it("does not crash on weird inputs", () => {
    // Mostly a fuzz smoke — shouldn't throw or infinite-loop.
    const weird = "'''\n'''@@@\n\"\"\"\n\"\"\"1.2.3 def\n# hello\n\\";
    const tokens = highlightPython(weird);
    expect(Array.isArray(tokens)).toBe(true);
  });
});
