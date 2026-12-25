import type { Coverage } from "@/types";

/** `[1,2,3,5,7,8]` becomes `1-3, 5, 7-8`. */
export function pageRanges(pages: number[]): string {
  const sorted = [...new Set(pages)].sort((a, b) => a - b);
  const parts: string[] = [];
  let i = 0;
  while (i < sorted.length) {
    let j = i;
    while (j + 1 < sorted.length && sorted[j + 1] === sorted[j]! + 1) j += 1;
    parts.push(j === i ? `${sorted[i]}` : `${sorted[i]}-${sorted[j]}`);
    i = j + 1;
  }
  return parts.length > 0 ? parts.join(", ") : "none";
}

/**
 * The one line that heads every analysis. A result made before coverage was
 * recorded has none, and says so.
 */
export function coverageLine(coverage: Coverage | null | undefined): string {
  if (!coverage) return "Coverage unknown";
  if (!coverage.paged) {
    return coverage.complete ? "Read the whole text" : "Read part of the text";
  }
  if (coverage.complete) {
    const n = coverage.page_count;
    return `Read all ${n} ${n === 1 ? "page" : "pages"}`;
  }
  return `Read pages ${pageRanges(coverage.read_pages)} of ${coverage.page_count}`;
}

/** True only when the whole contract is known to have been read. */
export function isComplete(coverage: Coverage | null | undefined): boolean {
  return !!coverage && coverage.complete;
}
