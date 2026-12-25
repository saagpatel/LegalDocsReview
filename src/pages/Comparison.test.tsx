import { render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi, beforeEach } from "vitest";
import Comparison, { ChangeCard } from "./Comparison";
import { invoke } from "@/__mocks__/tauri";
import type { Change, Document } from "@/types";

vi.mock("react-hot-toast", () => ({
  default: { error: vi.fn(), success: vi.fn() },
}));

const doc = (
  id: string,
  name: string,
  extra: Partial<Document> = {},
): Document => ({
  id,
  filename: name,
  original_path: "",
  stored_path: "",
  file_hash: "h",
  file_size: 1,
  contract_type: "lease",
  raw_text: "text",
  page_count: 1,
  processing_status: "extracted",
  error_message: null,
  created_at: "2026-01-01",
  updated_at: "2026-01-01",
  is_baseline: false,
  ...extra,
});

const change: Change = {
  kind: "replaced",
  segments: [
    { op: "equal", text: "The Tenant shall pay" },
    { op: "delete", text: "1450" },
    { op: "insert", text: "1540" },
    { op: "equal", text: "dollars" },
  ],
  text_a: "The Tenant shall pay 1450 dollars",
  text_b: "The Tenant shall pay 1540 dollars",
  page_a: 2,
  page_b: 3,
  passage_a: "",
  passage_b: "",
  explanation: null,
};

beforeEach(() => invoke.mockReset());

describe("ChangeCard", () => {
  it("shows removed and added words apart, with both page numbers", () => {
    render(
      <ol>
        <ChangeCard change={change} index={0} />
      </ol>,
    );
    expect(screen.getByLabelText("Removed: 1450").tagName).toBe("DEL");
    expect(screen.getByLabelText("Added: 1540").tagName).toBe("INS");
    expect(screen.getByText(/old page 2, new page 3/)).toBeInTheDocument();
    expect(screen.queryByText(/What it means/)).not.toBeInTheDocument();
  });

  it("shows the explanation only when there is one", () => {
    render(
      <ol>
        <ChangeCard
          change={{ ...change, explanation: "The rent went up." }}
          index={0}
        />
      </ol>,
    );
    expect(screen.getByText("The rent went up.")).toBeInTheDocument();
  });
});

describe("Comparison page", () => {
  it("lists baseline documents first and works with no AI at all", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "list_documents")
        return [
          doc("a", "old.pdf"),
          doc("b", "Standard lease", { is_baseline: true }),
        ];
      if (cmd === "compare_documents")
        return {
          id: "c",
          document_a_id: "a",
          document_b_id: "b",
          template_id: null,
          comparison_type: "document_vs_document",
          differences: JSON.stringify([change]),
          summary: "1 change found by comparing the words.",
          ai_provider: null,
          created_at: "",
        };
      return null;
    });
    render(<Comparison />);
    await waitFor(() =>
      expect(screen.getAllByText(/Standard lease/).length).toBeGreaterThan(0),
    );
    expect(
      document.querySelector('optgroup[label="Baseline documents"]'),
    ).not.toBeNull();
    fireEvent.change(screen.getByLabelText(/Old version/), {
      target: { value: "a" },
    });
    fireEvent.change(screen.getByLabelText(/New version/), {
      target: { value: "b" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Compare/ }));
    await waitFor(() =>
      expect(screen.getByText("Changes (1)")).toBeInTheDocument(),
    );
    expect(screen.getByRole("status")).toHaveTextContent("1 change found");
  });

  it("says plainly when nothing changed, and never says 'significant'", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "list_documents")
        return [doc("a", "a.pdf"), doc("b", "b.pdf")];
      if (cmd === "compare_documents")
        return {
          id: "c",
          document_a_id: "a",
          document_b_id: "b",
          template_id: null,
          comparison_type: "x",
          differences: "[]",
          summary: "No differences in the words.",
          ai_provider: null,
          created_at: "",
        };
      return null;
    });
    render(<Comparison />);
    await waitFor(() => screen.getAllByText(/a\.pdf/));
    fireEvent.change(screen.getByLabelText(/Old version/), {
      target: { value: "a" },
    });
    fireEvent.change(screen.getByLabelText(/New version/), {
      target: { value: "b" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Compare/ }));
    await waitFor(() =>
      expect(screen.getByText("Changes (0)")).toBeInTheDocument(),
    );
    expect(
      screen.getAllByText(/No differences in the words/).length,
    ).toBeGreaterThan(0);
    expect(screen.queryByText(/significant/i)).not.toBeInTheDocument();
  });
});
