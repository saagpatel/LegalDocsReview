import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import EarlierReadingNote from "./EarlierReadingNote";
import { isFromEarlierReading } from "@/lib/coverage";

describe("EarlierReadingNote", () => {
  it("labels a risk result from another reading", () => {
    render(<EarlierReadingNote />);
    expect(screen.getByRole("note")).toHaveTextContent(
      "From an earlier reading",
    );
  });

  it("is needed only when the risk result belongs to another extraction", () => {
    expect(isFromEarlierReading("e2", "e1")).toBe(true);
    expect(isFromEarlierReading("e1", "e1")).toBe(false);
    expect(isFromEarlierReading(null, "e1")).toBe(false);
    expect(isFromEarlierReading("e1", undefined)).toBe(false);
  });
});
