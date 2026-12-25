export type ContractType = "nda" | "service_agreement" | "lease";

export type ProcessingStatus =
  | "pending"
  | "extracted"
  | "analyzing"
  | "analyzed"
  | "error";

export type RiskLevel = "low" | "medium" | "high";

export interface Document {
  id: string;
  filename: string;
  original_path: string;
  stored_path: string;
  file_hash: string;
  file_size: number;
  contract_type: ContractType;
  raw_text: string | null;
  page_count: number | null;
  processing_status: ProcessingStatus;
  error_message: string | null;
  created_at: string;
  updated_at: string;
  /** Marked as the standard other documents are compared with. */
  is_baseline: boolean;
}

export interface DocumentStats {
  total: number;
  analyzed: number;
  pending: number;
  failed: number;
}

export interface Extraction {
  id: string;
  document_id: string;
  ai_provider: string;
  ai_model: string | null;
  contract_type: ContractType;
  extracted_data: string;
  confidence_score: number | null;
  processing_time_ms: number | null;
  created_at: string;
}

export interface ExtractedClause {
  clause_type: string;
  title: string;
  text: string;
  section_reference: string | null;
  importance: "high" | "medium" | "low";
}

/** How much of the contract a reading covered. Absent on results made before it was recorded. */
export interface Coverage {
  page_count: number;
  read_pages: number[];
  windows_total: number;
  windows_ok: number;
  paged: boolean;
  complete: boolean;
  /** Pages with no text (a scan inside a PDF). Never counted as read. */
  empty_pages?: number[];
}

/** A byte range of one page's stored text. `page` 0 means the text has no pages. */
export interface QuoteSpan {
  page: number;
  start: number;
  end: number;
}

/** Whether a clause's quote was found in the contract's own text. */
export interface ClauseCheck {
  confirmed: boolean;
  match_kind: "exact" | "fuzzy" | null;
  score: number;
  spans: QuoteSpan[];
}

export interface ClauseReview {
  checks: ClauseCheck[];
  /** Clause types this contract type is expected to have. */
  expected_types: string[];
}

export interface PageRow {
  page_number: number;
  text: string;
}

export interface RiskAssessment {
  id: string;
  document_id: string;
  extraction_id: string;
  overall_score: number;
  risk_level: RiskLevel;
  flags: string;
  summary: string | null;
  ai_provider: string;
  created_at: string;
}

export interface RiskFlag {
  category: string;
  severity: RiskLevel;
  description: string;
  clause_reference: string | null;
  suggestion: string | null;
}

/** One change found by the exact word comparison. */
export interface Change {
  kind: "replaced" | "added" | "removed";
  segments: { op: "equal" | "delete" | "insert"; text: string }[];
  text_a: string;
  text_b: string;
  page_a: number | null;
  page_b: number | null;
  passage_a: string;
  passage_b: string;
  explanation: string | null;
}

export const CONTRACT_TYPE_LABELS: Record<ContractType, string> = {
  nda: "Non-Disclosure Agreement",
  service_agreement: "Service Agreement",
  lease: "Lease Agreement",
};

export const RISK_LEVEL_BG: Record<RiskLevel, string> = {
  low: "bg-green-100 text-green-800",
  medium: "bg-yellow-100 text-yellow-800",
  high: "bg-red-100 text-red-800",
};

export const STATUS_LABELS: Record<ProcessingStatus, string> = {
  pending: "Pending",
  extracted: "Text Extracted",
  analyzing: "Analyzing...",
  analyzed: "Analyzed",
  error: "Error",
};
