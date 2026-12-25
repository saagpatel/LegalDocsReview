import { useState, useCallback, useEffect } from "react";
import { GitCompareArrows, Loader2, ArrowRight } from "lucide-react";
import toast from "react-hot-toast";
import { useStatus } from "@/components/Status";
import { listDocuments, compareDocuments } from "@/lib/commands";
import ChangeCard from "@/components/comparison/ChangeCard";
import type { ComparisonResult, Document } from "@/types";
import { CONTRACT_TYPE_LABELS } from "@/types";

/** The contracts to choose from, baselines first in a group of their own. */
function DocumentOptions({ documents }: { documents: Document[] }) {
  const options = (wanted: boolean) =>
    documents
      .filter((doc) => !!doc.is_baseline === wanted)
      .map((doc) => (
        <option key={doc.id} value={doc.id}>
          {doc.filename} ({CONTRACT_TYPE_LABELS[doc.contract_type]})
        </option>
      ));
  const baselines = options(true);
  if (baselines.length === 0) return options(false);
  return (
    <>
      <optgroup label="Baselines">{baselines}</optgroup>
      <optgroup label="Other contracts">{options(false)}</optgroup>
    </>
  );
}

function Comparison() {
  const [documents, setDocuments] = useState<Document[]>([]);
  const [docAId, setDocAId] = useState("");
  const [docBId, setDocBId] = useState("");
  const [comparing, setComparing] = useState(false);
  const [result, setResult] = useState<
    (ComparisonResult & { summary: string }) | null
  >(null);

  useStatus(
    comparing ? "Comparing the two documents" : (result?.summary ?? null),
  );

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
    setResult(null);
    try {
      const comp = await compareDocuments(docAId, docBId);
      const found = JSON.parse(comp.differences) as ComparisonResult;
      setResult({ ...found, summary: comp.summary ?? "" });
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
          Every changed word of the text, in order. The comparison runs on this
          Mac, without AI and without a network.
        </p>
        <p className="mt-1 text-sm text-gray-600">
          Not compared: line and page breaks, the shape of quotation marks,
          dashes and ligatures, page numbers, and lines repeated at the edges of
          the pages. The notes name every line that was left out, and the pages
          with form fields, stamps or comments, which are not compared either.
          Words inside pictures or drawn as lines cannot be seen here, nor can
          text that is hidden or moved to another place on the page, nor a file
          that shows something other than its own text says.
        </p>
      </div>

      <div className="bg-white rounded-xl border border-gray-200 p-6 mb-6">
        <div className="flex items-end gap-4">
          <div className="flex-1">
            <label
              htmlFor="compare-a"
              className="block text-sm font-medium text-gray-700 mb-2"
            >
              First contract
            </label>
            <select
              id="compare-a"
              value={docAId}
              disabled={comparing}
              onChange={(e) => {
                setDocAId(e.target.value);
                setResult(null);
              }}
              className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm"
            >
              <option value="">Select document...</option>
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
              Second contract
            </label>
            <select
              id="compare-b"
              value={docBId}
              disabled={comparing}
              onChange={(e) => {
                setDocBId(e.target.value);
                setResult(null);
              }}
              className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm"
            >
              <option value="">Select document...</option>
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
      </div>

      {result && (
        <p className="mb-6 rounded-xl border border-blue-200 bg-blue-50 p-4 text-sm font-medium text-blue-900">
          {result.summary}
        </p>
      )}

      {result && result.notes.length > 0 && (
        <section
          aria-labelledby="comparison-notes"
          className="mb-6 rounded-xl border border-amber-300 bg-amber-50 p-4 text-sm text-amber-900"
        >
          <h2 id="comparison-notes" className="font-semibold">
            Notes
          </h2>
          <ul className="list-disc space-y-1 pl-5">
            {result.notes.map((note) => (
              <li key={note}>{note}</li>
            ))}
          </ul>
        </section>
      )}

      {result && result.changes.length > 0 && (
        <>
          <h2 className="mb-3 font-semibold">
            Changes ({result.changes.length})
          </h2>
          <ol className="space-y-3">
            {result.changes.map((change, i) => (
              <ChangeCard key={i} change={change} number={i + 1} />
            ))}
          </ol>
        </>
      )}
    </div>
  );
}

export default Comparison;
