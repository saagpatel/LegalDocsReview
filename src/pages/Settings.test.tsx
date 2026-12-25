import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@/__mocks__/tauri";
import Settings from "./Settings";

vi.mock("react-hot-toast", () => ({
  default: { error: vi.fn(), success: vi.fn() },
}));

let stored: Record<string, string>;
beforeEach(() => {
  stored = {};
  invoke.mockImplementation(async (command: string, args) => {
    const { key, value } = args as { key: string; value: string };
    if (command === "set_setting") stored[key] = value;
    return stored[key] ?? null;
  });
});

const box = async () =>
  within(await screen.findByRole("region", { name: "What leaves this Mac" }));

it("starts with nothing leaving this Mac", async () => {
  render(<Settings />);
  expect((await box()).getByText("This Mac only")).toBeInTheDocument();
  expect((await box()).queryByText(/Not saved yet/)).not.toBeInTheDocument();
});

it("follows the choice and says what applies until it is saved", async () => {
  render(<Settings />);
  fireEvent.change(await screen.findByLabelText("AI Provider"), {
    target: { value: "claude" },
  });
  const now = await box();
  expect(now.getByText("Anthropic (api.anthropic.com)")).toBeInTheDocument();
  expect(now.getByText(/^Not saved yet.*: This Mac only$/)).toBeInTheDocument();
  expect(screen.getByLabelText("Claude API Key")).toHaveAccessibleDescription(
    "Stored on this Mac, not encrypted",
  );

  fireEvent.click(screen.getByRole("button", { name: "Save Settings" }));
  await vi.waitFor(() => expect(now.queryByText(/^Not saved/)).toBeNull());
  expect(stored.ai_provider).toBe("claude");
});

it("warns about a stored Ollama address on another machine", async () => {
  stored.ollama_url = "http://192.168.1.20:11434";
  render(<Settings />);
  expect(
    (await box()).getByText(
      /^Contracts are sent to this address: http:\/\/192/,
    ),
  ).toBeInTheDocument();
});
