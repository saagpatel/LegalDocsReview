import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import Comparison from "./Comparison";
import { compareDocuments, listDocuments } from "@/lib/commands";
import type { ComparisonResult, Document } from "@/types";

vi.mock("@/lib/commands", () => ({
  listDocuments: vi.fn(),
  compareDocuments: vi.fn(),
}));

const answer = (summary: string, found: ComparisonResult) =>
  vi.mocked(compareDocuments).mockResolvedValue({
    summary,
    differences: JSON.stringify(found),
  } as Awaited<ReturnType<typeof compareDocuments>>);

async function compare() {
  render(<Comparison />);
  await screen.findAllByRole("option", { name: /first\.pdf/ });
  const choose = (label: string, value: string) =>
    fireEvent.change(screen.getByLabelText(label), { target: { value } });
  choose("First contract", "a");
  choose("Second contract", "b");
  fireEvent.click(screen.getByRole("button", { name: "Compare" }));
}

beforeEach(() => {
  vi.mocked(listDocuments).mockResolvedValue(
    ["a", "b"].map((id) => ({
      id,
      filename: id === "a" ? "first.pdf" : "second.pdf",
      contract_type: "lease",
      is_baseline: id === "b",
      raw_text: "text",
    })) as Document[],
  );
});

it("shows a dropped word in place, in words as well as in colour", async () => {
  answer("1 change found.", {
    changes: [
      {
        parts: [
          { op: "same", text: "The Tenant shall" },
          { op: "removed", text: "not" },
          { op: "same", text: "sublease" },
        ],
        page_a: 2,
        page_b: null,
        moved: true,
      },
    ],
    notes: [],
  });
  await compare();
  for (const label of ["First contract", "Second contract"]) {
    const groups = screen.getByLabelText(label).querySelectorAll("optgroup");
    expect([...groups].map((g) => `${g.label}: ${g.textContent}`)).toEqual([
      expect.stringMatching(/^Baselines: second\.pdf/),
      expect.stringMatching(/^Other contracts: first\.pdf/),
    ]);
  }
  const change = await screen.findByRole("listitem");
  expect(change.querySelector("del")).toHaveTextContent("not");
  expect(change).toHaveTextContent("The Tenant shall Removed: not. sublease");
  expect(change).toHaveTextContent("Moved: the same words stand in another");
  expect(change).toHaveTextContent("first: page 2, second: page not known");
  expect(screen.getByText("1 change found.")).toBeInTheDocument();

  // Another choice takes the old answer away.
  fireEvent.change(screen.getByLabelText("First contract"), {
    target: { value: "" },
  });
  expect(screen.queryByRole("listitem")).not.toBeInTheDocument();
});

it("shows what could not be compared and claims nothing beyond the summary", async () => {
  answer("No differences in the text that could be read.", {
    changes: [],
    notes: ["first.pdf: no text on page 3."],
  });
  await compare();
  expect(
    await screen.findByRole("heading", { name: "Notes" }),
  ).toBeInTheDocument();
  expect(screen.getByText("first.pdf: no text on page 3.")).toBeInTheDocument();
  expect(screen.queryByText(/No significant/)).not.toBeInTheDocument();
});

it("says what a comparison cannot see", () => {
  render(<Comparison />);
  expect(
    screen.getByText(/Words inside pictures or drawn as lines cannot be seen/),
  ).toHaveTextContent(
    "nor can text that is hidden or moved to another place on the page, nor a file that shows something other than its own text says.",
  );
});
