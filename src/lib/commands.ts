import { invoke } from "@tauri-apps/api/core";
import type {
  ClauseChecks,
  Document,
  DocumentStats,
  Extraction,
  RiskAssessment,
} from "@/types";
import type { ProviderChoice } from "./privacy";

// Documents
export async function uploadDocument(
  filePath: string,
  contractType: string,
): Promise<Document> {
  return invoke<Document>("upload_document", { filePath, contractType });
}

export async function extractDocumentText(
  documentId: string,
): Promise<Document> {
  return invoke<Document>("extract_document_text", { documentId });
}

export async function getDocument(documentId: string): Promise<Document> {
  return invoke<Document>("get_document", { documentId });
}

export async function listDocuments(): Promise<Document[]> {
  return invoke<Document[]>("list_documents");
}

export async function markBaseline(documentId: string): Promise<void> {
  return invoke<void>("mark_baseline", { documentId });
}

export async function unmarkBaseline(documentId: string): Promise<void> {
  return invoke<void>("unmark_baseline", { documentId });
}

/** A sentence for the person, when something of the document stays for now. */
export async function deleteDocument(
  documentId: string,
): Promise<string | null> {
  return invoke<string | null>("delete_document", { documentId });
}

export async function getDocumentStats(): Promise<DocumentStats> {
  return invoke<DocumentStats>("get_document_stats");
}

// Settings
export async function getProviderChoice(): Promise<ProviderChoice> {
  return invoke<ProviderChoice>("get_provider_choice");
}

/** Stores the whole choice or nothing of it. */
export async function saveProviderChoice(
  choice: ProviderChoice,
): Promise<void> {
  return invoke<void>("save_provider_choice", { choice });
}

export async function setSetting(key: string, value: string): Promise<void> {
  return invoke<void>("set_setting", { key, value });
}

// Analysis
export interface AnalysisResult {
  extraction_id: string;
  risk_assessment_id: string;
  extraction_data: Record<string, unknown>;
  overall_score: number;
  risk_level: string;
  risk_flags: Record<string, unknown>[];
  summary: string | null;
}

export async function analyzeDocument(
  documentId: string,
): Promise<AnalysisResult> {
  return invoke<AnalysisResult>("analyze_document", { documentId });
}

export async function getExtractions(
  documentId: string,
): Promise<Extraction[]> {
  return invoke<Extraction[]>("get_extractions", { documentId });
}

export async function getRiskAssessments(
  documentId: string,
): Promise<RiskAssessment[]> {
  return invoke<RiskAssessment[]>("get_risk_assessments", { documentId });
}

export async function getClauseChecks(
  extractionId: string,
): Promise<ClauseChecks> {
  return invoke<ClauseChecks>("get_clause_checks", { extractionId });
}

// Comparison
export interface Comparison {
  id: string;
  document_a_id: string;
  document_b_id: string | null;
  template_id: string | null;
  comparison_type: string;
  differences: string;
  summary: string | null;
  ai_provider: string | null;
  created_at: string;
}

export async function compareDocuments(
  documentAId: string,
  documentBId: string,
): Promise<Comparison> {
  return invoke<Comparison>("compare_documents", { documentAId, documentBId });
}

// Templates
export interface Template {
  id: string;
  name: string;
  contract_type: string;
  description: string | null;
  raw_text: string;
  extracted_data: string | null;
  created_at: string;
  updated_at: string;
}

export async function createTemplate(
  name: string,
  contractType: string,
  description: string | null,
  rawText: string,
): Promise<Template> {
  return invoke<Template>("create_template", {
    name,
    contractType,
    description,
    rawText,
  });
}

export async function listTemplates(): Promise<Template[]> {
  return invoke<Template[]>("list_templates");
}

/** Copies a template into the contracts, marked as a baseline. The template stays. */
export async function copyTemplateAsBaseline(
  templateId: string,
): Promise<Document> {
  return invoke<Document>("copy_template_as_baseline", { templateId });
}

/** A sentence for the person, when something of the template stays for now. */
export async function deleteTemplate(
  templateId: string,
): Promise<string | null> {
  return invoke<string | null>("delete_template", { templateId });
}

// Reports
export interface Report {
  id: string;
  document_id: string;
  report_type: string;
  content: string;
  export_path: string | null;
  format: string;
  created_at: string;
}

export async function generateReport(documentId: string): Promise<Report> {
  return invoke<Report>("generate_report", { documentId });
}

export async function getReports(documentId: string): Promise<Report[]> {
  return invoke<Report[]>("get_reports", { documentId });
}
