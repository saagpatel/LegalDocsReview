import { fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { expect, it } from "vitest";
import { invoke } from "@/__mocks__/tauri";
import Dashboard from "./Dashboard";

/** A start page with so many contracts, the first of them baselines. */
async function open(count: number, baselines: number) {
  const documents = Array.from({ length: count }, (_, n) => ({
    id: `d${n}`,
    filename: `contract-${n}.pdf`,
    contract_type: "lease",
    processing_status: "extracted",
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
  expect(screen.getAllByRole("link", { name: /contract-/ })).toHaveLength(6);
  expect(screen.getByText("contract-7.pdf")).toBeInTheDocument();
  const button = screen.getByRole("button", { name: "Show all (7)" });
  button.focus();
  fireEvent.click(button);
  expect(screen.getAllByRole("link", { name: /contract-/ })).toHaveLength(8);
  expect(button).toHaveFocus();
  expect(button).toHaveAttribute("aria-expanded", "true");
  expect(button).toHaveTextContent("Show fewer");
});

it("says how to make a baseline while there is none", async () => {
  await open(1, 0);
  expect(screen.getByText(/choose “Use as baseline”/)).toBeInTheDocument();
  expect(screen.queryByText("Baselines")).not.toBeInTheDocument();
});
