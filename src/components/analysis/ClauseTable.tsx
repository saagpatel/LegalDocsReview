import { ChevronDown, ChevronRight, Search } from "lucide-react";
import { useState } from "react";
import type { ClauseCheck, Coverage, ExtractedClause } from "@/types";
import { isComplete } from "@/lib/coverage";

type Mark = "in_contract" | "not_confirmed";

const MARK_LABEL: Record<Mark, string> = {
  in_contract: "In the contract",
  not_confirmed: "Not confirmed",
};

const MARK_STYLE: Record<Mark, string> = {
  in_contract: "bg-green-100 text-green-800 border border-green-300",
  not_confirmed: "bg-gray-100 text-gray-700 border border-gray-300",
};

function markOf(check: ClauseCheck | undefined): Mark | null {
  if (!check) return null;
  return check.confirmed ? "in_contract" : "not_confirmed";
}

function pagesOf(check: ClauseCheck | undefined): number[] {
  if (!check) return [];
  return [...new Set(check.spans.map((s) => s.page).filter((p) => p > 0))].sort(
    (a, b) => a - b,
  );
}

function ClauseRow({
  clause,
  check,
  onShow,
}: {
  clause: ExtractedClause;
  check?: ClauseCheck;
  onShow?: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const mark = markOf(check);
  const pages = pagesOf(check);

  const importanceColor =
    {
      high: "bg-red-100 text-red-800",
      medium: "bg-yellow-100 text-yellow-800",
      low: "bg-green-100 text-green-800",
    }[clause.importance] ?? "bg-gray-100 text-gray-800";

  return (
    <div className="border-b border-gray-100 last:border-0">
      <button
        onClick={() => setExpanded(!expanded)}
        aria-expanded={expanded}
        className="w-full flex items-center justify-between px-4 py-3 hover:bg-gray-50 transition-colors text-left"
      >
        <div className="flex items-center gap-3">
          {expanded ? (
            <ChevronDown
              className="h-4 w-4 text-gray-400 flex-shrink-0"
              aria-hidden="true"
            />
          ) : (
            <ChevronRight
              className="h-4 w-4 text-gray-400 flex-shrink-0"
              aria-hidden="true"
            />
          )}
          <div>
            <p className="text-sm font-medium text-gray-900">{clause.title}</p>
            <p className="text-xs text-gray-500">
              {clause.clause_type.replace(/_/g, " ")}
              {clause.section_reference && ` — ${clause.section_reference}`}
            </p>
          </div>
        </div>
        <div className="flex items-center gap-2">
          {mark && (
            <span
              className={`text-xs px-2 py-0.5 rounded-full ${MARK_STYLE[mark]}`}
              data-mark={mark}
            >
              {MARK_LABEL[mark]}
              {mark === "in_contract" && pages.length > 0
                ? ` · p. ${pages.join(", ")}`
                : ""}
            </span>
          )}
          <span
            className={`text-xs px-2 py-0.5 rounded-full ${importanceColor}`}
          >
            {clause.importance}
          </span>
        </div>
      </button>
      {expanded && (
        <div className="px-4 pb-4 pl-11">
          <p className="text-sm text-gray-700 whitespace-pre-wrap bg-gray-50 p-3 rounded-lg">
            {clause.text}
          </p>
          {mark === "not_confirmed" && (
            <p className="text-xs text-gray-500 mt-2">
              This quote was not found in the contract text. Treat it as
              unconfirmed. It still counts as a clause the model saw, but it is
              not used as evidence.
            </p>
          )}
          {mark === "in_contract" && onShow && (
            <button
              onClick={onShow}
              className="mt-2 inline-flex items-center gap-1.5 text-sm text-brand-700 hover:text-brand-900 underline underline-offset-2"
            >
              <Search className="h-3.5 w-3.5" aria-hidden="true" />
              Show in contract
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/** A clause type the contract kind should have, but the model did not return. */
function AbsentRow({ type, complete }: { type: string; complete: boolean }) {
  return (
    <div
      className="flex items-center justify-between px-4 py-2 border-b border-gray-100 last:border-0"
      data-absent={type}
    >
      <p className="text-sm text-gray-500 pl-7">{type.replace(/_/g, " ")}</p>
      <span
        className={
          complete
            ? "text-xs px-2 py-0.5 rounded-full bg-white text-gray-700 border border-dashed border-gray-400"
            : "text-xs px-2 py-0.5 rounded-full bg-white text-gray-500 border border-dashed border-gray-300"
        }
      >
        {complete ? "Not found" : "Not read"}
      </span>
    </div>
  );
}

export default function ClauseTable({
  clauses,
  checks,
  expectedTypes,
  coverage,
  onShowInContract,
}: {
  clauses: ExtractedClause[];
  checks?: ClauseCheck[];
  expectedTypes?: string[];
  coverage?: Coverage | null;
  onShowInContract?: (index: number) => void;
}) {
  if (clauses.length === 0) {
    return (
      <div className="p-6 text-center text-gray-400 text-sm">
        No clauses extracted yet
      </div>
    );
  }

  const present = new Set(clauses.map((c) => c.clause_type));
  const absent = (expectedTypes ?? []).filter((t) => !present.has(t));
  // Only a full reading may say a clause was not found. Otherwise it was not read.
  const complete = isComplete(coverage);

  return (
    <div>
      {clauses.map((clause, i) => (
        <ClauseRow
          key={`${clause.clause_type}-${i}`}
          clause={clause}
          check={checks?.[i]}
          onShow={onShowInContract ? () => onShowInContract(i) : undefined}
        />
      ))}
      {absent.length > 0 && (
        <div className="bg-gray-50/60 border-t border-gray-200">
          {absent.map((t) => (
            <AbsentRow key={t} type={t} complete={complete} />
          ))}
        </div>
      )}
    </div>
  );
}
