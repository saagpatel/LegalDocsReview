import { act, fireEvent, render, screen, within } from "@testing-library/react";
import toast, { type Toast } from "react-hot-toast";
import { Link, MemoryRouter, Route, Routes } from "react-router";
import { expect, it, vi } from "vitest";
import { invoke } from "@/__mocks__/tauri";
import ReviewDetail from "./ReviewDetail";

vi.mock("react-hot-toast", () => ({
  default: { error: vi.fn(), success: vi.fn(), dismiss: vi.fn() },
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
        // The second one is a copy of a template, which has no file.
        stored_path: first ? "/data/documents/one.pdf" : "",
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

const inQuestion = (name: string) =>
  within(screen.getByRole("alertdialog")).getByRole("button", { name });

it("asks before a document is deleted, and Keep deletes nothing", async () => {
  invoke.mockClear();
  let fail = (_: Error) => {};
  open({ delete_document: new Promise((_, reject) => (fail = reject)) });
  const button = await screen.findByRole("button", { name: "Delete" });
  const deletes = () =>
    invoke.mock.calls.filter(([command]) => command === "delete_document");
  fireEvent.click(button);
  const question = screen.getByRole("alertdialog", {
    name: "Delete “one.pdf”?",
  });
  expect(question).toHaveTextContent("its reports with their text files");
  expect(question).toHaveTextContent(
    "unless an earlier version of the app made it",
  );
  expect(inQuestion("Keep")).toHaveFocus();
  fireEvent.click(inQuestion("Keep"));
  expect(question).not.toBeInTheDocument();
  expect(button).toHaveFocus();
  expect(deletes()).toHaveLength(0);
  // A delete that fails leaves the page and the keyboard where they were.
  fireEvent.click(button);
  fireEvent.click(inQuestion("Delete"));
  fail(new Error("busy"));
  await vi.waitFor(() =>
    expect(toast.error).toHaveBeenCalledWith(
      "one.pdf could not be deleted: busy",
    ),
  );
  expect(deletes()).toEqual([["delete_document", { documentId: "one" }]]);
  expect(button).toHaveFocus();
  expect(button).toHaveAttribute("aria-disabled", "false");
});

it("lets the second click of a double click do nothing", async () => {
  open({});
  const button = await screen.findByRole("button", { name: "Delete" });
  fireEvent.click(button);
  const question = screen.getByRole("alertdialog");
  // It lands on what is around the question, and later on what was behind it.
  expect(fireEvent.mouseDown(question, { detail: 2 })).toBe(false);
  fireEvent.click(question, { detail: 2 });
  expect(question).toBeInTheDocument();
  fireEvent.click(inQuestion("Keep"));
  fireEvent.click(button, { detail: 2 });
  expect(screen.queryByRole("alertdialog")).toBeNull();
});

it("closes the question when the page moves on to another document", async () => {
  open({});
  fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
  await goToSecond();
  expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
});

it("closes the question when an analysis fails and the page is drawn anew", async () => {
  let fail = (_: Error) => {};
  open({ analyze_document: new Promise((_, reject) => (fail = reject)) });
  fireEvent.click(
    await screen.findByRole("button", { name: /^(Run|Re-?run|Analy)/ }),
  );
  const before = screen.getByRole("button", { name: "Delete" });
  fireEvent.click(before);
  // The next answers take a moment, so that the waiting page is drawn in between.
  const answer = invoke.getMockImplementation()!;
  invoke.mockImplementation(async (...asked) => {
    await new Promise((done) => setTimeout(done));
    return answer(...asked);
  });
  fail(new Error("no answer"));
  await vi.waitFor(() => expect(before).not.toBeInTheDocument());
  await screen.findByRole("button", { name: "Delete" });
  expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
});

it("speaks of no file for a contract that was pasted in", async () => {
  open({});
  for (const label of ["Uploaded", "File Size", "Hash"])
    expect(await screen.findByText(label)).toBeInTheDocument();
  await goToSecond();
  expect(screen.getByText("Added")).toBeInTheDocument();
  for (const label of ["Uploaded", "File Size", "Hash"])
    expect(screen.queryByText(label)).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Delete" }));
  const question = screen.getByRole("alertdialog");
  expect(question).toHaveTextContent("its reports with their text files");
  expect(question).not.toHaveTextContent(/PDF|uploaded/);
});

it("says when a deleted document's file was not found", async () => {
  invoke.mockImplementation(async (command: string) => {
    if (command === "get_document")
      return {
        id: "one",
        filename: "one.pdf",
        file_size: 1,
        contract_type: "lease",
        raw_text: "text",
        processing_status: "extracted",
      };
    if (command === "delete_document")
      return "Its file was not found: /data/documents/gone.pdf.";
    return [];
  });
  render(
    <MemoryRouter initialEntries={["/documents/one"]}>
      <Routes>
        <Route path="/" element={<p>Home</p>} />
        <Route path="/documents/:id" element={<ReviewDetail />} />
      </Routes>
    </MemoryRouter>,
  );
  const button = await screen.findByRole("button", { name: "Delete" });
  fireEvent.click(button);
  fireEvent.click(inQuestion("Delete"));
  expect(button).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(button);
  expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  await screen.findByText("Home");
  const deletes = invoke.mock.calls.filter(([c]) => c === "delete_document");
  expect(deletes).toHaveLength(1);
  // It stays until somebody closes it, because nothing else says where the file is.
  const [message, options] = vi.mocked(toast.success).mock.lastCall!;
  expect(options).toEqual({ duration: Infinity });
  const said = message as (shown: Toast) => React.ReactElement;
  render(said({ id: "t1" } as Toast));
  expect(
    screen.getByText(/one.pdf was deleted. Its file was not found: .data/),
  ).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(toast.dismiss).toHaveBeenCalledWith("t1");
});

it("stays on the document the person went to while a delete ran", async () => {
  let done = (_: string | null) => {};
  open({ delete_document: new Promise((resolve) => (done = resolve)) });
  fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
  fireEvent.click(inQuestion("Delete"));
  await goToSecond();
  await act(async () => done(null));
  expect(toast.success).toHaveBeenLastCalledWith("one.pdf was deleted");
  expect(screen.getByRole("heading", { name: "two.pdf" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Delete" })).toBeEnabled();
});

it("starts one analysis for a double click", async () => {
  invoke.mockClear();
  open({ analyze_document: new Promise(() => {}) });
  const run = await screen.findByRole("button", { name: /^Run AI/ });
  // Both before the page is drawn again.
  act(() => {
    run.click();
    run.click();
  });
  const started = invoke.mock.calls.filter(
    ([command]) => command === "analyze_document",
  );
  expect(started).toHaveLength(1);
});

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

it.each([
  [null, /Quotes not checked for this score/],
  [0, null],
  [1, /Quotes checked by other rules for this score/],
])(
  "says when a stored score left out %s clauses and today it would be 0",
  async (leftOut, note) => {
    const risk = {
      extraction_id: "e1",
      overall_score: 40,
      risk_level: "medium",
      flags: "[]",
      summary: null,
      unconfirmed_clauses: leftOut,
    };
    open({ get_risk_assessments: Promise.resolve([risk]) });
    await screen.findByText(/1 of 1 quotes confirmed/);
    expect(screen.getByText("40/100")).toBeInTheDocument();
    if (note) expect(await screen.findByRole("note")).toHaveTextContent(note);
    else expect(screen.queryByRole("note")).toBeNull();
  },
);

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

/** The word "Baseline" under the name keeps its room when it is hidden. */
const mark = () =>
  screen.getByText(/· Baseline$/).getAttribute("aria-hidden") === "true"
    ? "hidden"
    : "shown";

it("marks a document as a baseline and takes the mark away again", async () => {
  open({});
  const button = await screen.findByRole("button", { name: "Use as baseline" });
  button.focus();
  fireEvent.click(button);
  // A second press before the answer asks for nothing.
  fireEvent.click(button);
  await vi.waitFor(() => expect(mark()).toBe("shown"));
  const asked = () =>
    invoke.mock.calls.filter(([command]) => /baseline/.test(String(command)));
  expect(asked()).toEqual([["mark_baseline", { documentId: "one" }]]);
  expect(button).toHaveAccessibleName("Remove baseline mark");
  fireEvent.click(button, { detail: 2 });
  expect(asked()).toHaveLength(1);
  // Neither does Enter held down. Its first press does, and a held Tab goes on.
  expect(fireEvent.keyDown(button, { key: "Enter", repeat: true })).toBe(false);
  expect(fireEvent.keyDown(button, { key: "Enter" })).toBe(true);
  expect(fireEvent.keyDown(button, { key: "Tab", repeat: true })).toBe(true);

  fireEvent.click(button);
  await vi.waitFor(() =>
    expect(button).toHaveAccessibleName("Use as baseline"),
  );
  expect(asked()[1]).toEqual(["unmark_baseline", { documentId: "one" }]);
  expect(mark()).toBe("hidden");
  // The same button all along, so the keyboard keeps its place.
  expect(button).toHaveFocus();
});

it("keeps the button and says so when the mark is refused", async () => {
  const refused = Promise.reject(new Error("disk full"));
  refused.catch(() => {});
  open({ mark_baseline: refused });
  const button = await screen.findByRole("button", { name: "Use as baseline" });
  fireEvent.click(button);
  await vi.waitFor(() =>
    expect(toast.error).toHaveBeenCalledWith(
      "one.pdf could not be marked: disk full",
    ),
  );
  expect(button).toHaveAccessibleName("Use as baseline");
  expect(mark()).toBe("hidden");
});

it("keeps a new mark when an older read of the document arrives after it", async () => {
  const slow: Record<string, Promise<unknown>> = {
    analyze_document: Promise.resolve({
      extraction_id: "e2",
      extraction_data: clauses("New"),
      overall_score: 10,
      risk_level: "low",
      risk_flags: [],
      summary: "",
    }),
  };
  open(slow);
  const analyze = await screen.findByRole("button", { name: /^Run AI/ });
  let answer: (value: unknown) => void = () => {};
  slow.get_document = new Promise((done) => (answer = done));
  fireEvent.click(analyze);
  await screen.findByText("New");
  fireEvent.click(screen.getByRole("button", { name: "Use as baseline" }));
  await vi.waitFor(() => expect(mark()).toBe("shown"));
  await act(async () =>
    answer({
      id: "one",
      filename: "one.pdf",
      file_size: 1,
      contract_type: "lease",
      raw_text: "text",
      processing_status: "analyzed",
      is_baseline: false,
    }),
  );
  // The rest of the answer counts, only its mark is out of date.
  expect(screen.getByText(/· Analyzed/)).toBeInTheDocument();
  expect(mark()).toBe("shown");
});

it("still shows the mark when taking it away is refused", async () => {
  const refused = Promise.reject(new Error("disk full"));
  refused.catch(() => {});
  open({ unmark_baseline: refused });
  const button = await screen.findByRole("button", { name: "Use as baseline" });
  fireEvent.click(button);
  await vi.waitFor(() => expect(mark()).toBe("shown"));
  fireEvent.click(button);
  await vi.waitFor(() =>
    expect(toast.error).toHaveBeenCalledWith(
      "The baseline mark of one.pdf could not be removed: disk full",
    ),
  );
  expect(button).toHaveAccessibleName("Remove baseline mark");
});

// A label that gets shorter lets the next button slide under the pointer, and the second click of a
// double click then hits it. Once that was Delete. So both labels are always there and give the width.
it("keeps both labels in each button that changes, the unused one unseen", async () => {
  const never = new Promise(() => {});
  open({
    get_risk_assessments: Promise.resolve([
      { extraction_id: "e1", overall_score: 1, risk_level: "low", flags: "[]" },
    ]),
    analyze_document: never,
    generate_report: never,
  });
  for (const [before, after] of [
    ["Use as baseline", "Remove baseline mark"],
    ["Generate Report", "Generating..."],
    ["Run AI Analysis", "Analyzing..."],
  ] as const) {
    const button = await screen.findByRole("button", { name: before });
    const label = (text: string) => within(button).getByText(text);
    const unseen = (text: string) => {
      expect(label(text)).toHaveAttribute("aria-hidden", "true");
      expect(label(text)).toHaveClass("invisible");
    };
    const seen = (text: string) => {
      expect(label(text)).toHaveAttribute("aria-hidden", "false");
      expect(label(text)).not.toHaveClass("invisible");
    };
    seen(before);
    unseen(after);
    fireEvent.click(button);
    await vi.waitFor(() => expect(button).toHaveAccessibleName(after));
    seen(after);
    unseen(before);
  }
});
