import { useState, useCallback, useEffect } from "react";
import { GitCompareArrows, Loader2, ArrowRight } from "lucide-react";
import toast from "react-hot-toast";
import { useStatus } from "@/components/Status";
import { listDocuments, compareDocuments } from "@/lib/commands";
import type { Comparison as ComparisonType } from "@/lib/commands";
import type { Document } from "@/types";
import { CONTRACT_TYPE_LABELS } from "@/types";

interface Change {
  parts: { op: "same" | "removed" | "added"; text: string }[];
  page_a: number | null;
  page_b: number | null;
}

/** One side of a change: its words, with the changed ones in bold. */
interface SideProps {
  name: string;
  page: number | null;
  parts: Change["parts"];
}
function Side({ name, page, parts }: SideProps) {
  return (
    <div className="p-2 bg-white rounded border border-gray-200 text-sm text-gray-700">
      <p className="text-xs text-gray-600 font-medium mb-1">
        {name}, {page ? `page ${page}` : "page not known"}
      </p>
      {parts.map((part, i) => (
        <span key={i} className={part.op === "same" ? "" : "font-bold"}>
          <span className="sr-only">
            {part.op !== "same" && `${part.op}: `}
          </span>
          {part.text}{" "}
        </span>
      ))}
    </div>
  );
}

function Comparison() {
  const [documents, setDocuments] = useState<Document[]>([]);
  const [docAId, setDocAId] = useState("");
  const [docBId, setDocBId] = useState("");
  const [comparing, setComparing] = useState(false);
  const [result, setResult] = useState<ComparisonType | null>(null);
  const [changes, setChanges] = useState<Change[]>([]);
  const [notes, setNotes] = useState<string[]>([]);

  useStatus(
    comparing ? "Comparing the two documents" : (result?.summary ?? null),
  );

  useEffect(() => {
    listDocuments()
      .then((docs) => setDocuments(docs.filter((d) => d.raw_text !== null)))
      .catch(() => toast.error("Failed to load documents"));
  }, []);

  const choose = (set: (id: string) => void, id: string) => {
    set(id);
    setResult(null);
  };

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
      setResult(comp);
      const found = JSON.parse(comp.differences) as {
        changes: Change[];
        notes: string[];
      };
      setChanges(found.changes);
      setNotes(found.notes);
      toast.success("Comparison complete");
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
          Every changed word of the text, in order, without AI and without a
          network. The notes name every line that was left out.
        </p>
      </div>

      <div className="bg-white rounded-xl border border-gray-200 p-6 mb-6">
        <div className="flex items-end gap-4">
          <div className="flex-1">
            <label
              htmlFor="document-a"
              className="block text-sm font-medium text-gray-700 mb-2"
            >
              Document A
            </label>
            <select
              id="document-a"
              value={docAId}
              disabled={comparing}
              onChange={(e) => choose(setDocAId, e.target.value)}
              className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm"
            >
              <option value="">Select document...</option>
              {documents.map((doc) => (
                <option key={doc.id} value={doc.id}>
                  {doc.filename} ({CONTRACT_TYPE_LABELS[doc.contract_type]})
                </option>
              ))}
            </select>
          </div>
          <ArrowRight
            className="h-5 w-5 text-gray-400 mb-2"
            aria-hidden="true"
          />
          <div className="flex-1">
            <label
              htmlFor="document-b"
              className="block text-sm font-medium text-gray-700 mb-2"
            >
              Document B
            </label>
            <select
              id="document-b"
              value={docBId}
              disabled={comparing}
              onChange={(e) => choose(setDocBId, e.target.value)}
              className="w-full border border-gray-300 rounded-lg px-3 py-2 text-sm"
            >
              <option value="">Select document...</option>
              {documents.map((doc) => (
                <option key={doc.id} value={doc.id}>
                  {doc.filename} ({CONTRACT_TYPE_LABELS[doc.contract_type]})
                </option>
              ))}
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
        <>
          {result.summary && (
            <div className="bg-blue-50 border border-blue-200 rounded-xl p-4 mb-6">
              <p className="text-sm text-blue-800">{result.summary}</p>
            </div>
          )}

          {notes.length > 0 && (
            <div className="bg-amber-50 border border-amber-300 rounded-xl p-4 mb-6 text-sm text-amber-900">
              <h2 className="font-semibold">Notes</h2>
              {notes.map((note) => (
                <p key={note}>{note}</p>
              ))}
            </div>
          )}
          {changes.map((change, i) => (
            <div key={i} className="grid grid-cols-2 gap-3 mb-3">
              <Side
                name="Document A"
                page={change.page_a}
                parts={change.parts.filter((p) => p.op !== "added")}
              />
              <Side
                name="Document B"
                page={change.page_b}
                parts={change.parts.filter((p) => p.op !== "removed")}
              />
            </div>
          ))}
        </>
      )}
    </div>
  );
}

export default Comparison;
