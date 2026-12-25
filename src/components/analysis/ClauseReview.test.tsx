import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import ClauseReview from "./ClauseReview";
import { getClauseChecks } from "@/lib/commands";
import type { ClauseChecks, ExtractedClause } from "@/types";

vi.mock("@/lib/commands", () => ({ getClauseChecks: vi.fn() }));
const checksFor = vi.mocked(getClauseChecks);

const clause = (title: string, text: string): ExtractedClause => ({
  clause_type: title.toLowerCase(),
  title,
  text,
  section_reference: null,
  importance: "medium",
});
const clauses = [
  clause("Rent", "Rent is due monthly."),
  clause("Moon", "The Tenant shall insure the moon."),
];
const answer: ClauseChecks = {
  pages: [
    { page_number: 1, text: "Opening words." },
    { page_number: 2, text: "So: Rent is due monthly. End." },
  ],
  checks: [
    {
      state: "found",
      spans: [{ page: 2, start: 4, end: 23 }],
      several: false,
      before: "So:",
      after: null,
      skipped: ["Lease", "3"],
    },
    {
      state: "missing",
      spans: [],
      several: false,
      before: null,
      after: null,
      skipped: [],
    },
  ],
};
const row = (name: RegExp) => screen.findByRole("button", { name });

describe("ClauseReview", () => {
  beforeEach(() => {
    checksFor.mockReset().mockResolvedValue(answer);
  });

  it("marks each clause in words and counts the quotes found", async () => {
    render(<ClauseReview clauses={clauses} extractionId="e1" />);
    expect(await row(/Rent.*In the contract, page 2/)).toBeInTheDocument();
    expect(await row(/Moon.*Not confirmed/)).toBeInTheDocument();
    expect(
      screen.getByText(
        "1 of 2 quotes confirmed in the contract, 1 not confirmed.",
      ),
    ).toBeInTheDocument();
  });

  it("one click opens the contract at the highlighted sentence, Escape goes back", async () => {
    render(<ClauseReview clauses={clauses} extractionId="e1" />);
    const rent = await row(/Rent.*In the contract/);
    fireEvent.click(rent);
    const reader = screen.getByRole("region", { name: "Contract text" });
    const mark = reader.querySelector("mark");
    expect(mark).toHaveTextContent(/^Rent is due monthly$/);
    expect(screen.getByText(/opened below the list/)).toHaveClass("lg:hidden");
    // The words around the quote come first: the keyboard goes on only when asked to.
    expect(mark).not.toHaveFocus();
    expect(
      screen.getByText("Words just before it in the contract: “So:”"),
    ).toBeInTheDocument();
    expect(
      screen.getByText("Skipped at the page edge: “Lease”, “3”"),
    ).toBeInTheDocument();

    fireEvent.keyDown(reader, { key: "Escape" });
    expect(screen.queryByRole("region")).not.toBeInTheDocument();
    expect(rent).toHaveFocus();
    fireEvent.click(
      screen.getByRole("button", { name: "Show in the contract" }),
    );
    expect(screen.getByRole("region").querySelector("mark")).toHaveFocus();
  });

  it("opens no contract for a clause that is not confirmed and says why", async () => {
    render(<ClauseReview clauses={clauses} extractionId="e1" />);
    fireEvent.click(await row(/Rent.*In the contract/));
    fireEvent.click(await row(/Moon/));
    expect(screen.queryByRole("region")).not.toBeInTheDocument();
    expect(
      screen.getByText(/These words were not found in the contract/),
    ).toBeInTheDocument();
  });

  it("shows where words with another tick mark stand and does not call them missing", async () => {
    const marked = {
      ...answer.checks[0]!,
      state: "other_mark" as const,
      before: "\u25cb",
    };
    checksFor.mockResolvedValue({
      ...answer,
      checks: [marked, answer.checks[1]!],
    });
    render(<ClauseReview clauses={clauses} extractionId="e1" />);
    fireEvent.click(await row(/Rent.*Not confirmed, check the mark, page 2/));
    expect(
      screen.getByText(
        /stand in the contract, but a mark beside them.*Look there/,
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText(/not found in the contract/)).toBeNull();
    expect(
      screen.getByRole("button", { name: "Show in the contract" }),
    ).toBeInTheDocument();
    expect(
      screen.getByText(
        "0 of 2 quotes confirmed in the contract, 2 not confirmed.",
      ),
    ).toBeInTheDocument();
  });

  it("tells a quote too short to check from one that is missing", async () => {
    const short = { ...answer.checks[1]!, state: "too_short" as const };
    checksFor.mockResolvedValue({
      ...answer,
      checks: [answer.checks[0]!, short],
    });
    render(<ClauseReview clauses={clauses} extractionId="e1" />);
    fireEvent.click(await row(/Moon.*Too short to check/));
    expect(screen.getByText(/one or two words/)).toBeInTheDocument();
    expect(screen.queryByText(/not found in the contract/)).toBeNull();
  });

  it.each([
    [true, "Rent", ["BUTTON nearest", "MARK nearest"]],
    [false, "Rent", ["BUTTON nearest"]],
    [false, "Show in the contract", ["BUTTON nearest", "MARK center"]],
  ])(
    "keeps the clause, then the highlight in the window (wide: %s, click: %s)",
    async (matches, click, expected) => {
      const calls: string[] = [];
      Element.prototype.scrollIntoView = function (options) {
        calls.push(`${this.tagName} ${(options as { block: string }).block}`);
      };
      vi.stubGlobal("matchMedia", () => ({ matches }));
      render(<ClauseReview clauses={clauses} extractionId="e1" />);
      fireEvent.click(await row(/Rent.*In the contract/));
      if (click !== "Rent")
        fireEvent.click(screen.getByRole("button", { name: click }));
      expect(calls).toEqual(expected);
      vi.unstubAllGlobals();
      Reflect.deleteProperty(Element.prototype, "scrollIntoView");
    },
  );

  it.each([
    [
      "the answer belongs to other clauses",
      () => checksFor.mockResolvedValue({ ...answer, checks: [] }),
    ],
    ["the check fails", () => checksFor.mockRejectedValue(new Error("x"))],
  ])("marks nothing green when %s", async (_, arrange) => {
    arrange();
    render(<ClauseReview clauses={clauses} extractionId="e1" />);
    expect(
      await screen.findByText(/could not be checked against the contract/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/In the contract/)).not.toBeInTheDocument();
  });

  it("does not put the marks of an earlier reading on a new one", async () => {
    const { rerender } = render(
      <ClauseReview clauses={clauses} extractionId="e1" />,
    );
    await row(/Rent.*In the contract/);
    checksFor.mockReturnValue(new Promise(() => {}));
    fireEvent.click(await row(/Rent.*In the contract/));
    rerender(<ClauseReview clauses={clauses} extractionId="e2" />);
    expect(await row(/^Rent/)).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText(/In the contract/)).not.toBeInTheDocument();
    expect(screen.getByText(/^Checking the quotes/)).toBeInTheDocument();
  });
});
