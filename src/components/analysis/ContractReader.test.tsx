import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import ContractReader from "./ContractReader";
import type { PageRow } from "@/types";

const enc = new TextEncoder();

const pages: PageRow[] = [
  { page_number: 1, text: "Page one text about rent." },
  {
    page_number: 2,
    text: "Café rules. The Tenant shall not keep animals. More text.",
  },
  { page_number: 3, text: "Last page." },
];

function span(page: number, before: string, quote: string) {
  const start = enc.encode(before).length;
  return { page, start, end: start + enc.encode(quote).length };
}

describe("ContractReader", () => {
  it("shows every page and highlights the quoted passage, counting bytes", () => {
    const quote = "The Tenant shall not keep animals.";
    render(
      <ContractReader
        pages={pages}
        spans={[span(2, "Café rules. ", quote)]}
        title="Use restrictions"
        onClose={() => {}}
      />,
    );
    expect(screen.getByLabelText("Page 1")).toBeInTheDocument();
    expect(screen.getByLabelText("Page 3")).toBeInTheDocument();
    const mark = document.querySelector("mark")!;
    expect(mark.textContent).toBe(quote);
    expect(mark).toHaveAttribute(
      "aria-label",
      `Quoted passage on page 2: ${quote}`,
    );
    expect(document.querySelectorAll("mark")).toHaveLength(1);
  });

  it("moves keyboard focus to the highlight and scrolls it into view", () => {
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    render(
      <ContractReader
        pages={pages}
        spans={[span(1, "Page one text about ", "rent")]}
        title="Rent"
        onClose={() => {}}
      />,
    );
    expect(document.querySelector("mark")).toHaveFocus();
    expect(scroll).toHaveBeenCalled();
  });

  it("highlights a quote that runs across two pages", () => {
    render(
      <ContractReader
        pages={pages}
        spans={[
          span(1, "Page one text about ", "rent."),
          span(2, "", "Café rules."),
        ]}
        title="Across pages"
        onClose={() => {}}
      />,
    );
    expect(document.querySelectorAll("mark")).toHaveLength(2);
  });

  it("closes with Escape and with the close button", () => {
    const onClose = vi.fn();
    render(
      <ContractReader
        pages={pages}
        spans={[span(1, "", "Page one")]}
        title="T"
        onClose={onClose}
      />,
    );
    fireEvent.keyDown(document.querySelector("mark")!, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(
      screen.getByRole("button", { name: "Close contract text" }),
    );
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("says so when no page text is stored", () => {
    render(
      <ContractReader pages={[]} spans={[]} title="T" onClose={() => {}} />,
    );
    expect(
      screen.getByText(/page text for this document is not stored/),
    ).toBeInTheDocument();
  });
});
