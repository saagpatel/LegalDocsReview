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
function addSentence(line: string, sentence: string): string {
  return `${line.replace(/\.$/, "")}. ${sentence}`;
}

export function coverageLine(coverage: Coverage | null | undefined): string {
  if (!coverage) return "Coverage unknown";
  if (!coverage.paged) {
    // Without stored pages nobody can say which parts were read.
    return coverage.windows_ok < coverage.windows_total
      ? "Read part of the stored text; pages could not be checked"
      : "Read the stored text; pages could not be checked";
  }
  const empty = coverage.empty_pages ?? [];
  const thin = coverage.thin_pages ?? [];
  const edges = coverage.split_edges ?? [];
  const answered = everyPartAnswered(coverage);
  let line =
    coverage.complete && answered && empty.length === 0
      ? `${thin.length === 0 ? "Read all" : "Went through all"} ${coverage.page_count} ${coverage.page_count === 1 ? "page" : "pages"}`
      : `Read pages ${pageRanges(coverage.read_pages)} of ${coverage.page_count}`;
  if (empty.length === 1) {
    line = addSentence(line, `Page ${empty[0]} has no text; it may be a scan.`);
  } else if (empty.length > 1) {
    line = addSentence(
      line,
      `Pages ${pageRanges(empty)} have no text; they may be scans.`,
    );
  }
  if (thin.length === 1)
    line = addSentence(
      line,
      `Page ${thin[0]} has very little text; it may be a scan.`,
    );
  else if (thin.length > 1)
    line = addSentence(
      line,
      `Pages ${pageRanges(thin)} have very little text; they may be scans.`,
    );
  if (edges.length > 0) {
    line = addSentence(
      line,
      `A clause running over the edge after page ${pageRanges(edges)} may have been cut in two.`,
    );
  }
  for (const note of coverage.notes ?? []) line = addSentence(line, note);
  if (!answered)
    line = addSentence(
      line,
      "Part of the reading brought no usable answer. Run the analysis again.",
    );
  return line;
}

/** An older app called a reading complete although a part of it had failed. */
export function everyPartAnswered(coverage: Coverage): boolean {
  return coverage.windows_ok >= coverage.windows_total;
}

/** True only when the whole contract is known to have been read. */
export function isComplete(coverage: Coverage | null | undefined): boolean {
  return (
    !!coverage &&
    coverage.paged &&
    coverage.complete &&
    everyPartAnswered(coverage) &&
    (coverage.empty_pages ?? []).length === 0 &&
    (coverage.thin_pages ?? []).length === 0
  );
}

/**
 * A risk result made from another extraction than the one on screen belongs to an earlier
 * reading: its score and flags may not match the clauses and the coverage line shown.
 */
export function isFromEarlierReading(
  shownExtractionId: string | null | undefined,
  riskExtractionId: string | null | undefined,
): boolean {
  return (
    !!shownExtractionId &&
    !!riskExtractionId &&
    shownExtractionId !== riskExtractionId
  );
}
