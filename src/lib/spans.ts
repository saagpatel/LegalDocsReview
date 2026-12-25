import type { QuoteSpan } from "@/types";

export interface TextPiece {
  text: string;
  highlighted: boolean;
}

/**
 * Split a page's text around the quoted ranges. The ranges come from Rust, which counts UTF-8
 * bytes; JavaScript strings count UTF-16 units, so the bytes are sliced here.
 */
export function splitByByteSpans(
  text: string,
  spans: Pick<QuoteSpan, "start" | "end">[],
): TextPiece[] {
  const bytes = new TextEncoder().encode(text);
  const decoder = new TextDecoder("utf-8", { ignoreBOM: true });
  const pieces: TextPiece[] = [];
  let at = 0;
  const push = (to: number, highlighted: boolean) => {
    if (to > at) {
      pieces.push({ text: decoder.decode(bytes.slice(at, to)), highlighted });
      at = to;
    }
  };
  for (const s of [...spans].sort((a, b) => a.start - b.start)) {
    push(Math.min(s.start, bytes.length), false);
    push(Math.min(s.end, bytes.length), true);
  }
  push(bytes.length, false);
  return pieces;
}
