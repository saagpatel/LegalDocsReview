import { act, fireEvent, render, screen } from "@testing-library/react";
import { Link, MemoryRouter, Route, Routes } from "react-router";
import { expect, it, vi } from "vitest";
import { invoke } from "@/__mocks__/tauri";
import ReviewDetail from "./ReviewDetail";

vi.mock("react-hot-toast", () => ({
  default: { error: vi.fn(), success: vi.fn() },
}));

const clauses = (title: string) => ({
  clauses: [
    { clause_type: "rent", title, text: `${title} text`, importance: "low" },
  ],
});
const checks = (text: string) => ({
  pages: [{ page_number: 1, text }],
  checks: [{ state: "found", spans: [{ page: 1, start: 0, end: 5 }] }],
});

/** Two documents. The first has a stored reading, the second has none. */
function open(slow: Record<string, Promise<unknown>>) {
  invoke.mockImplementation(async (command: string, args) => {
    const { documentId, extractionId } = args as Record<string, string>;
    const first = documentId === "one";
    if (slow[command]) return slow[command];
    if (command === "get_document")
      return {
        id: documentId,
        filename: `${documentId}.pdf`,
        file_size: 1,
        contract_type: "lease",
        raw_text: "text",
        processing_status: "extracted",
      };
    if (command === "get_extractions" && first)
      return [{ id: "e1", extracted_data: JSON.stringify(clauses("Stored")) }];
    if (command === "get_clause_checks")
      return checks(`Contract of ${extractionId}`);
    return [];
  });
  render(
    <MemoryRouter initialEntries={["/documents/one"]}>
      <Link to="/documents/two">Second</Link>
      <Routes>
        <Route path="/documents/:id" element={<ReviewDetail />} />
      </Routes>
    </MemoryRouter>,
  );
}

const goToSecond = async () => {
  fireEvent.click(screen.getByText("Second"));
  await screen.findByRole("heading", { name: "two.pdf" });
};

it("drops an analysis that arrives after the page moved to another document", async () => {
  let answer: (value: unknown) => void = () => {};
  open({ analyze_document: new Promise((done) => (answer = done)) });
  fireEvent.click(await screen.findByRole("button", { name: /^Run AI/ }));
  await goToSecond();
  await act(async () =>
    answer({
      extraction_id: "e2",
      extraction_data: clauses("Late"),
      overall_score: 88,
      risk_level: "high",
      risk_flags: [],
      summary: "Late summary",
    }),
  );
  expect(screen.queryByText(/Late/)).not.toBeInTheDocument();
  expect(screen.queryByText("88/100")).not.toBeInTheDocument();
});

it("takes the open contract and the clauses away with their document", async () => {
  open({});
  fireEvent.click(
    await screen.findByRole("button", { name: /^Stored.*In the contract/ }),
  );
  expect(screen.getByRole("region", { name: "Contract text" })).toBeVisible();
  await goToSecond();
  expect(screen.queryByText("Contract text")).not.toBeInTheDocument();
  expect(screen.queryByText("Stored")).not.toBeInTheDocument();
});

it("marks a document as a baseline and says so", async () => {
  open({});
  const button = await screen.findByRole("button", { name: "Use as baseline" });
  button.focus();
  fireEvent.click(button);
  expect(await screen.findByText(/· Baseline$/)).toBeInTheDocument();
  expect(invoke).toHaveBeenCalledWith("mark_baseline", { documentId: "one" });
  // The keyboard keeps its place, and a second press asks for nothing.
  expect(button).toHaveFocus();
  expect(button).toHaveTextContent("Marked as baseline");
  const asked = invoke.mock.calls.length;
  fireEvent.click(button);
  expect(invoke).toHaveBeenCalledTimes(asked);
});
