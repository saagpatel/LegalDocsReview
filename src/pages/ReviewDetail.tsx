import { useEffect, useRef, useState, useCallback } from "react";
import { useParams, useNavigate } from "react-router";
import {
  ArrowLeft,
  FileText,
  Bookmark,
  Trash2,
  Brain,
  FileBarChart,
  Loader2,
} from "lucide-react";
import toast from "react-hot-toast";
import ConfirmDelete from "@/components/ConfirmDelete";
import { useStatus } from "@/components/Status";
import Loading from "@/components/Loading";
import {
  getDocument,
  markBaseline,
  unmarkBaseline,
  deleteDocument,
  analyzeDocument,
  getExtractions,
  getRiskAssessments,
  generateReport,
} from "@/lib/commands";
import type { AnalysisResult } from "@/lib/commands";
import { CONTRACT_TYPE_LABELS, STATUS_LABELS } from "@/types";
import type {
  Coverage,
  Document,
  ExtractedClause,
  RiskFlag,
  RiskLevel,
} from "@/types";
import ClauseReview from "@/components/analysis/ClauseReview";
import RiskPanel from "@/components/analysis/RiskPanel";
import CoverageNotice from "@/components/analysis/CoverageNotice";
import EarlierReadingNote from "@/components/analysis/EarlierReadingNote";
import { useFocusMain } from "@/lib/useFocusMain";
import { isFromEarlierReading } from "@/lib/coverage";

/**
 * The label of a button that changes after a click. It is as wide as its widest text, so that no
 * other button slides under the pointer and gets the second click of a double click.
 */
function SteadyLabel({ texts, shown }: { texts: string[]; shown: string }) {
  return (
    <span className="grid text-left">
      {texts.map((text) => (
        <span
          key={text}
          aria-hidden={text !== shown}
          className={`col-start-1 row-start-1 ${text === shown ? "" : "invisible"}`}
        >
          {text}
        </span>
      ))}
    </span>
  );
}

/**
 * Another address starts a fresh page. Nothing of the document before can stay on it, and an answer
 * that arrives late goes to the page that asked, which is gone.
 */
function ReviewDetail() {
  const { id } = useParams<{ id: string }>();
  return <Review key={id} id={id} />;
}

function Review({ id }: { id: string | undefined }) {
  const navigate = useNavigate();
  const [doc, setDoc] = useState<Document | null>(null);
  const [loading, setLoading] = useState(true);
  const [analyzing, setAnalyzing] = useState(false);
  const [generatingReport, setGeneratingReport] = useState(false);
  // The button that asked, while the question before a delete is open.
  const [asking, setAsking] = useState<HTMLElement | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [clauses, setClauses] = useState<ExtractedClause[]>([]);
  const [riskScore, setRiskScore] = useState<number | null>(null);
  const [riskLevel, setRiskLevel] = useState<RiskLevel | null>(null);
  const [riskFlags, setRiskFlags] = useState<RiskFlag[]>([]);
  const [riskSummary, setRiskSummary] = useState<string | null>(null);
  const [coverage, setCoverage] = useState<Coverage | null>(null);
  const [extractionId, setExtractionId] = useState<string | null>(null);
  const [riskExtractionId, setRiskExtractionId] = useState<string | null>(null);

  useFocusMain(loading);
  // How many clauses the stored score left out (null: made before quotes were checked), and how
  // many are not confirmed today.
  const [leftOut, setLeftOut] = useState<number | null>();
  const [unconfirmed, setUnconfirmed] = useState<number>();
  useStatus(
    (analyzing && "Analyzing the contract") ||
      (generatingReport && "Writing the report"),
  );

  // Counts the changes of the baseline mark. A read that began before the last one may still answer
  // with the old mark, so then the mark on the screen stays.
  const markChanges = useRef(0);
  const readDocument = useCallback(async (documentId: string) => {
    const before = markChanges.current;
    const read = await getDocument(documentId);
    const outdated = before !== markChanges.current;
    setDoc((shown) =>
      shown && outdated ? { ...read, is_baseline: shown.is_baseline } : read,
    );
  }, []);

  const loadDocument = useCallback(async () => {
    if (!id) return;
    try {
      // The page is drawn anew, for example after an analysis that failed, and its buttons with it.
      setAsking(null);
      setLoading(true);
      await readDocument(id);

      // Load existing analysis if available
      const [exts, risks] = await Promise.all([
        getExtractions(id).catch(() => []),
        getRiskAssessments(id).catch(() => []),
      ]);

      if (exts.length > 0) {
        const latestExt = exts[0];
        if (latestExt) {
          try {
            const data = JSON.parse(latestExt.extracted_data) as {
              clauses?: ExtractedClause[];
              coverage?: Coverage;
            };
            setClauses(data.clauses ?? []);
            setCoverage(data.coverage ?? null);
            setExtractionId(latestExt.id);
          } catch {
            // extraction data not parseable
          }
        }
      }

      if (risks.length > 0) {
        const latestRisk = risks[0];
        if (latestRisk) {
          setRiskScore(latestRisk.overall_score);
          setRiskLevel(latestRisk.risk_level as RiskLevel);
          setRiskSummary(latestRisk.summary);
          setRiskExtractionId(latestRisk.extraction_id);
          setLeftOut(latestRisk.unconfirmed_clauses ?? null);
          try {
            const flags = JSON.parse(latestRisk.flags) as RiskFlag[];
            setRiskFlags(flags);
          } catch {
            // flags not parseable
          }
        }
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [id, readDocument]);

  useEffect(() => {
    loadDocument();
  }, [loadDocument]);

  // A double click must not start a second one: its refusal would look like the end of the first.
  const isAnalyzing = useRef(false);
  const handleAnalyze = useCallback(async () => {
    if (!id || isAnalyzing.current) return;
    isAnalyzing.current = true;
    setAnalyzing(true);
    try {
      const result: AnalysisResult = await analyzeDocument(id);
      const data = result.extraction_data as {
        clauses?: ExtractedClause[];
        coverage?: Coverage;
      };
      setClauses(data.clauses ?? []);
      setCoverage(data.coverage ?? null);
      setExtractionId(result.extraction_id);
      setRiskExtractionId(result.extraction_id);
      setLeftOut(undefined);
      setUnconfirmed(undefined);
      setRiskScore(result.overall_score);
      setRiskLevel(result.risk_level as RiskLevel);
      setRiskFlags(result.risk_flags as unknown as RiskFlag[]);
      setRiskSummary(result.summary);
      toast.success(`Analysis complete: ${doc?.filename ?? "document"}`);
      // Reload document to get updated status
      await readDocument(id);
    } catch (err) {
      toast.error(
        `Analysis failed: ${err instanceof Error ? err.message : String(err)}`,
      );
      // A new extraction may have been stored before the risk step failed: show what is stored,
      // with an older risk result marked as such.
      await loadDocument();
    } finally {
      isAnalyzing.current = false;
      setAnalyzing(false);
    }
  }, [id, doc?.filename, loadDocument, readDocument]);

  const isBaseline = !!doc?.is_baseline;
  const filename = doc?.filename ?? "The document";
  const changingMark = useRef(false);
  const handleBaseline = useCallback(async () => {
    if (!id || changingMark.current) return;
    changingMark.current = true;
    try {
      await (isBaseline ? unmarkBaseline(id) : markBaseline(id));
      markChanges.current += 1;
      setDoc((d) => d && { ...d, is_baseline: !isBaseline });
      toast.success(
        isBaseline
          ? `${filename} is no longer a baseline. The document and its comparisons stay.`
          : `${filename} is a baseline now. Baselines are listed first in Comparison.`,
      );
    } catch (err) {
      const why = err instanceof Error ? err.message : String(err);
      toast.error(
        isBaseline
          ? `The baseline mark of ${filename} could not be removed: ${why}`
          : `${filename} could not be marked: ${why}`,
      );
    } finally {
      changingMark.current = false;
    }
  }, [id, isBaseline, filename]);

  const handleGenerateReport = useCallback(async () => {
    if (!id) return;
    setGeneratingReport(true);
    try {
      await generateReport(id);
      toast.success("Report generated");
    } catch (err) {
      toast.error(
        `Report failed: ${err instanceof Error ? err.message : String(err)}`,
      );
    } finally {
      setGeneratingReport(false);
    }
  }, [id]);

  const isDeleting = useRef(false);
  const [deleting, setDeleting] = useState(false);
  // This page belongs to one document. Its delete can end after the person went elsewhere.
  const isOpen = useRef(true);
  useEffect(() => {
    isOpen.current = true;
    return () => {
      isOpen.current = false;
    };
  }, []);
  const name = doc?.filename ?? "Document";
  const handleDelete = useCallback(async () => {
    if (!id || isDeleting.current) return;
    isDeleting.current = true;
    setDeleting(true);
    try {
      const note = await deleteDocument(id);
      if (note) {
        // The only place that says where a contract may still be, so it stays until it is closed.
        toast.success(
          (shown) => (
            <span>
              {name} was deleted. {note}{" "}
              <button
                type="button"
                className="font-medium underline"
                onClick={() => toast.dismiss(shown.id)}
              >
                Close
              </button>
            </span>
          ),
          { duration: Infinity },
        );
      } else {
        toast.success(`${name} was deleted`);
      }
      if (isOpen.current) navigate("/");
    } catch (err) {
      isDeleting.current = false;
      setDeleting(false);
      toast.error(
        `${name} could not be deleted: ${err instanceof Error ? err.message : String(err)}`,
      );
    }
  }, [id, name, navigate]);

  if (loading) {
    return <Loading label="Loading document" />;
  }

  if (error || !doc) {
    return (
      <div className="p-8">
        <div role="alert" className="bg-red-50 text-red-700 p-4 rounded-lg">
          {error ?? "Document not found"}
        </div>
      </div>
    );
  }

  const canAnalyze =
    doc.raw_text &&
    (doc.processing_status === "extracted" ||
      doc.processing_status === "analyzed");

  return (
    <div className="p-8 max-w-7xl">
      {asking && (
        <ConfirmDelete
          name={doc.filename}
          opener={asking}
          onClose={() => setAsking(null)}
          onDelete={handleDelete}
        >
          This also deletes everything read from it, every comparison with it,
          and its reports with their text files.
          {doc.stored_path &&
            " The app's own copy of the PDF goes too, unless another document uses it. The file you uploaded stays where it is."}
        </ConfirmDelete>
      )}
      <div className="flex flex-wrap items-center justify-between gap-4 mb-6">
        <div className="flex min-w-0 items-center gap-4">
          <button
            onClick={() => navigate("/")}
            aria-label="Back to all documents"
            className="p-2 hover:bg-gray-100 rounded-lg transition-colors"
          >
            <ArrowLeft className="h-5 w-5" aria-hidden="true" />
          </button>
          <div className="min-w-0">
            <h1 className="break-words text-2xl font-bold">{doc.filename}</h1>
            <p className="text-gray-500 text-sm">
              {CONTRACT_TYPE_LABELS[doc.contract_type]} &middot;{" "}
              {STATUS_LABELS[doc.processing_status]}
              {/* Keeps its room without the mark, so that the buttons beside it stay in place. */}
              <span
                aria-hidden={!isBaseline}
                className={isBaseline ? "" : "invisible"}
              >
                {" "}
                &middot; Baseline
              </span>
            </p>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2 whitespace-nowrap">
          {canAnalyze && (
            <button
              onClick={handleAnalyze}
              disabled={analyzing}
              className="flex items-center gap-2 bg-brand-600 text-white px-4 py-2 rounded-lg hover:bg-brand-700 disabled:opacity-50 transition-colors text-sm font-medium"
            >
              {analyzing ? (
                <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
              ) : (
                <Brain className="h-4 w-4" aria-hidden="true" />
              )}
              <SteadyLabel
                texts={["Run AI Analysis", "Analyzing..."]}
                shown={analyzing ? "Analyzing..." : "Run AI Analysis"}
              />
            </button>
          )}
          {riskScore !== null && (
            <button
              onClick={handleGenerateReport}
              disabled={generatingReport}
              className="flex items-center gap-2 bg-gray-800 text-white px-4 py-2 rounded-lg hover:bg-gray-900 disabled:opacity-50 transition-colors text-sm font-medium"
            >
              {generatingReport ? (
                <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
              ) : (
                <FileBarChart className="h-4 w-4" aria-hidden="true" />
              )}
              <SteadyLabel
                texts={["Generate Report", "Generating..."]}
                shown={generatingReport ? "Generating..." : "Generate Report"}
              />
            </button>
          )}
          {doc.raw_text && (
            // Stays in place when it is done, so the keyboard keeps its place too.
            <button
              type="button"
              // The second click of a double click does not take the mark away again.
              onClick={(e) => e.detail < 2 && handleBaseline()}
              // Nor does Enter held down. Other held keys, such as Tab, go on as usual.
              onKeyDown={(e) =>
                e.key === "Enter" && e.repeat && e.preventDefault()
              }
              className="flex items-center gap-2 text-gray-700 hover:bg-gray-100 px-3 py-2 rounded-lg transition-colors text-sm"
            >
              <Bookmark className="h-4 w-4" aria-hidden="true" />
              <SteadyLabel
                texts={["Use as baseline", "Remove baseline mark"]}
                shown={isBaseline ? "Remove baseline mark" : "Use as baseline"}
              />
            </button>
          )}
          <button
            onClick={(event) => !deleting && setAsking(event.currentTarget)}
            // Not "disabled", which would take the keyboard away from it.
            aria-disabled={deleting}
            className="flex items-center gap-2 text-red-700 hover:text-red-800 hover:bg-red-50 aria-disabled:opacity-50 px-3 py-2 rounded-lg transition-colors text-sm"
          >
            <Trash2 className="h-4 w-4" aria-hidden="true" />
            Delete
          </button>
        </div>
      </div>

      <div className="grid grid-cols-3 gap-6">
        <div className="col-span-2 space-y-6">
          {/* Document metadata */}
          <div className="bg-white rounded-xl border border-gray-200 p-6">
            <h2 className="font-semibold mb-4">Document Details</h2>
            <dl className="grid grid-cols-2 gap-4 text-sm">
              {doc.stored_path && (
                <div>
                  <dt className="text-gray-500">File Size</dt>
                  <dd className="font-medium">
                    {(doc.file_size / 1024).toFixed(1)} KB
                  </dd>
                </div>
              )}
              <div>
                <dt className="text-gray-500">Pages</dt>
                <dd className="font-medium">{doc.page_count ?? "N/A"}</dd>
              </div>
              <div>
                <dt className="text-gray-500">
                  {doc.stored_path ? "Uploaded" : "Added"}
                </dt>
                <dd className="font-medium">
                  {new Date(doc.created_at).toLocaleString()}
                </dd>
              </div>
              {doc.stored_path && (
                <div>
                  <dt className="text-gray-500">Hash</dt>
                  <dd className="font-mono text-xs break-all">
                    {doc.file_hash}
                  </dd>
                </div>
              )}
            </dl>
          </div>

          {/* How much of the contract the reading covered, above every result */}
          <CoverageNotice
            coverage={coverage}
            show={clauses.length > 0 || riskScore !== null}
          />

          {/* Extracted clauses */}
          {clauses.length > 0 && (
            <ClauseReview
              clauses={clauses}
              extractionId={extractionId}
              onChecked={setUnconfirmed}
            />
          )}

          {/* Extracted text preview */}
          {doc.raw_text && clauses.length === 0 && (
            <div className="bg-white rounded-xl border border-gray-200 p-6">
              <h2 className="font-semibold mb-4">Extracted Text</h2>
              <pre
                tabIndex={0}
                role="region"
                aria-label="Extracted text"
                className="text-sm text-gray-700 whitespace-pre-wrap max-h-96 overflow-y-auto bg-gray-50 p-4 rounded-lg"
              >
                {doc.raw_text}
              </pre>
            </div>
          )}

          {doc.error_message && (
            <div className="bg-red-50 border border-red-200 rounded-xl p-6">
              <h2 className="font-semibold text-red-800 mb-2">Error</h2>
              <p className="text-sm text-red-700">{doc.error_message}</p>
            </div>
          )}
        </div>

        <div className="space-y-6">
          {/* Status card */}
          <div className="bg-white rounded-xl border border-gray-200 p-6">
            <h2 className="font-semibold mb-4">Status</h2>
            <div className="flex items-center gap-3">
              <FileText className="h-8 w-8 text-brand-500" aria-hidden="true" />
              <div>
                <p className="font-medium">
                  {STATUS_LABELS[doc.processing_status]}
                </p>
                <p className="text-xs text-gray-500">
                  {doc.processing_status === "extracted"
                    ? "Ready for AI analysis"
                    : doc.processing_status === "pending"
                      ? "Text extraction needed"
                      : doc.processing_status === "analyzed"
                        ? "Analysis complete"
                        : ""}
                </p>
              </div>
            </div>
          </div>

          {/* Risk panel */}
          {riskScore !== null && riskLevel && (
            <>
              {isFromEarlierReading(extractionId, riskExtractionId) && (
                <EarlierReadingNote />
              )}
              {leftOut === null && <EarlierReadingNote unchecked="all" />}
              {leftOut != null &&
                extractionId === riskExtractionId &&
                unconfirmed !== undefined &&
                unconfirmed !== leftOut && (
                  <EarlierReadingNote unchecked="some" />
                )}
              <RiskPanel
                score={riskScore}
                level={riskLevel}
                flags={riskFlags}
                summary={riskSummary}
              />
            </>
          )}

          {/* Placeholder if no analysis yet */}
          {riskScore === null && (
            <div className="bg-gray-50 rounded-xl border border-dashed border-gray-300 p-6 text-center">
              <Brain
                className="h-8 w-8 text-gray-300 mx-auto mb-2"
                aria-hidden="true"
              />
              <p className="text-sm text-gray-500">
                Run AI analysis to see risk assessment
              </p>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

export default ReviewDetail;
