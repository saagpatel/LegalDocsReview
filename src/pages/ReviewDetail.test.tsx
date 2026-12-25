import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router";
import { describe, it, expect, vi, beforeEach } from "vitest";
import ReviewDetail from "./ReviewDetail";
import { invoke } from "@/__mocks__/tauri";

vi.mock("react-hot-toast", () => ({
  default: { error: vi.fn(), success: vi.fn() },
}));

const enc = new TextEncoder();
const PAGE1 = "Section 1. The Landlord leases the unit.";
const PAGE2 = "Café. Section 2. The Tenant shall pay rent of $900 on the 5th.";
const QUOTE = "The Tenant shall pay rent of $900 on the 5th.";

const doc = {
  id: "d1",
  filename: "sample.pdf",
  original_path: "",
  stored_path: "",
  file_hash: "h",
  file_size: 2048,
  contract_type: "lease",
  raw_text: "x",
  page_count: 2,
  processing_status: "analyzed",
  error_message: null,
  created_at: "2027-01-01",
  updated_at: "2027-01-01",
};

function wire(coverage: unknown) {
  const start = enc.encode("Café. Section 2. ").length;
  invoke.mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case "get_document":
        return doc;
      case "get_extractions":
        return [
          {
            id: "e1",
            extracted_data: JSON.stringify({
              clauses: [
                {
                  clause_type: "rent_and_payment",
                  title: "Rent",
                  text: QUOTE,
                  section_reference: null,
                  importance: "high",
                },
                {
                  clause_type: "governing_law",
                  title: "Governing law",
                  text: "Invented sentence.",
                  section_reference: null,
                  importance: "low",
                },
              ],
              ...(coverage ? { coverage } : {}),
            }),
          },
        ];
      case "get_risk_assessments":
        return [];
      case "get_clause_review":
        return {
          checks: [
            {
              confirmed: true,
              match_kind: "exact",
              score: 1,
              spans: [
                { page: 2, start, end: start + enc.encode(QUOTE).length },
              ],
            },
            { confirmed: false, match_kind: null, score: 0, spans: [] },
          ],
          expected_types: [
            "rent_and_payment",
            "governing_law",
            "security_deposit",
          ],
        };
      case "get_document_pages":
        return [
          { page_number: 1, text: PAGE1 },
          { page_number: 2, text: PAGE2 },
        ];
      default:
        return null;
    }
  });
}

function renderPage() {
  return render(
    <MemoryRouter initialEntries={["/documents/d1"]}>
      <Routes>
        <Route path="/documents/:id" element={<ReviewDetail />} />
      </Routes>
    </MemoryRouter>,
  );
}

beforeEach(() => {
  invoke.mockReset();
  Element.prototype.scrollIntoView = vi.fn();
});

describe("ReviewDetail reader", () => {
  it("opens the contract beside the clause, on the right page, and focuses the highlight", async () => {
    wire({
      page_count: 2,
      read_pages: [1, 2],
      windows_total: 1,
      windows_ok: 1,
      paged: true,
      complete: true,
    });
    renderPage();
    await waitFor(() =>
      expect(screen.getByTestId("coverage-line")).toHaveTextContent(
        "Read all 2 pages",
      ),
    );

    fireEvent.click(screen.getByRole("button", { name: /Rent/ }));
    fireEvent.click(screen.getByRole("button", { name: "Show in contract" }));

    await waitFor(() =>
      expect(screen.getByLabelText("Contract text")).toBeInTheDocument(),
    );
    const mark = document.querySelector("mark")!;
    expect(mark.textContent).toBe(QUOTE);
    expect(mark.closest("section")).toHaveAttribute("aria-label", "Page 2");
    await waitFor(() => expect(mark).toHaveFocus());
    // The contract page is still there to read next to the clause list.
    expect(screen.getByText("Extracted Clauses (2)")).toBeInTheDocument();
  });

  it("closing the reader returns focus to the button that opened it", async () => {
    wire({
      page_count: 2,
      read_pages: [1, 2],
      windows_total: 1,
      windows_ok: 1,
      paged: true,
      complete: true,
    });
    renderPage();
    await waitFor(() => screen.getByRole("button", { name: /Rent/ }));
    fireEvent.click(screen.getByRole("button", { name: /Rent/ }));
    const opener = screen.getByRole("button", { name: "Show in contract" });
    opener.focus();
    fireEvent.click(opener);
    await waitFor(() => expect(document.querySelector("mark")).toHaveFocus());
    fireEvent.keyDown(document.querySelector("mark")!, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByLabelText("Contract text")).not.toBeInTheDocument(),
    );
    await waitFor(() => expect(opener).toHaveFocus());
  });

  it("shows the three states and says Coverage unknown for an old result", async () => {
    wire(null);
    renderPage();
    await waitFor(() =>
      expect(screen.getByTestId("coverage-line")).toHaveTextContent(
        "Coverage unknown",
      ),
    );
    expect(screen.getByText(/In the contract/)).toBeInTheDocument();
    expect(screen.getByText("Not confirmed")).toBeInTheDocument();
    // Never "Not found" when the reading is not known to be complete.
    expect(screen.queryByText("Not found")).not.toBeInTheDocument();
    expect(screen.getByText("Not read")).toBeInTheDocument();
  });

  it("says Not found only on a full reading", async () => {
    wire({
      page_count: 2,
      read_pages: [1, 2],
      windows_total: 1,
      windows_ok: 1,
      paged: true,
      complete: true,
    });
    renderPage();
    await waitFor(() =>
      expect(screen.getByText("Not found")).toBeInTheDocument(),
    );
  });
});
