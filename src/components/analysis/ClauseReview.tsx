import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { getClauseChecks } from "@/lib/commands";
import { useStatus } from "@/components/Status";
import type { ClauseChecks, ExtractedClause } from "@/types";
import ClauseTable from "./ClauseTable";
import ContractReader from "./ContractReader";

interface ClauseReviewProps {
  clauses: ExtractedClause[];
  extractionId: string | null;
  /** Told how many clauses are not confirmed, once that is known. */
  onChecked?: (unconfirmed: number) => void;
}

/**
 * The clauses of one reading, each with whether its quote is in the contract. Opening a confirmed
 * clause shows the contract beside it.
 */
function ClauseReview(props: ClauseReviewProps) {
  // Another reading starts afresh: no mark or open row of the one before stays, not for a moment.
  return <Review key={props.extractionId} {...props} />;
}

function Review({ clauses, extractionId, onChecked }: ClauseReviewProps) {
  const [result, setResult] = useState<ClauseChecks | null>(null);
  const [failed, setFailed] = useState(false);
  // `turn` grows with every request, so asking for the same clause again scrolls back to it.
  const [shown, setShown] = useState<{
    index: number;
    turn: number;
    focus: boolean;
  } | null>(null);
  const opener = useRef<HTMLElement | null>(null);

  useEffect(() => {
    let current = true;
    if (extractionId) {
      getClauseChecks(extractionId).then(
        (r) => current && setResult(r),
        () => current && setFailed(true),
      );
    }
    return () => {
      current = false;
    };
  }, [extractionId]);

  // Beside the contract the list is half as wide and its rows are taller, so the clicked one can
  // slide out of the window. It comes back before the highlight is looked for.
  useLayoutEffect(() => {
    if (!shown?.focus) opener.current?.scrollIntoView?.({ block: "nearest" });
  }, [shown]);

  const close = useCallback(() => {
    setShown(null);
    opener.current?.focus();
  }, []);

  // A list of another length belongs to other clauses: show no mark rather than a wrong one.
  const checks =
    result?.checks.length === clauses.length ? result.checks : undefined;
  const confirmed = checks?.filter((c) => c.state === "found").length ?? 0;
  const shownCheck = shown ? checks?.[shown.index] : undefined;
  const mismatch = result !== null && !checks;
  const unconfirmed = checks && clauses.length - confirmed;
  useEffect(() => {
    if (unconfirmed !== undefined) onChecked?.(unconfirmed);
  }, [unconfirmed, onChecked]);

  const line = checks
    ? `${confirmed} of ${clauses.length} quotes confirmed in the contract, ${clauses.length - confirmed} not confirmed.`
    : failed || mismatch || !extractionId
      ? "The quotes could not be checked against the contract. Treat every clause as not confirmed."
      : "Checking the quotes against the contract.";
  useStatus(line);

  return (
    <div
      className={
        shownCheck ? "grid items-start gap-4 lg:grid-cols-2" : undefined
      }
    >
      <div className="min-w-0 rounded-xl border border-gray-200 bg-white">
        <div className="border-b border-gray-200 px-4 py-3">
          <h2 className="font-semibold">
            Extracted Clauses ({clauses.length})
          </h2>
          <p className="mt-1 text-xs text-gray-700">{line}</p>
          {confirmed > 0 && (
            <p className="mt-1 text-xs text-gray-700">
              The check compares words. It does not judge what a clause means or
              whether its type is right. A quote may leave out words around it,
              such as “not” or an exception, so read the page.
            </p>
          )}
        </div>
        <ClauseTable
          clauses={clauses}
          checks={checks}
          shown={shownCheck && shown?.index}
          onShow={(index, button, focus) => {
            opener.current = button;
            // A clause whose words were not found has no place in the contract to show.
            setShown((s) =>
              checks?.[index]?.spans.length
                ? { index, turn: (s?.turn ?? 0) + 1, focus }
                : null,
            );
          }}
          onHide={(index) => setShown((s) => (s?.index === index ? null : s))}
        />
      </div>
      {shown && shownCheck && result && (
        <ContractReader
          key={shown.turn}
          focus={shown.focus}
          pages={result.pages}
          spans={shownCheck.spans}
          title={clauses[shown.index]?.title ?? ""}
          onClose={close}
        />
      )}
    </div>
  );
}

export default ClauseReview;
