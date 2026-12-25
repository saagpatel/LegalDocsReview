import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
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
  expect(box).toHaveTextContent(
    "Being saved. Before: this Mac only. From now on: this Mac only.",
  );
  expect(box).not.toHaveTextContent("In use now:");
});

it("says what is in use when nobody is saving", () => {
  render(<PrivacyBox choice={here} saved={here} />);
  expect(
    screen.getByRole("region", { name: "What leaves this Mac" }),
  ).toHaveTextContent("In use now: this Mac only.");
});
