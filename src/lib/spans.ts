import type { QuoteSpan } from "@/types";

export interface TextPiece {
  text: string;
  highlighted: boolean;
}

/**
 * Split a page's text around byte ranges. The ranges come from Rust, which counts
 * UTF-8 bytes; JavaScript strings count UTF-16 units, so slice the bytes.
 */
export function splitByByteSpans(
  text: string,
  spans: { start: number; end: number }[],
): TextPiece[] {
  if (spans.length === 0) return [{ text, highlighted: false }];
  const bytes = new TextEncoder().encode(text);
  const decoder = new TextDecoder();
  const ordered = [...spans].sort((a, b) => a.start - b.start);
  const pieces: TextPiece[] = [];
  let at = 0;
  for (const s of ordered) {
    const start = Math.max(Math.min(s.start, bytes.length), at);
    const end = Math.max(Math.min(s.end, bytes.length), start);
    if (start > at) {
      pieces.push({
        text: decoder.decode(bytes.slice(at, start)),
        highlighted: false,
      });
    }
    if (end > start) {
      pieces.push({
        text: decoder.decode(bytes.slice(start, end)),
        highlighted: true,
      });
    }
    at = end;
  }
  if (at < bytes.length) {
    pieces.push({ text: decoder.decode(bytes.slice(at)), highlighted: false });
  }
  return pieces;
}

export function spansOnPage(spans: QuoteSpan[], page: number): QuoteSpan[] {
  return spans.filter((s) => s.page === page);
}
