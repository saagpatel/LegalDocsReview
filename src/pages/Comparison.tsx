import { useState, useCallback, useEffect } from "react";
import {
  GitCompareArrows,
  Loader2,
  ArrowRight,
  BookMarked,
} from "lucide-react";
import toast from "react-hot-toast";
import { listDocuments, compareDocuments } from "@/lib/commands";
import type { Document, Change } from "@/types";
import { CONTRACT_TYPE_LABELS } from "@/types";

const KIND_LABEL: Record<Change["kind"], string> = {
  replaced: "Changed",
  added: "Added",
  removed: "Removed",
};

export function ChangeCard({
  change,
  index,
}: {
  change: Change;
  index: number;
}) {
  const where = [
    change.page_a ? `old page ${change.page_a}` : null,
    change.page_b ? `new page ${change.page_b}` : null,
  ]
    .filter(Boolean)
    .join(", ");
  return (
    <li
      className="border border-gray-200 rounded-lg p-4 bg-white"
      aria-label={`Change ${index + 1}: ${KIND_LABEL[change.kind]}`}
    >
      <div className="flex items-center gap-2 mb-2">
        <span className="text-xs font-medium uppercase text-gray-500">
          {index + 1}. {KIND_LABEL[change.kind]}
        </span>
        {where && <span className="text-xs text-gray-400">{where}</span>}
      </div>
      <p
        className="text-sm text-gray-800 leading-relaxed"
        data-testid="segments"
      >
        {change.segments.map((s, i) =>
          s.op === "equal" ? (
            <span key={i} className="text-gray-500">
              {s.text}{" "}
            </span>
          ) : s.op === "delete" ? (
            <del
              key={i}
              className="bg-red-100 text-red-900 rounded px-0.5 mr-1"
              aria-label={`Removed: ${s.text}`}
            >
              {s.text}
            </del>
          ) : (
            <ins
              key={i}
              className="bg-green-100 text-green-900 no-underline rounded px-0.5 mr-1"
              aria-label={`Added: ${s.text}`}
            >
              {s.text}
            </ins>
          ),
        )}
      </p>
      {change.explanation && (
        <p className="text-sm text-gray-600 mt-3 border-t border-gray-100 pt-2">
          <span className="font-medium text-gray-700">What it means: </span>
          {change.explanation}
        </p>
      )}
    </li>
  );
}

function DocumentOptions({ documents }: { documents: Document[] }) {
  const baselines = documents.filter((d) => d.is_baseline);
  const others = documents.filter((d) => !d.is_baseline);
  const label = (d: Document) =>
    `${d.filename} (${CONTRACT_TYPE_LABELS[d.contract_type] ?? d.contract_type})`;
  return (
    <>
      <option value="">Select document...</option>
      {baselines.length > 0 && (
        <optgroup label="Baseline documents">
          {baselines.map((d) => (
            <option key={d.id} value={d.id}>
              {label(d)}
            </option>
          ))}
        </optgroup>
      )}
      <optgroup label="Documents">
        {others.map((d) => (
          <option key={d.id} value={d.id}>
            {label(d)}
          </option>
        ))}
      </optgroup>
    </>
  );
}

function Comparison() {
  const [documents, setDocuments] = useState<Document[]>([]);
  const [docAId, setDocAId] = useState("");
  const [docBId, setDocBId] = useState("");
  const [comparing, setComparing] = useState(false);
  const [summary, setSummary] = useState<string | null>(null);
  const [changes, setChanges] = useState<Change[] | null>(null);

  useEffect(() => {
    listDocuments()
      .then((docs) => setDocuments(docs.filter((d) => d.raw_text !== null)))
      .catch(() => toast.error("Failed to load documents"));
  }, []);

  const handleCompare = useCallback(async () => {
    if (!docAId || !docBId) {
      toast.error("Select two documents to compare");
      return;
    }
    if (docAId === docBId) {
      toast.error("Select two different documents");
      return;
    }
    setComparing(true);
    try {
      const comp = await compareDocuments(docAId, docBId);
      setSummary(comp.summary);
      setChanges(JSON.parse(comp.differences) as Change[]);
    } catch (err) {
      toast.error(
        `Comparison failed: ${err instanceof Error ? err.message : String(err)}`,
      );
    } finally {
      setComparing(false);
    }
  }, [docAId, docBId]);

  return (
    <div className="p-8 max-w-5xl">
      <div className="mb-8">
        <h1 className="text-2xl font-bold">Document Comparison</h1>
        <p className="text-gray-500 mt-1">
          Every changed word between two versions, found without AI. Headers,
          footers, page numbers and line breaks are ignored.
        </p>
      </div>

      <div className="bg-white rounded-xl border border-gray-200 p-6 mb-6">
        <div className="flex items-end gap-4">
          <div className="flex-1">
            <label
              htmlFor="compare-a"
              className="block text-sm font-medium text-gray-700 mb-2"
            >
              Old version (Document A)
            </label>
            <select
              id="compare-a"
              value={docAId}
              onChange={(e) => setDocAId(e.target.value)}
              className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm"
            >
              <DocumentOptions documents={documents} />
            </select>
          </div>
          <ArrowRight
            className="h-5 w-5 text-gray-400 mb-2"
            aria-hidden="true"
          />
          <div className="flex-1">
            <label
              htmlFor="compare-b"
              className="block text-sm font-medium text-gray-700 mb-2"
            >
              New version (Document B)
            </label>
            <select
              id="compare-b"
              value={docBId}
              onChange={(e) => setDocBId(e.target.value)}
              className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm"
            >
              <DocumentOptions documents={documents} />
            </select>
          </div>
          <button
            onClick={handleCompare}
            disabled={comparing || !docAId || !docBId}
            className="flex items-center gap-2 bg-brand-600 text-white px-6 py-2 rounded-lg hover:bg-brand-700 disabled:opacity-50 transition-colors text-sm font-medium whitespace-nowrap"
          >
            {comparing ? (
              <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
            ) : (
              <GitCompareArrows className="h-4 w-4" aria-hidden="true" />
            )}
            {comparing ? "Comparing..." : "Compare"}
          </button>
        </div>
        {documents.some((d) => d.is_baseline) && (
          <p className="text-xs text-gray-500 mt-3 flex items-center gap-1.5">
            <BookMarked className="h-3.5 w-3.5" aria-hidden="true" />
            Baseline documents are listed first.
          </p>
        )}
      </div>

      {changes && (
        <>
          {summary && (
            <div
              className="bg-blue-50 border border-blue-200 rounded-xl p-4 mb-6"
              role="status"
            >
              <p className="text-sm text-blue-800">{summary}</p>
            </div>
          )}
          <h2 className="font-semibold mb-3">Changes ({changes.length})</h2>
          {changes.length === 0 ? (
            <p className="text-gray-500 text-sm">
              No differences in the words.
            </p>
          ) : (
            <ol className="space-y-4">
              {changes.map((c, i) => (
                <ChangeCard key={i} change={c} index={i} />
              ))}
            </ol>
          )}
        </>
      )}
    </div>
  );
}

export default Comparison;
