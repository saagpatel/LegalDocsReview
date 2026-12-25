import { act, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { ProviderChoice } from "@/lib/privacy";
import PrivacyBox from "./PrivacyBox";

const here: ProviderChoice = {
  provider: "ollama",
  ollamaUrl: "http://localhost:11434",
  ollamaModel: "llama3",
};

it("says a save is running even when only the Ollama model on this Mac changes", () => {
  render(
    <PrivacyBox
      choice={{ ...here, ollamaModel: "mistral" }}
      saved={here}
      saving
    />,
  );
  const box = screen.getByRole("region", { name: "What leaves this Mac" });
  expect(box).toHaveTextContent("Being saved: this Mac only.");
  expect(box).not.toHaveTextContent("In use now:");
});

it("says what is in use when nobody is saving", () => {
  render(<PrivacyBox choice={here} saved={here} />);
  expect(
    screen.getByRole("region", { name: "What leaves this Mac" }),
  ).toHaveTextContent("In use now: this Mac only.");
});

it("speaks at once when a save starts and ends, and only later while somebody types", () => {
  vi.useFakeTimers();
  try {
    const away: ProviderChoice = { ...here, provider: "claude" };
    const pass = (ms: number) => act(() => vi.advanceTimersByTime(ms));
    const { rerender } = render(<PrivacyBox choice={here} saved={here} />);
    const spoken = () => screen.getByRole("status").textContent;
    rerender(<PrivacyBox choice={away} saved={here} />);
    pass(900);
    expect(spoken()).toBe("In use now: this Mac only.");
    rerender(<PrivacyBox choice={away} saved={here} saving />);
    pass(0);
    expect(spoken()).toMatch(/^Being saved\. Until that is done/);
    rerender(<PrivacyBox choice={away} saved={away} />);
    pass(0);
    expect(spoken()).toBe("In use now: Anthropic.");
  } finally {
    vi.useRealTimers();
  }
});
