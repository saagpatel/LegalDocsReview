import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  HelpCircle,
  Search,
} from "lucide-react";
import { useRef, useState } from "react";
import type { ClauseCheck, ExtractedClause } from "@/types";

const LABELS: Record<ClauseCheck["state"], string> = {
  found: "In the contract",
  other_mark: "Not confirmed, check the mark",
  missing: "Not confirmed",
  too_short: "Too short to check",
};

/** Green: the quote stands in the contract. Amber: nobody can say so. */
function QuoteMark({ check }: { check: ClauseCheck }) {
  const pages = check.spans.map((s) => s.page).filter((p) => p > 0);
  const found = check.state === "found";
  const Icon = found ? CheckCircle2 : HelpCircle;
  return (
    <span
      className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-xs ${
        found
          ? "border-green-300 bg-green-50 text-green-900"
          : "border-amber-300 bg-amber-50 text-amber-900"
      }`}
    >
      <Icon className="h-3 w-3" aria-hidden="true" />
      {LABELS[check.state]}
      {pages.length > 0 &&
        `, ${check.several ? "first on " : ""}${pages.length > 1 ? "pages" : "page"} ${pages.join(", ")}`}
    </span>
  );
}

/** The words around a quote, in its place: it may leave out a "not" or an exception. */
function Around({ label, words }: { label: string; words?: string | null }) {
  if (!words) return null;
  return (
    <p className="my-2 text-xs text-gray-700">
      {label}: “{words}”
    </p>
  );
}

interface ClauseRowProps {
  clause: ExtractedClause;
  check?: ClauseCheck;
  /** `focus`: go to the quote in the contract, not only show it beside the clause. */
  onShow?: (button: HTMLElement, focus: boolean) => void;
  onHide?: () => void;
  open?: boolean;
}

function ClauseRow({ clause, check, onShow, onHide, open }: ClauseRowProps) {
  const [expanded, setExpanded] = useState(false);
  const row = useRef<HTMLButtonElement>(null);
  const show = (focus: boolean) => {
    if (row.current) onShow?.(row.current, focus);
  };

  const importanceColor =
    {
      high: "bg-red-100 text-red-800",
      medium: "bg-yellow-100 text-yellow-800",
      low: "bg-green-100 text-green-800",
    }[clause.importance] ?? "bg-gray-100 text-gray-800";
  const Chevron = expanded ? ChevronDown : ChevronRight;

  return (
    <div className="border-b border-gray-100 last:border-0">
      <button
        ref={row}
        type="button"
        aria-expanded={expanded}
        onClick={() => {
          if (expanded) onHide?.();
          else show(false);
          setExpanded(!expanded);
        }}
        className="flex w-full flex-wrap items-center justify-between gap-2 px-4 py-3 text-left transition-colors hover:bg-gray-50"
      >
        <div className="flex min-w-0 items-center gap-3">
          <Chevron
            className="h-4 w-4 flex-shrink-0 text-gray-500"
            aria-hidden="true"
          />
          <div className="min-w-0">
            <p className="break-words text-sm font-medium text-gray-900">
              {clause.title}
            </p>
            <p className="text-xs text-gray-600">
              {clause.clause_type.replace(/_/g, " ")}
              {clause.section_reference && ` — ${clause.section_reference}`}
            </p>
          </div>
        </div>
        <span className="flex flex-wrap items-center gap-2">
          {check && <QuoteMark check={check} />}
          <span
            className={`rounded-full px-2 py-0.5 text-xs ${importanceColor}`}
          >
            {clause.importance}
            <span className="sr-only"> importance</span>
          </span>
        </span>
      </button>
      {expanded && (
        <div className="px-4 pb-4 pl-11">
          <Around
            label="Skipped at the page edge"
            words={check?.skipped?.join("”, “")}
          />
          <Around
            label="Words just before it in the contract"
            words={check?.before}
          />
          <p className="whitespace-pre-wrap break-words rounded-lg bg-gray-50 p-3 text-sm text-gray-700">
            {clause.text}
          </p>
          <Around
            label="Words just after it in the contract"
            words={check?.after}
          />
          {check && check.state !== "found" && (
            <p className="mt-2 text-xs text-gray-700">
              {check.state === "too_short"
                ? "A quote of one or two words is too short to check. "
                : check.state === "other_mark"
                  ? "These words stand in the contract, but a mark beside them (such as ○, ☐, ☒ or ✓) is not the same in the quote. It may say whether they hold. Look there. "
                  : "These words were not found in the contract. The model may have changed or invented them, or the PDF text may be scrambled. "}
              Not confirmed does not mean false. Look for it in the contract
              before you rely on this clause.
            </p>
          )}
          {open && (
            <p className="mt-2 text-xs text-gray-700 lg:hidden">
              Contract text opened below the list.
            </p>
          )}
          {check && check.spans.length > 0 && onShow && (
            <button
              type="button"
              onClick={() => show(true)}
              className="mt-2 inline-flex items-center gap-1.5 text-sm text-brand-700 underline underline-offset-2 hover:text-brand-900"
            >
              <Search className="h-3.5 w-3.5" aria-hidden="true" />
              Show in the contract
            </button>
          )}
        </div>
      )}
    </div>
  );
}

interface ClauseTableProps {
  clauses: ExtractedClause[];
  /** One check per clause, in the same order. Without them no clause gets a mark. */
  checks?: ClauseCheck[];
  onShow?: (index: number, button: HTMLElement, focus: boolean) => void;
  onHide?: (index: number) => void;
  shown?: number;
}

export default function ClauseTable({
  clauses,
  checks,
  onShow,
  onHide,
  shown,
}: ClauseTableProps) {
  if (clauses.length === 0) {
    return (
      <div className="p-6 text-center text-gray-500 text-sm">
        No clauses extracted yet
      </div>
    );
  }

  return (
    <div>
      {clauses.map((clause, i) => (
        <ClauseRow
          key={`${clause.clause_type}-${i}`}
          clause={clause}
          check={checks?.[i]}
          onShow={onShow && ((button, focus) => onShow(i, button, focus))}
          onHide={onHide && (() => onHide(i))}
          open={shown === i}
        />
      ))}
    </div>
  );
}
