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
    expect(notice).not.toHaveTextContent("Nothing is reported as missing");
  });

  it("says in words that a part reading is partial, not only in colour", () => {
    const part = { ...whole, complete: false, read_pages: [1, 2, 3] };
    render(<CoverageNotice coverage={part} />);
    const notice = screen.getByRole("status");
    expect(notice).toHaveTextContent("Only part of the contract was read");
    expect(notice).toHaveTextContent("Read pages 1-3 of 40");
    expect(notice).toHaveTextContent("Nothing is reported as missing");
    // The icon is decoration for screen readers.
    expect(notice.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
  });

  it("is never complete for text without pages", () => {
    render(<CoverageNotice coverage={{ ...whole, paged: false }} />);
    expect(screen.getByRole("status")).toHaveTextContent(
      "Read the stored text; pages could not be checked. Nothing is reported as missing",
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
});
