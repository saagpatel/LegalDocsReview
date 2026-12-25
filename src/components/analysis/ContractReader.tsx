import { useEffect, useRef } from "react";
import { X } from "lucide-react";
import type { ContractPage, QuoteSpan } from "@/types";
import { splitByByteSpans } from "@/lib/spans";

interface ContractReaderProps {
  pages: ContractPage[];
  spans: QuoteSpan[];
  title: string;
  /** Go there with the keyboard. Otherwise the highlight only comes into view beside the clause. */
  focus: boolean;
  onClose: () => void;
}

/**
 * The contract's own text, page by page, scrolled to the quoted passage, which is highlighted.
 * Escape closes it.
 */
function ContractReader(props: ContractReaderProps) {
  const { pages, spans, title, focus, onClose } = props;
  const text = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const box = text.current;
    const mark = box?.querySelector("mark");
    if (!box || !mark) return;
    const above =
      mark.getBoundingClientRect().top - box.getBoundingClientRect().top;
    box.scrollTop += above - box.clientHeight / 3;
    if (focus) {
      mark.scrollIntoView?.({ block: "center" });
      mark.focus({ preventScroll: true });
    } else if (window.matchMedia?.("(min-width: 1024px)").matches) {
      // Beside the list the page moves only as far as the highlight needs. Below the list it stays,
      // so that the clause does not go out of view.
      mark.scrollIntoView?.({ block: "nearest" });
    }
  }, [spans, pages, focus]);

  return (
    <section
      aria-label="Contract text"
      className="flex max-h-[calc(100vh-6rem)] flex-col lg:sticky lg:top-4 rounded-xl border border-gray-200 bg-white"
      onKeyDown={(e) => {
        if (e.key === "Escape") onClose();
      }}
    >
      <div className="flex items-start justify-between gap-3 border-b border-gray-200 px-4 py-3">
        <div className="min-w-0">
          <h2 className="font-semibold">Contract text</h2>
          <p className="break-words text-xs text-gray-600">
            Quote for: {title}
          </p>
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label="Close contract text"
          className="rounded-lg p-1.5 hover:bg-gray-100"
        >
          <X className="h-4 w-4" aria-hidden="true" />
        </button>
      </div>
      <div
        ref={text}
        role="group"
        aria-label="Pages of the contract"
        tabIndex={0}
        className="space-y-5 overflow-y-auto px-4 py-3"
      >
        {pages.map((page) => (
          <div key={page.page_number}>
            <h3 className="mb-1 text-xs font-medium text-gray-600">
              {page.page_number > 0
                ? `Page ${page.page_number}`
                : "Stored text, page numbers not known"}
            </h3>
            <p className="whitespace-pre-wrap break-words text-sm leading-relaxed text-gray-800">
              {splitByByteSpans(
                page.text,
                spans.filter((s) => s.page === page.page_number),
              ).map((piece, i) =>
                piece.highlighted ? (
                  <mark
                    key={i}
                    tabIndex={-1}
                    className="scroll-my-8 rounded bg-green-200 px-0.5 text-green-950 outline-none focus:ring-2 focus:ring-green-700"
                  >
                    {piece.text}
                  </mark>
                ) : (
                  piece.text
                ),
              )}
            </p>
          </div>
        ))}
      </div>
    </section>
  );
}

export default ContractReader;
