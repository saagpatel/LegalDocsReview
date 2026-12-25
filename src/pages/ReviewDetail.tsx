import { useEffect, useRef, useState, useCallback } from "react";
import { useParams, useNavigate } from "react-router";
import {
  ArrowLeft,
  FileText,
  Trash2,
  Brain,
  FileBarChart,
  Loader2,
} from "lucide-react";
import toast from "react-hot-toast";
import { useStatus } from "@/components/Status";
import ConfirmDelete from "@/components/ConfirmDelete";
import Loading from "@/components/Loading";
import {
  getDocument,
  isCopyShared,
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
  // The question before a delete holds the document it is about, because the page can move on to
  // another one while it is open, for example when an upload ends.
  const [asking, setAsking] = useState<{
    document: Document;
    opener: HTMLElement;
    shared: boolean;
  } | null>(null);
  const shownId = useRef(id);
  // While a delete runs, its button has the keyboard again but asks nothing.
  const deleting = useRef(false);
  useEffect(() => {
    shownId.current = id;
    return () => {
      shownId.current = undefined;
      setAsking(null);
    };
  }, [id]);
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
  const [scoreUnchecked, setScoreUnchecked] = useState(false);
  useStatus(
    (analyzing && "Analyzing the contract") ||
      (generatingReport && "Writing the report"),
  );

  const loadDocument = useCallback(async () => {
    if (!id) return;
    try {
      setLoading(true);
      const document = await getDocument(id);
      setDoc(document);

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
          setScoreUnchecked(latestRisk.unconfirmed_clauses == null);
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
  }, [id]);

  useEffect(() => {
    loadDocument();
  }, [loadDocument]);

  const handleAnalyze = useCallback(async () => {
    if (!id) return;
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
      setScoreUnchecked(false);
      setRiskScore(result.overall_score);
      setRiskLevel(result.risk_level as RiskLevel);
      setRiskFlags(result.risk_flags as unknown as RiskFlag[]);
      setRiskSummary(result.summary);
      toast.success(`Analysis complete: ${doc?.filename ?? "document"}`);
      // Reload document to get updated status
      const updated = await getDocument(id);
      setDoc(updated);
    } catch (err) {
      toast.error(
        `Analysis failed: ${err instanceof Error ? err.message : String(err)}`,
      );
      // A new extraction may have been stored before the risk step failed: show what is stored,
      // with an older risk result marked as such.
      await loadDocument();
    } finally {
      setAnalyzing(false);
    }
  }, [id, doc?.filename, loadDocument]);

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

  const deleteFailed = (err: unknown) =>
    toast.error(
      `Delete failed: ${err instanceof Error ? err.message : String(err)}`,
    );

  const askToDelete = async (document: Document, opener: HTMLElement) => {
    if (deleting.current) return;
    try {
      const shared = await isCopyShared(document.id);
      if (shownId.current === document.id && !deleting.current)
        setAsking({ document, opener, shared });
    } catch (err) {
      deleteFailed(err);
    }
  };

  const handleDelete = async (documentId: string) => {
    deleting.current = true;
    try {
      const left = await deleteDocument(documentId);
      toast.success("Document deleted");
      if (left)
        toast(`This file is out of the app's reach and was left: ${left}`, {
          duration: 15000,
        });
      if (shownId.current === documentId) navigate("/");
    } catch (err) {
      deleteFailed(err);
    } finally {
      deleting.current = false;
    }
  };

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
      {asking && asking.document.id === id && (
        <ConfirmDelete
          name={asking.document.filename}
          opener={asking.opener}
          onClose={() => setAsking(null)}
          onDelete={() => handleDelete(asking.document.id)}
        >
          {asking.shared
            ? "The app's own copy of the file stays, because another document here uses it too. This deletes everything read from the file for this document,"
            : "This also deletes the app's own copy of the file, everything read from it,"}{" "}
          its reports, and every comparison with it. The file you uploaded stays
          where it is.
        </ConfirmDelete>
      )}
      <div className="flex items-center justify-between mb-6">
        <div className="flex items-center gap-4">
          <button
            onClick={() => navigate("/")}
            aria-label="Back to all documents"
            className="p-2 hover:bg-gray-100 rounded-lg transition-colors"
          >
            <ArrowLeft className="h-5 w-5" aria-hidden="true" />
          </button>
          <div>
            <h1 className="text-2xl font-bold">{doc.filename}</h1>
            <p className="text-gray-500 text-sm">
              {CONTRACT_TYPE_LABELS[doc.contract_type]} &middot;{" "}
              {STATUS_LABELS[doc.processing_status]}
            </p>
          </div>
        </div>
        <div className="flex items-center gap-2">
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
              {analyzing ? "Analyzing..." : "Run AI Analysis"}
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
              {generatingReport ? "Generating..." : "Generate Report"}
            </button>
          )}
          <button
            onClick={(e) => askToDelete(doc, e.currentTarget)}
            className="flex items-center gap-2 text-red-700 hover:text-red-800 hover:bg-red-50 px-3 py-2 rounded-lg transition-colors text-sm"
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
              <div>
                <dt className="text-gray-500">File Size</dt>
                <dd className="font-medium">
                  {(doc.file_size / 1024).toFixed(1)} KB
                </dd>
              </div>
              <div>
                <dt className="text-gray-500">Pages</dt>
                <dd className="font-medium">{doc.page_count ?? "N/A"}</dd>
              </div>
              <div>
                <dt className="text-gray-500">Uploaded</dt>
                <dd className="font-medium">
                  {new Date(doc.created_at).toLocaleString()}
                </dd>
              </div>
              <div>
                <dt className="text-gray-500">Hash</dt>
                <dd className="font-mono text-xs break-all">{doc.file_hash}</dd>
              </div>
            </dl>
          </div>

          {/* How much of the contract the reading covered, above every result */}
          <CoverageNotice
            coverage={coverage}
            show={clauses.length > 0 || riskScore !== null}
          />

          {/* Extracted clauses */}
          {clauses.length > 0 && (
            <ClauseReview clauses={clauses} extractionId={extractionId} />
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
              {scoreUnchecked && <EarlierReadingNote unchecked />}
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
