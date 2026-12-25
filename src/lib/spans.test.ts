import { describe, expect, it } from "vitest";
import { splitByByteSpans } from "./spans";

describe("splitByByteSpans", () => {
  it("highlights an ascii range", () => {
    const pieces = splitByByteSpans("abcdef", [{ start: 2, end: 4 }]);
    expect(pieces).toEqual([
      { text: "ab", highlighted: false },
      { text: "cd", highlighted: true },
      { text: "ef", highlighted: false },
    ]);
  });

  it("counts bytes, not characters, so text after an accent still lines up", () => {
    const text = "Café “Rue” — the tenant shall pay";
    const enc = new TextEncoder();
    const start = enc.encode("Café “Rue” — ").length;
    const end = enc.encode(text).length;
    const pieces = splitByByteSpans(text, [{ start, end }]);
    expect(pieces[1]).toEqual({
      text: "the tenant shall pay",
      highlighted: true,
    });
  });

  it("returns the text whole when nothing is highlighted", () => {
    expect(splitByByteSpans("abc", [])).toEqual([
      { text: "abc", highlighted: false },
    ]);
  });

  it("clamps ranges that run past the end", () => {
    const pieces = splitByByteSpans("abc", [{ start: 1, end: 99 }]);
    expect(pieces).toEqual([
      { text: "a", highlighted: false },
      { text: "bc", highlighted: true },
    ]);
  });
});
