import { describe, expect, it } from "vitest";
import { coverageLine, isComplete, pageRanges } from "./coverage";
import type { Coverage } from "@/types";

const base: Coverage = {
  page_count: 40,
  read_pages: [],
  windows_total: 3,
  windows_ok: 3,
  paged: true,
  complete: true,
};

describe("coverageLine", () => {
  it("says all pages when everything was read", () => {
    expect(coverageLine(base)).toBe("Read all 40 pages");
    expect(coverageLine({ ...base, page_count: 1 })).toBe("Read all 1 page");
  });

  it("lists the pages read on a part reading", () => {
    const part = { ...base, complete: false, read_pages: [1, 2, 3, 5, 7, 8] };
    expect(coverageLine(part)).toBe("Read pages 1-3, 5, 7-8 of 40");
  });

  it("says coverage is unknown for results made before it was recorded", () => {
    expect(coverageLine(null)).toBe("Coverage unknown");
    expect(coverageLine(undefined)).toBe("Coverage unknown");
    expect(isComplete(null)).toBe(false);
  });

  it("says which pages have no text and never calls that complete", () => {
    const c = {
      ...base,
      complete: false,
      read_pages: [1, 2, 3, 5, 6],
      empty_pages: [4],
      page_count: 6,
    };
    expect(coverageLine(c)).toBe(
      "Read pages 1-3, 5-6 of 6. Page 4 has no text; it may be a scan.",
    );
    expect(isComplete({ ...c, complete: true })).toBe(false);
  });

  it("handles text without pages", () => {
    expect(coverageLine({ ...base, paged: false })).toBe("Read the whole text");
    expect(coverageLine({ ...base, paged: false, complete: false })).toBe(
      "Read part of the text",
    );
  });

  it("merges ranges", () => {
    expect(pageRanges([3, 1, 2, 2])).toBe("1-3");
    expect(pageRanges([])).toBe("none");
  });
});
