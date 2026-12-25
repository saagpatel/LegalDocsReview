import { History } from "lucide-react";

/**
 * Shown above a risk result that was made from another reading than the clauses on screen, for
 * example when a new analysis failed at the risk step.
 */
function EarlierReadingNote() {
  return (
    <p
      role="note"
      data-testid="earlier-reading-note"
      className="mb-3 flex items-start gap-2 rounded-lg border border-amber-300 bg-amber-50 px-3 py-2 text-sm text-amber-900"
    >
      <History aria-hidden="true" className="mt-0.5 h-4 w-4 shrink-0" />
      <span>
        <span className="font-semibold">From an earlier reading. </span>
        This risk result was made from another reading of the contract than the
        clauses shown here, so its score and flags may not match them.
      </span>
    </p>
  );
}

export default EarlierReadingNote;
