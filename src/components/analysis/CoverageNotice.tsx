import { AlertTriangle, CheckCircle2, HelpCircle } from "lucide-react";
import { coverageLine, everyPartAnswered, isComplete } from "@/lib/coverage";
import type { Coverage } from "@/types";

interface CoverageNoticeProps {
  coverage: Coverage | null | undefined;
  /** False before there is any result: the status box stays on the page, empty. */
  show?: boolean;
}

/**
 * How much of the contract the reading covered, shown above every result.
 * A part reading is amber and says so in words, so colour is never the only cue.
 * The role="status" box is always on the page and is filled when a result arrives, so that
 * screen readers announce the change.
 */
function CoverageNotice({ coverage, show = true }: CoverageNoticeProps) {
  if (!show) {
    return <div role="status" data-testid="coverage-notice" />;
  }
  const line = coverageLine(coverage);
  const known = !!coverage;
  const whole = isComplete(coverage);
  const thinOnly =
    known &&
    !whole &&
    coverage.complete &&
    everyPartAnswered(coverage) &&
    (coverage.thin_pages ?? []).length > 0 &&
    (coverage.empty_pages ?? []).length === 0;
  const tone = whole
    ? "border-green-200 bg-green-50 text-green-900"
    : known
      ? "border-amber-300 bg-amber-50 text-amber-900"
      : "border-gray-200 bg-gray-50 text-gray-700";
  const Icon = whole ? CheckCircle2 : known ? AlertTriangle : HelpCircle;
  const status = whole
    ? "Whole contract read"
    : thinOnly
      ? "Pages with very little text may be scans"
      : known
        ? "Only part of the contract was read"
        : "Reading coverage not recorded";
  return (
    <div role="status" data-testid="coverage-notice">
      <div
        className={`flex items-start gap-3 rounded-xl border px-4 py-3 text-sm ${tone}`}
      >
        <Icon aria-hidden="true" className="mt-0.5 h-4 w-4 shrink-0" />
        <p>
          <span className="font-semibold">{status}. </span>
          <span>{line.endsWith(".") ? line : `${line}.`}</span>
          {!whole && known && (
            <span>
              {" "}
              {thinOnly
                ? "A clause not listed here may be on the pages with very little text."
                : "A clause not listed here may be in the parts that were not read."}
            </span>
          )}
        </p>
      </div>
    </div>
  );
}

export default CoverageNotice;
