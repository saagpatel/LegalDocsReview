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

  it("never calls text without pages complete", () => {
    const unpaged = { ...base, paged: false };
    expect(coverageLine(unpaged)).toBe(
      "Read the stored text; pages could not be checked",
    );
    expect(isComplete(unpaged)).toBe(false);
    expect(
      coverageLine({
        ...unpaged,
        complete: false,
        windows_ok: 1,
        windows_total: 2,
      }),
    ).toBe("Read part of the stored text; pages could not be checked");
  });

  it("names thin pages, cut edges and notes", () => {
    const c = {
      ...base,
      complete: false,
      page_count: 3,
      read_pages: [1, 2, 3],
      thin_pages: [2],
      split_edges: [1],
      notes: ["The effective date differs between parts of the contract"],
    };
    expect(coverageLine(c)).toBe(
      "Read pages 1-3 of 3. Page 2 has very little text; it may be a scan. A clause running over the edge after page 1 may have been cut in two. The effective date differs between parts of the contract",
    );
  });

  it("does not call an older reading whole when a part of it had failed", () => {
    const failed = { ...base, page_count: 6, read_pages: [1, 2, 3, 4, 5, 6] };
    const c = { ...failed, windows_ok: 2 };
    expect(coverageLine(c)).toBe(
      "Read pages 1-6 of 6. Part of the reading brought no usable answer. Run the analysis again.",
    );
    expect(isComplete(c)).toBe(false);
    expect(isComplete(failed)).toBe(true);
  });

  it("merges ranges", () => {
    expect(pageRanges([3, 1, 2, 2])).toBe("1-3");
    expect(pageRanges([])).toBe("none");
  });

  it("never calls a reading with thin pages complete", () => {
    expect(isComplete({ ...base, thin_pages: [4] })).toBe(false);
    expect(isComplete(base)).toBe(true);
  });

  it("says went through all pages when some of them hold almost nothing", () => {
    expect(coverageLine({ ...base, page_count: 3, thin_pages: [2] })).toBe(
      "Went through all 3 pages. Page 2 has very little text; it may be a scan.",
    );
  });
});
