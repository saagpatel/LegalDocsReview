import { fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { expect, it } from "vitest";
import { invoke } from "@/__mocks__/tauri";
import Dashboard from "./Dashboard";

/** A start page with so many contracts, the first of them baselines. */
async function open(count: number, baselines: number, raw_text = "text") {
  const documents = Array.from({ length: count }, (_, n) => ({
    id: `d${n}`,
    filename: `contract-${n}.pdf`,
    contract_type: "lease",
    processing_status: "extracted",
    raw_text,
    created_at: "2026-12-25 08:00:00",
    is_baseline: n < baselines,
  }));
  invoke.mockImplementation(async (command: string) =>
    command === "list_documents" ? documents : { total: count },
  );
  render(
    <MemoryRouter>
      <Dashboard />
    </MemoryRouter>,
  );
  await screen.findByText("Recent Documents");
}

it("lists five baselines first and all of them on request", async () => {
  await open(8, 7);
  const listed = () =>
    screen
      .getAllByRole("link", { name: /contract-/ })
      .map((link) => Number(/contract-(\d)/.exec(link.textContent)?.[1]));
  expect(listed()).toEqual([0, 1, 2, 3, 4, 7]);
  const button = screen.getByRole("button", { name: "Show all baselines (7)" });
  button.focus();
  fireEvent.click(button);
  expect(listed()).toEqual([0, 1, 2, 3, 4, 5, 6, 7]);
  expect(button).toHaveFocus();
  expect(button).toHaveAttribute("aria-expanded", "true");
  expect(button).toHaveTextContent("Show fewer");
});

it("says how to make a baseline while there is none", async () => {
  await open(1, 0);
  expect(screen.getByText(/choose “Use as baseline”/)).toBeInTheDocument();
  expect(screen.queryByText("Baselines")).not.toBeInTheDocument();
});

it("does not name a button that a contract without text does not have", async () => {
  await open(1, 0, "");
  expect(screen.queryByText(/Use as baseline/)).not.toBeInTheDocument();
});
