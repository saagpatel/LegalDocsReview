import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import CoverageNotice from "./CoverageNotice";
import type { Coverage } from "@/types";

const whole: Coverage = {
  page_count: 40,
  read_pages: [],
  windows_total: 1,
  windows_ok: 1,
  paged: true,
  complete: true,
};

describe("CoverageNotice", () => {
  it("shows the coverage line for a whole reading", () => {
    render(<CoverageNotice coverage={whole} />);
    const notice = screen.getByRole("status");
    expect(notice).toHaveTextContent("Whole contract read. Read all 40 pages");
    expect(notice).not.toHaveTextContent(
      "A clause not listed here may be in the parts that were not read",
    );
  });

  it("warns about an older reading that overlooked a part that failed", () => {
    const failed = { ...whole, windows_total: 5, windows_ok: 4 };
    render(<CoverageNotice coverage={{ ...failed, thin_pages: [2] }} />);
    const notice = screen.getByRole("status");
    expect(notice).toHaveTextContent("Only part of the contract was read");
    expect(notice).toHaveTextContent("Run the analysis again.");
  });

  it("says in words that a part reading is partial, not only in colour", () => {
    const part = { ...whole, complete: false, read_pages: [1, 2, 3] };
    render(<CoverageNotice coverage={part} />);
    const notice = screen.getByRole("status");
    expect(notice).toHaveTextContent("Only part of the contract was read");
    expect(notice).toHaveTextContent("Read pages 1-3 of 40");
    expect(notice).toHaveTextContent(
      "A clause not listed here may be in the parts that were not read",
    );
    // The icon is decoration for screen readers.
    expect(notice.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
  });

  it("is never complete for text without pages", () => {
    render(<CoverageNotice coverage={{ ...whole, paged: false }} />);
    expect(screen.getByRole("status")).toHaveTextContent(
      "Read the stored text; pages could not be checked. A clause not listed here may be in the parts that were not read",
    );
    expect(screen.getByRole("status")).toHaveTextContent(
      "Only part of the contract was read",
    );
  });

  it("says when a result has no recorded coverage", () => {
    render(<CoverageNotice coverage={null} />);
    expect(screen.getByRole("status")).toHaveTextContent(
      "Reading coverage not recorded. Coverage unknown",
    );
  });

  it("is amber, not green, when pages hold almost nothing", () => {
    const thin = { ...whole, thin_pages: [2, 3] };
    render(<CoverageNotice coverage={thin} />);
    const notice = screen.getByRole("status");
    expect(notice).toHaveTextContent(
      "Pages with very little text may be scans",
    );
    expect(notice).toHaveTextContent(
      "Pages 2-3 have very little text; they may be scans",
    );
    expect(notice).not.toHaveTextContent("Whole contract read");
    expect(notice).toHaveTextContent("Went through all 40 pages.");
    expect(notice).not.toHaveTextContent("Read all 40 pages");
    expect(notice).toHaveTextContent(
      "A clause not listed here may be on the pages with very little text.",
    );
    expect(notice).not.toHaveTextContent("parts that were not read");
  });

  it("keeps the status box on the page, empty, and fills it when a result arrives", () => {
    const { rerender } = render(
      <CoverageNotice coverage={null} show={false} />,
    );
    const box = screen.getByRole("status");
    expect(box).toBeEmptyDOMElement();
    rerender(<CoverageNotice coverage={whole} show />);
    expect(screen.getByRole("status")).toBe(box);
    expect(box).toHaveTextContent("Whole contract read");
  });
});
