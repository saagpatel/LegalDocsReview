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
});
