import { describe, it, expect } from "vitest";
import { splitByByteSpans } from "./spans";

const bytes = (s: string) => new TextEncoder().encode(s).length;

describe("splitByByteSpans", () => {
  it("counts bytes, not characters", () => {
    const before = "Café “Rue” 🏠: ";
    const quote = "the tenant’s rent";
    const text = `${before}${quote} is due.`;
    const start = bytes(before);
    expect(
      splitByByteSpans(text, [{ start, end: start + bytes(quote) }]),
    ).toEqual([
      { text: before, highlighted: false },
      { text: quote, highlighted: true },
      { text: " is due.", highlighted: false },
    ]);
  });

  it("gives the whole text back with no range or one past the end", () => {
    expect(splitByByteSpans("abc", [])).toEqual([
      { text: "abc", highlighted: false },
    ]);
    const pieces = splitByByteSpans("abc", [{ start: 1, end: 99 }]);
    expect(pieces.map((p) => p.text).join("")).toBe("abc");
    expect(splitByByteSpans("", [{ start: 0, end: 4 }])).toEqual([]);
  });
});
