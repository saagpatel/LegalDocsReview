import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import ClauseTable from "./ClauseTable";
import type { ClauseCheck, Coverage, ExtractedClause } from "@/types";

const sampleClauses: ExtractedClause[] = [
  {
    clause_type: "confidentiality",
    title: "Confidentiality",
    text: "All information shared shall be kept confidential.",
    section_reference: "Section 3",
    importance: "high",
  },
  {
    clause_type: "governing_law",
    title: "Governing Law",
    text: "This agreement is governed by the laws of California.",
    section_reference: null,
    importance: "medium",
  },
];

describe("ClauseTable", () => {
  it("renders clause titles", () => {
    render(<ClauseTable clauses={sampleClauses} />);
    expect(screen.getByText("Confidentiality")).toBeInTheDocument();
    expect(screen.getByText("Governing Law")).toBeInTheDocument();
  });

  it("shows empty state when no clauses", () => {
    render(<ClauseTable clauses={[]} />);
    expect(screen.getByText("No clauses extracted yet")).toBeInTheDocument();
  });

  it("expands clause text on click", () => {
    render(<ClauseTable clauses={sampleClauses} />);
    expect(
      screen.queryByText("All information shared shall be kept confidential."),
    ).not.toBeInTheDocument();

    fireEvent.click(screen.getByText("Confidentiality"));
    expect(
      screen.getByText("All information shared shall be kept confidential."),
    ).toBeInTheDocument();
  });

  it("shows importance badges", () => {
    render(<ClauseTable clauses={sampleClauses} />);
    expect(screen.getByText("high")).toBeInTheDocument();
    expect(screen.getByText("medium")).toBeInTheDocument();
  });

  describe("three states", () => {
    const checks: ClauseCheck[] = [
      {
        confirmed: true,
        match_kind: "exact",
        score: 1,
        spans: [{ page: 4, start: 10, end: 60 }],
      },
      { confirmed: false, match_kind: null, score: 0, spans: [] },
    ];
    const full: Coverage = {
      page_count: 12,
      read_pages: [],
      windows_total: 1,
      windows_ok: 1,
      paged: true,
      complete: true,
    };

    it("marks a confirmed clause In the contract with its page, and a fake Not confirmed", () => {
      render(<ClauseTable clauses={sampleClauses} checks={checks} />);
      const green = screen.getByText(/In the contract/);
      expect(green).toHaveAttribute("data-mark", "in_contract");
      expect(green.textContent).toContain("p. 4");
      expect(green.className).toContain("green");
      const grey = screen.getByText("Not confirmed");
      expect(grey).toHaveAttribute("data-mark", "not_confirmed");
      expect(grey.className).toContain("gray");
    });

    it("lists an expected type the model never returned as Not found, on a full reading", () => {
      render(
        <ClauseTable
          clauses={sampleClauses}
          checks={checks}
          expectedTypes={["confidentiality", "governing_law", "remedies"]}
          coverage={full}
        />,
      );
      const row = screen.getByText("remedies").closest("[data-absent]");
      expect(row).toHaveTextContent("Not found");
      // A type the model did return, even unconfirmed, is not listed as absent.
      expect(
        document.querySelector('[data-absent="governing_law"]'),
      ).toBeNull();
    });

    it("says Not read, never Not found, on a part reading or when coverage is unknown", () => {
      const part = { ...full, complete: false, read_pages: [1, 2] };
      const { unmount } = render(
        <ClauseTable
          clauses={sampleClauses}
          checks={checks}
          expectedTypes={["remedies"]}
          coverage={part}
        />,
      );
      expect(screen.getByText("Not read")).toBeInTheDocument();
      expect(screen.queryByText("Not found")).not.toBeInTheDocument();
      unmount();
      render(
        <ClauseTable
          clauses={sampleClauses}
          checks={checks}
          expectedTypes={["remedies"]}
          coverage={null}
        />,
      );
      expect(screen.getByText("Not read")).toBeInTheDocument();
      expect(screen.queryByText("Not found")).not.toBeInTheDocument();
    });

    it("offers Show in contract only for a confirmed clause", () => {
      const onShow = vi.fn();
      render(
        <ClauseTable
          clauses={sampleClauses}
          checks={checks}
          onShowInContract={onShow}
        />,
      );
      fireEvent.click(screen.getByText("Governing Law"));
      expect(screen.queryByText("Show in contract")).not.toBeInTheDocument();
      expect(
        screen.getByText(/This quote was not found in the contract text/),
      ).toBeInTheDocument();
      fireEvent.click(screen.getByText("Confidentiality"));
      fireEvent.click(screen.getByText("Show in contract"));
      expect(onShow).toHaveBeenCalledWith(0);
    });

    it("rows are real buttons that say whether they are open", () => {
      render(<ClauseTable clauses={sampleClauses} checks={checks} />);
      const row = screen.getByRole("button", { name: /Confidentiality/ });
      expect(row).toHaveAttribute("aria-expanded", "false");
      fireEvent.click(row);
      expect(row).toHaveAttribute("aria-expanded", "true");
    });
  });
});
