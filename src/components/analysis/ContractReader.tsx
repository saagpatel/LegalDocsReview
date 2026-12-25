import { useEffect, useRef } from "react";
import { X } from "lucide-react";
import type { PageRow, QuoteSpan } from "@/types";
import { spansOnPage, splitByByteSpans } from "@/lib/spans";

/**
 * The contract's own text, page by page, with the quoted passage highlighted.
 * Opening it scrolls to the highlight and moves keyboard focus there; Escape closes it.
 */
export default function ContractReader({
  pages,
  spans,
  title,
  onClose,
}: {
  pages: PageRow[];
  spans: QuoteSpan[];
  title: string;
  onClose: () => void;
}) {
  const firstMark = useRef<HTMLElement | null>(null);
  // Rebuilt on every render: the first highlight in page order claims it while rendering.
  firstMark.current = null;

  useEffect(() => {
    const el = firstMark.current;
    if (!el) return;
    el.scrollIntoView?.({ block: "center" });
    el.focus({ preventScroll: true });
  }, [spans, pages]);

  // A text with no page numbers is shown as one block.
  const unpaged = pages.length === 0;

  return (
    <section
      aria-label="Contract text"
      className="bg-white rounded-xl border border-gray-200 flex flex-col max-h-[calc(100vh-7rem)]"
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        }
      }}
    >
      <div className="px-4 py-3 border-b border-gray-200 flex items-start justify-between gap-3">
        <div>
          <h2 className="font-semibold">Contract text</h2>
          <p className="text-xs text-gray-500">Showing: {title}</p>
        </div>
        <button
          onClick={onClose}
          aria-label="Close contract text"
          className="p-1.5 rounded-lg hover:bg-gray-100"
        >
          <X className="h-4 w-4" aria-hidden="true" />
        </button>
      </div>
      <div className="overflow-y-auto px-4 py-3 space-y-5">
        {unpaged && (
          <p className="text-sm text-gray-500">
            The page text for this document is not stored, so it cannot be shown
            here.
          </p>
        )}
        {pages.map((page) => {
          const pageSpans = spansOnPage(spans, page.page_number);
          const pieces = splitByByteSpans(page.text, pageSpans);
          return (
            <section
              key={page.page_number}
              aria-label={`Page ${page.page_number}`}
              data-page={page.page_number}
            >
              <h3 className="text-xs font-medium uppercase tracking-wide text-gray-400 mb-1">
                Page {page.page_number}
              </h3>
              <p className="text-sm text-gray-800 whitespace-pre-wrap leading-relaxed">
                {pieces.map((piece, i) =>
                  piece.highlighted ? (
                    <mark
                      key={i}
                      ref={(el) => {
                        if (el && !firstMark.current) firstMark.current = el;
                      }}
                      tabIndex={-1}
                      aria-label={`Quoted passage on page ${page.page_number}: ${piece.text}`}
                      className="bg-green-200 text-green-950 rounded px-0.5 outline-none focus:ring-2 focus:ring-green-600"
                    >
                      {piece.text}
                    </mark>
                  ) : (
                    <span key={i}>{piece.text}</span>
                  ),
                )}
              </p>
            </section>
          );
        })}
      </div>
    </section>
  );
}
