import { fireEvent, render, screen, within } from "@testing-library/react";
import axe from "axe-core";
import { MemoryRouter } from "react-router";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@/__mocks__/tauri";
import { open as pickFile } from "@/__mocks__/tauri-dialog";
import toast from "react-hot-toast";
import App from "./App";

vi.mock("react-hot-toast", () => ({
  default: Object.assign(vi.fn(), { error: vi.fn(), success: vi.fn() }),
}));

const doc = {
  id: "d1",
  filename: "sample.pdf",
  stored_path: "/app/3f_sample.pdf",
  file_hash: "3f1c9ab0",
  file_size: 48213,
  contract_type: "lease",
  raw_text: "Section 1. The tenant pays rent.",
  page_count: 3,
  processing_status: "analyzed",
  error_message: null,
  created_at: "2027-01-05 09:00:00",
};
const clause = { clause_type: "rent", title: "Rent", text: "1,000 a month." };
const coverage = { page_count: 3, read_pages: [1, 2], paged: true };
const flag = { category: "term", severity: "medium", description: "No end" };
const risk = { extraction_id: "e1", overall_score: 40, risk_level: "medium" };
const difference = { category: "rent", diff_type: "wording", text_a: "a" };
const analyzed = {
  get_extractions: [
    {
      id: "e2",
      extracted_data: JSON.stringify({ clauses: [clause], coverage }),
    },
  ],
  get_risk_assessments: [{ ...risk, flags: JSON.stringify([flag]) }],
};
const template = { id: "t1", name: "Standard lease", raw_text: "Section 1." };
const secondTemplate = { ...template, id: "t2", name: "Old lease" };
const report = { id: "p1", report_type: "full_analysis", content: "Report" };
const comparison = {
  summary: "The rent goes up.",
  differences: JSON.stringify([difference]),
};

type Replies = Record<string, unknown>;
const usual: Replies = {
  list_documents: [
    doc,
    {
      ...doc,
      id: "d2",
      filename: "second.pdf",
      stored_path: "/app/second.pdf",
    },
  ],
  get_document: doc,
  get_document_stats: { total: 2, analyzed: 2, pending: 0, failed: 0 },
  get_extractions: [],
  get_risk_assessments: [],
  list_templates: [template, secondTemplate],
  get_reports: [report],
  compare_documents: comparison,
};

const press = async (name: string | RegExp) =>
  fireEvent.click(await screen.findByRole("button", { name }));
const choose = async (label: string, value: string) =>
  fireEvent.change(await screen.findByLabelText(label), { target: { value } });
async function compare() {
  await screen.findAllByRole("option", { name: /second/ });
  await choose("Document A", "d1");
  await choose("Document B", "d2");
  await press("Compare");
}
async function uploadFile() {
  await press("Select a PDF");
  await screen.findByText("A PDF is selected");
  await press(/^Upload & Extract/);
}
const never = new Promise(() => {});
const failed = { fails: "It broke" };

// prettier-ignore
/** Every screen and state: a name, the address, the text that shows it is there, and how to get to it. */
const SCREENS: [
  name: string,
  path: string,
  shows: string | RegExp,
  steps?: () => Promise<unknown>,
  replies?: Replies,
][] = [
  ["Dashboard", "/", "Recent Documents"],
  ["Dashboard, empty", "/", "No documents yet", undefined, { list_documents: [] }],
  ["Dashboard, waiting", "/", "Loading documents", undefined, { list_documents: never }],
  ["Dashboard, error", "/", /^Failed to load/, undefined, { list_documents: failed }],
  ["Upload", "/upload", "Select a PDF"],
  ["Upload, chosen", "/upload", "A PDF is selected", () => press("Select a PDF")],
  ["Upload, busy", "/upload", /^Uploading/, uploadFile, { upload_document: never }],
  ["Document, not analyzed", "/documents/d1", "Extracted Text"],
  ["Document, busy", "/documents/d1", /^Analyzing the/, () => press(/^Run/), { analyze_document: never }],
  ["Document, writing a report", "/documents/d1", /^Writing the/, () => press(/^Generate/), { ...analyzed, generate_report: never }],
  ["Document, error", "/documents/d1", "It broke", undefined, { get_document: failed }],
  ["Document, analyzed", "/documents/d1", /^Read pages 1-2 of 3/, undefined, analyzed],
  ["Document, clause open", "/documents/d1", /From an earlier/, () => press(/^Rent/), analyzed],
  ["Document, asked to delete", "/documents/d1", /^Delete “sample/, () => press("Delete")],
  ["Comparison", "/compare", "Document Comparison"],
  ["Comparison, busy", "/compare", /^Comparing the/, compare, { compare_documents: never }],
  ["Comparison, done", "/compare", "The rent goes up.", compare],
  ["Templates", "/templates", "Standard lease"],
  ["Templates, empty", "/templates", "No templates yet", undefined, { list_templates: [] }],
  ["Templates, new", "/templates", "Contract Text", () => press(/^New/)],
  ["Template, asked to delete", "/templates", /^Delete “Standard/, () => press(/^Delete template Standard/)],
  ["Reports", "/reports/d1", "Report Preview"],
  ["Reports, empty", "/reports/d1", /^No reports/, undefined, { get_reports: [] }],
  ["Settings, Ollama", "/settings", "Ollama URL"],
  ["Settings, Claude", "/settings", "Claude API Key", () => choose("AI Provider", "claude")],
  ["Settings, OpenAI", "/settings", "OpenAI API Key", () => choose("AI Provider", "openai")],
];

function show(path: string, replies: Replies = {}) {
  const all: Replies = { ...usual, ...replies };
  invoke.mockImplementation(async (command: string, args: unknown) => {
    // Answers take a moment, so that the page is drawn in between.
    await new Promise((done) => setTimeout(done));
    if (all[command] === failed) throw new Error(failed.fails);
    const reply = all[command] ?? null;
    return typeof reply === "function" ? reply(args) : reply;
  });
  render(
    <MemoryRouter initialEntries={[path]}>
      <App />
    </MemoryRouter>,
  );
}

async function violations() {
  const result = await axe.run(document.body, {
    // Colors need a real browser, and the page frame belongs to index.html.
    rules: { "color-contrast": { enabled: false }, region: { enabled: false } },
  });
  return result.violations.flatMap((v) =>
    v.nodes.map((n) => `${v.id}: ${n.html}`),
  );
}

beforeEach(() => {
  invoke.mockReset();
  pickFile.mockResolvedValue("/made/up/lease.pdf");
});

describe("Every control has a name", () => {
  it.each(SCREENS)("%s", async (_name, path, shows, steps, replies) => {
    show(path, replies);
    await steps?.();
    await screen.findByText(shows);
    expect(await violations()).toEqual([]);
  });

  it("covers every page the app has", () => {
    const pages = Object.keys(import.meta.glob("./pages/*.tsx")).filter(
      (file) => !file.includes(".test."),
    ).length;
    const paths = new Set(SCREENS.map(([, path]) => path.split("/")[1]));
    expect(paths.size).toBe(pages);
  });

  it("fails for a button and a field without a name", async () => {
    render(
      <>
        <button>
          <svg />
        </button>
        <input />
      </>,
    );
    expect(await violations()).toEqual([
      expect.stringMatching(/^button-name/),
      expect.stringMatching(/^label/),
    ]);
  });
});

it("says whether a clause is open or closed", async () => {
  show("/documents/d1", analyzed);
  const row = await screen.findByRole("button", { name: /^Rent/ });
  expect(row).toHaveAttribute("aria-expanded", "false");
  fireEvent.click(row);
  expect(row).toHaveAttribute("aria-expanded", "true");
});

it("reads the contract types as one group and says which is chosen", async () => {
  show("/upload");
  const group = screen.getByRole("group", { name: "Contract Type" });
  const lease = screen.getByRole("button", { name: "Lease Agreement" });
  expect(group).toContainElement(lease);
  expect(lease).toHaveAttribute("aria-pressed", "false");
  fireEvent.click(lease);
  expect(lease).toHaveAttribute("aria-pressed", "true");
});

it("keeps the keyboard in place when a file is chosen and removed", async () => {
  show("/upload");
  const select = screen.getByRole("button", { name: "Select a PDF" });
  select.focus();
  fireEvent.click(select);
  await screen.findByRole("button", { name: "Select another PDF" });
  expect(select).toHaveFocus();
  await press(/^Remove/);
  expect(select).toHaveFocus();
});

it("leaves the keyboard alone at the start and on a menu link", async () => {
  show("/");
  await screen.findByText("Recent Documents");
  expect(document.body).toHaveFocus();
  const link = screen.getByRole("link", { name: "Settings" });
  link.focus();
  fireEvent.click(link);
  await screen.findByLabelText("Ollama URL");
  expect(link).toHaveFocus();
});

it("speaks through one region that is there before, during and after", async () => {
  let fail = (_: Error) => {};
  const job = new Promise((_, reject) => (fail = reject));
  job.catch(() => {});
  show("/documents/d1", { analyze_document: job });
  const run = await screen.findByRole("button", { name: /^Run/ });
  const region = screen.getByTestId("status");
  expect(region).toHaveAttribute("role", "status");
  await vi.waitFor(() => expect(region).toBeEmptyDOMElement());
  run.focus();
  fireEvent.click(run);
  await vi.waitFor(() =>
    expect(region).toHaveTextContent("Analyzing the contract"),
  );
  fail(new Error("It broke"));
  // The page is read again, so its button is a new one.
  await vi.waitFor(() => expect(screen.getByRole("main")).toHaveFocus());
  expect(screen.getByTestId("status")).toBe(region);
  await vi.waitFor(() => expect(region).toBeEmptyDOMElement());
});

it("goes on from the page after a template is created", async () => {
  show("/templates");
  await press("New Template");
  await choose("Name", "Mine");
  await choose("Contract Text", "Section 1.");
  const create = screen.getByRole("button", { name: "Create Template" });
  create.focus();
  fireEvent.click(create);
  await vi.waitFor(() => expect(screen.getByRole("main")).toHaveFocus());
});

it("goes on from the new page when the button that led to it is gone", async () => {
  show("/documents/d1");
  const back = await screen.findByRole("button", { name: /^Back/ });
  back.focus();
  fireEvent.click(back);
  await screen.findByText("Recent Documents");
  expect(screen.getByRole("main")).toHaveFocus();
});

describe.each([
  {
    what: "document",
    named: "sample.pdf",
    path: "/documents/d1",
    button: "Delete",
    command: ["delete_document", { documentId: "d1" }],
    says: "This also deletes the app's own copy of the file, everything read from it, its reports, and every comparison with it. The file you uploaded stays where it is. This cannot be undone.",
  },
  {
    what: "template",
    named: "Old lease",
    path: "/templates",
    button: "Delete template Old lease",
    command: ["delete_template", { templateId: "t2" }],
    says: "The template and its contract text are deleted from this app. This cannot be undone.",
  },
])("Deleting a $what", ({ path, named, button, command, says }) => {
  const deletes = () =>
    invoke.mock.calls.filter(([name]) => String(name).startsWith("delete_"));

  async function ask() {
    show(path);
    const opener = await screen.findByRole("button", { name: button });
    fireEvent.click(opener);
    const question = await screen.findByRole("alertdialog", {
      name: `Delete “${named}”?`,
    });
    const answer = (name: string) =>
      within(question).getByRole("button", { name });
    return { opener, question, keep: answer("Keep"), yes: answer("Delete") };
  }

  it("asks first, says what goes with it, and a held Return is no answer", async () => {
    const { question, keep } = await ask();
    expect(question).toHaveAccessibleDescription(says);
    expect(keep).toHaveFocus();
    // False means that the press was stopped.
    expect(fireEvent.keyDown(keep, { key: "Enter", repeat: true })).toBe(false);
    expect(fireEvent.keyDown(keep, { key: "Enter" })).toBe(true);
    expect(deletes()).toEqual([]);
  });

  it.each<[string, (q: { question: HTMLElement; keep: HTMLElement }) => void]>([
    ["Keep", ({ keep }) => fireEvent.click(keep)],
    [
      "Escape",
      ({ question }) =>
        fireEvent(question, new Event("cancel", { cancelable: true })),
    ],
    ["a click outside", ({ question }) => fireEvent.click(question)],
  ])("%s keeps it and goes back to the button", async (_how, answer) => {
    const asked = await ask();
    answer(asked);
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(asked.opener).toHaveFocus();
    expect(deletes()).toEqual([]);
  });

  it("deletes after a move to Delete, and the keyboard goes on", async () => {
    const { keep, yes } = await ask();
    fireEvent.keyDown(keep, { key: "ArrowRight" });
    expect(yes).toHaveFocus();
    fireEvent.click(yes);
    await vi.waitFor(() => expect(screen.getByRole("main")).toHaveFocus());
    expect(deletes()).toEqual([command]);
  });
});

it("says that a stored copy stays when another document uses it", async () => {
  show("/documents/d1", {
    list_documents: [
      doc,
      { ...doc, id: "d2", stored_path: "/app/3f_Sample.pdf" },
    ],
  });
  await press("Delete");
  expect(await screen.findByRole("alertdialog")).toHaveAccessibleDescription(
    /^The app's own copy of the file stays, because another document here/,
  );
});

it("never lets a question about one document delete another", async () => {
  // An upload is running, an older document is open and its question is asked. Then the upload ends
  // and moves the page to the new document.
  const old = { ...doc, id: "old", filename: "old.pdf" };
  const fresh = { ...doc, id: "new", filename: "new.pdf" };
  let finish = (_: unknown) => {};
  let list = (_: unknown) => {};
  show("/upload", {
    list_documents: [old],
    upload_document: new Promise((done) => (finish = done)),
    get_document: ({ documentId }: { documentId: string }) =>
      documentId === "old" ? old : fresh,
  });
  const follow = async (name: string | RegExp) =>
    fireEvent.click(await screen.findByRole("link", { name }));
  await uploadFile();
  await follow("Dashboard");
  await follow(/old\.pdf/);
  await press("Delete");
  const question = await screen.findByRole("alertdialog");
  expect(question).toHaveAccessibleName("Delete “old.pdf”?");

  finish(fresh);
  await screen.findByRole("heading", { name: "new.pdf" });
  expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();

  // The same, with the answer that the question waits for coming late.
  await follow("Dashboard");
  await follow(/old\.pdf/);
  const button = await screen.findByRole("button", { name: "Delete" });
  const usualReply = invoke.getMockImplementation()!;
  invoke.mockImplementation((command: string, args: unknown) =>
    command === "list_documents"
      ? new Promise((done) => (list = done))
      : usualReply(command, args),
  );
  fireEvent.click(button);
  await follow("Settings");
  list([old]);
  await screen.findByLabelText("Ollama URL");
  expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  expect(invoke).not.toHaveBeenCalledWith("delete_document", expect.anything());
});

it("gives the keyboard back when a delete failed", async () => {
  show("/documents/d1", { delete_document: failed });
  await press("Delete");
  const question = await screen.findByRole("alertdialog");
  fireEvent.click(within(question).getByRole("button", { name: "Delete" }));
  await vi.waitFor(() => expect(toast.error).toHaveBeenCalled());
  expect(screen.getByRole("button", { name: "Delete" })).toHaveFocus();
});
