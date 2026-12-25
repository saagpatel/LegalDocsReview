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
  /** Marked as the standard that other contracts are compared with. */
  is_baseline?: boolean;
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

/** A page of the contract as stored. Page number 0: text without page numbers. */
export interface ContractPage {
  page_number: number;
  text: string;
}

/** A byte range (UTF-8) of one page's text. */
export interface QuoteSpan {
  page: number;
  start: number;
  end: number;
}

export interface ClauseCheck {
  /** Found, there but with another tick mark, looked for and missing, or too short to look for. */
  state: "found" | "other_mark" | "missing" | "too_short";
  spans: QuoteSpan[];
  /** The same words stand in more than one place. */
  several: boolean;
  /** Words just before and after the quote, unless a paragraph starts or ends there. */
  before: string | null;
  after: string | null;
  /** Headers, footers and page numbers inside the quote that were skipped. */
  skipped: string[];
}

/** One check per clause of a stored reading, and the text the ranges point into. */
export interface ClauseChecks {
  pages: ContractPage[];
  checks: ClauseCheck[];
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
  /** Pages with only a few letters (a stamp, a page number). */
  thin_pages?: number[];
  /** Page edges (page n into n + 1) where a clause may have been cut in two. */
  split_edges?: number[];
  /** Things the reading noticed, such as two dates that disagree. */
  notes?: string[];
}

export interface RiskAssessment {
  id: string;
  document_id: string;
  extraction_id: string;
  overall_score: number;
  risk_level: RiskLevel;
  flags: string;
  /** How many clauses the score left out. Null: made before quotes were checked. */
  unconfirmed_clauses?: number | null;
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

/** One change between two contracts, with a few words around it. */
export interface TextChange {
  parts: { op: "same" | "removed" | "added"; text: string }[];
  page_a: number | null;
  page_b: number | null;
  /** The same words stand in another place in the other contract. */
  moved: boolean;
}

export interface ComparisonResult {
  changes: TextChange[];
  /** What was left out or could not be compared. */
  notes: string[];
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
