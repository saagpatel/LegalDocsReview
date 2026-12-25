/**
 * A stand-in for Tauri's `invoke`, for looking at the app in a plain browser.
 * Only `vite --mode mock` points `@tauri-apps/api/core` here (see vite.config.ts), so nothing
 * in this folder is reachable from the production bundle. All data is made up.
 *
 * Scenarios, picked with ?scenario=...:
 *   full     the whole contract was read (default)
 *   partial  part of the contract was read
 *   old      a result made before coverage was recorded
 */
const scenario =
  new URLSearchParams(window.location.search).get("scenario") ?? "full";

const enc = new TextEncoder();

const PAGES = [
  "SAMPLE LEASE AGREEMENT\nSection 1. The Landlord leases to the Tenant the ground floor unit at 12 Harbor Lane,\nincluding one storage room and two parking spaces.\nSection 2. The Tenant shall pay monthly rent of $1,137.00 on or before the 5th day of\neach month, without deduction or set-off.",
  "Section 3. The security deposit is $2,274 and shall be returned within 30 days after\nthe term ends, less any amount owed for damage beyond reasonable wear.\nSection 4. The term is 18 months beginning on the first day of May 2027.",
  "Section 5. The Tenant shall keep the premises clean and shall report any leak, pest or\ndamage within two business days.\nSection 6. The Tenant shall not keep animals on the premises and shall not hold\ngatherings of more than 12 people.",
  "Section 7. Either party may end this Lease at the close of the term by giving 60 days\nwritten notice.\nSection 8. If the Tenant is more than 10 days late with any payment, the Landlord may end\nthis Lease on written notice.",
];

const CLAUSES = [
  {
    clause_type: "premises_description",
    title: "Premises",
    text: "The Landlord leases to the Tenant the ground floor unit at 12 Harbor Lane, including one storage room and two parking spaces.",
    section_reference: "Section 1",
    importance: "high",
  },
  {
    clause_type: "rent_and_payment",
    title: "Rent",
    text: "The Tenant shall pay monthly rent of $1,137.00 on or before the 5th day of each month, without deduction or set-off.",
    section_reference: "Section 2",
    importance: "high",
  },
  {
    clause_type: "security_deposit",
    title: "Security deposit",
    text: "The security deposit is $2,274 and shall be returned within 30 days after the term ends, less any amount owed for damage beyond reasonable wear.",
    section_reference: "Section 3",
    importance: "medium",
  },
  {
    clause_type: "use_restrictions",
    title: "Use restrictions",
    text: "The Tenant shall not keep animals on the premises and shall not hold gatherings of more than 12 people.",
    section_reference: "Section 6",
    importance: "medium",
  },
  {
    clause_type: "governing_law",
    title: "Governing law",
    text: "This Lease is governed by the laws of the Kingdom of Atlantis.",
    section_reference: "Section 9",
    importance: "low",
  },
];

function spanOf(pageIdx: number, quote: string) {
  const text = PAGES[pageIdx]!;
  const at = text.indexOf(quote);
  const start = enc.encode(text.slice(0, at)).length;
  return { page: pageIdx + 1, start, end: start + enc.encode(quote).length };
}

function checks() {
  return CLAUSES.map((c, i) => {
    const pageIdx = [0, 0, 1, 2, -1][i]!;
    if (pageIdx < 0)
      return { confirmed: false, match_kind: null, score: 0, spans: [] };
    // A quote that wraps over a line break is found in the page text with the break in it.
    const page = PAGES[pageIdx]!;
    const flat = c.text;
    const wrapped =
      page.replace(/\n/g, " ").includes(flat) && !page.includes(flat);
    if (wrapped) {
      const squashed = page.replace(/\n/g, " ");
      const at = squashed.indexOf(flat);
      const start = enc.encode(page.slice(0, at)).length;
      const end = start + enc.encode(page.slice(at, at + flat.length)).length;
      return {
        confirmed: true,
        match_kind: "exact",
        score: 1,
        spans: [{ page: pageIdx + 1, start, end }],
      };
    }
    return {
      confirmed: true,
      match_kind: "exact",
      score: 1,
      spans: [spanOf(pageIdx, flat)],
    };
  });
}

const coverage =
  scenario === "old"
    ? undefined
    : scenario === "partial"
      ? {
          page_count: 40,
          read_pages: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
          windows_total: 12,
          windows_ok: 12,
          paged: true,
          complete: false,
        }
      : {
          page_count: 4,
          read_pages: [1, 2, 3, 4],
          windows_total: 1,
          windows_ok: 1,
          paged: true,
          complete: true,
        };

let docs = [
  {
    id: "d1",
    filename: "sample-lease.pdf",
    original_path: "",
    stored_path: "",
    file_hash: "3f1c9ab07d2e4455aa10",
    file_size: 48213,
    contract_type: "lease",
    raw_text: PAGES.join("\n"),
    page_count: scenario === "partial" ? 40 : 4,
    processing_status: "analyzed",
    error_message: null,
    created_at: "2027-01-05 09:00:00",
    updated_at: "2027-01-05 09:05:00",
    is_baseline: false,
  },
  {
    id: "d2",
    filename: "sample-lease-v2.pdf",
    original_path: "",
    stored_path: "",
    file_hash: "77aa",
    file_size: 48500,
    contract_type: "lease",
    raw_text: "x",
    page_count: 4,
    processing_status: "extracted",
    error_message: null,
    created_at: "2027-01-06 09:00:00",
    updated_at: "2027-01-06 09:05:00",
    is_baseline: false,
  },
  {
    id: "d3",
    filename: "Standard lease",
    original_path: "template:t1",
    stored_path: "",
    file_hash: "99bb",
    file_size: 3000,
    contract_type: "lease",
    raw_text: "x",
    page_count: 1,
    processing_status: "extracted",
    error_message: null,
    created_at: "2027-01-04 08:00:00",
    updated_at: "2027-01-04 08:00:00",
    is_baseline: true,
  },
];

const extraction = {
  id: "e1",
  document_id: "d1",
  ai_provider: "ollama",
  ai_model: "llama3",
  contract_type: "lease",
  extracted_data: JSON.stringify({
    parties: ["Example Landlord", "Example Tenant"],
    effective_date: null,
    termination_date: null,
    clauses: CLAUSES,
    contract_type: "lease",
    ...(coverage ? { coverage } : {}),
  }),
  confidence_score: null,
  processing_time_ms: 4200,
  created_at: "2027-01-05 09:04:00",
};

const risk = {
  id: "r1",
  document_id: "d1",
  extraction_id: "e1",
  overall_score: 34,
  risk_level: "medium",
  flags: JSON.stringify([
    {
      category: "payment",
      severity: "low",
      description:
        "Late payment lets the Landlord end the Lease after 10 days.",
      clause_reference: "Section 8",
      suggestion: "Ask for a longer grace period.",
    },
  ]),
  summary: "A short, ordinary lease with one point worth a second look.",
  ai_provider: "ollama",
  created_at: "2027-01-05 09:05:00",
};

const changes = [
  {
    kind: "replaced",
    segments: [
      { op: "equal", text: "The Tenant shall pay monthly rent of" },
      { op: "delete", text: "$1,137.00" },
      { op: "insert", text: "$1,173.00" },
      { op: "equal", text: "on or before the" },
    ],
    text_a: "",
    text_b: "",
    page_a: 1,
    page_b: 1,
    passage_a: "",
    passage_b: "",
    explanation:
      "The monthly rent changed from $1,137.00 to $1,173.00, so the Tenant pays $36 more each month.",
  },
  {
    kind: "removed",
    segments: [
      { op: "equal", text: "The Landlord may enter on" },
      { op: "delete", text: "not" },
      { op: "equal", text: "less than 24 hours notice" },
    ],
    text_a: "",
    text_b: "",
    page_a: 3,
    page_b: 3,
    passage_a: "",
    passage_b: "",
    explanation: null,
  },
  {
    kind: "added",
    segments: [
      { op: "equal", text: "the term ends, less any amount owed" },
      { op: "insert", text: "or any unpaid utility charge" },
      { op: "equal", text: "for damage beyond" },
    ],
    text_a: "",
    text_b: "",
    page_a: 2,
    page_b: 2,
    passage_a: "",
    passage_b: "",
    explanation: null,
  },
];

type Args = Record<string, unknown>;

export async function invoke<T>(cmd: string, args: Args = {}): Promise<T> {
  await new Promise((r) => setTimeout(r, 30));
  const out = (v: unknown) => v as T;
  switch (cmd) {
    case "list_documents":
      return out(docs);
    case "get_document":
      return out(docs.find((d) => d.id === args.documentId) ?? docs[0]);
    case "get_document_pages":
      return out(PAGES.map((text, i) => ({ page_number: i + 1, text })));
    case "get_document_stats":
      return out({ total: docs.length, analyzed: 1, pending: 2, failed: 0 });
    case "get_extractions":
      return out(args.documentId === "d1" ? [extraction] : []);
    case "get_risk_assessments":
      return out(args.documentId === "d1" ? [risk] : []);
    case "get_clause_review":
      return out({
        checks: checks(),
        expected_types: [
          "premises_description",
          "rent_and_payment",
          "security_deposit",
          "lease_term",
          "maintenance_and_repairs",
          "use_restrictions",
          "insurance_requirements",
          "termination_and_renewal",
          "default_and_remedies",
          "governing_law",
        ],
      });
    case "set_baseline": {
      docs = docs.map((d) =>
        d.id === args.documentId
          ? { ...d, is_baseline: args.isBaseline as boolean }
          : d,
      );
      return out(docs.find((d) => d.id === args.documentId));
    }
    case "compare_documents":
      return out({
        id: "c1",
        document_a_id: args.documentAId,
        document_b_id: args.documentBId,
        template_id: null,
        comparison_type: "document_vs_document",
        differences: JSON.stringify(changes),
        summary:
          "3 changes found by comparing the words. Headers, footers, page numbers and line breaks are ignored.",
        ai_provider: "ollama",
        created_at: "",
      });
    case "delete_document":
    case "set_setting":
      return out(null);
    case "get_setting":
      return out(null);
    case "get_reports":
      return out([]);
    default:
      throw new Error(`The mock has no command called ${cmd}`);
  }
}
