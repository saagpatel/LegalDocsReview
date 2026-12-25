import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@/__mocks__/tauri";
import Settings from "./Settings";

const toast = vi.hoisted(() => ({ error: vi.fn(), success: vi.fn() }));
vi.mock("react-hot-toast", () => ({ default: toast }));

let stored: Record<string, string>;
let broken: string[];
beforeEach(() => {
  stored = {};
  broken = [];
  toast.error.mockClear();
  invoke.mockImplementation(async (command: string, args) => {
    const { key, value } = args as { key: string; value: string };
    if (broken.includes(`${command} ${key}`)) throw new Error("It broke");
    if (command === "set_setting") stored[key] = value;
    return stored[key] ?? null;
  });
});

const box = () => screen.findByRole("region", { name: "What leaves this Mac" });
const change = async (label: string, value: string) =>
  fireEvent.change(await screen.findByLabelText(label), { target: { value } });
const save = () =>
  fireEvent.click(screen.getByRole("button", { name: "Save Settings" }));

/** What is spoken follows a second after what is seen. */
const spoken = (status: HTMLElement, sentence: string) =>
  vi.waitFor(() => expect(status).toHaveTextContent(sentence), 3000);

it("starts with nothing leaving this Mac", async () => {
  render(<Settings />);
  expect(await box()).toHaveTextContent("In use now: this Mac only.");
  expect(await box()).not.toHaveClass("bg-amber-50");
});

it("puts what applies now first until the choice is saved", async () => {
  stored.ai_provider = "claude";
  render(<Settings />);
  const status = within(await box()).getByRole("status");
  await change("AI Provider", "ollama");

  const sentence =
    "Not saved. After saving: this Mac only. Until then: Anthropic.";
  expect(await box()).toHaveTextContent(sentence);
  await spoken(status, sentence);
  expect(await box()).toHaveTextContent(
    /Until you save.*api\.anthropic\.com.*After saving.*This Mac only/,
  );
  // Contracts still go out, so the warning color stays.
  expect(await box()).toHaveClass("bg-amber-50");

  save();
  await spoken(status, "In use now: this Mac only.");
  expect(within(await box()).getByRole("status")).toBe(status);
  expect(await box()).not.toHaveClass("bg-amber-50");
  expect(await box()).toHaveTextContent(
    /while that runs, the app stops at once.*already sent or is on its way cannot be taken back/,
  );
  expect(stored.ai_provider).toBe("ollama");
});

it("speaks once the typing stops, not after every letter", async () => {
  render(<Settings />);
  const status = within(await box()).getByRole("status");
  const heard: (string | null)[] = [];
  const listen = () => heard.push(status.textContent);
  new MutationObserver(listen).observe(status, {
    characterData: true,
    childList: true,
    subtree: true,
  });
  for (const address of ["http://a", "http://ab", "http://abc"]) {
    await change("Ollama URL", address);
    expect(await box()).toHaveTextContent(`After saving: ${address}.`);
  }
  await spoken(status, "After saving: http://abc.");
  expect(heard).toEqual([
    "Not saved. After saving: http://abc. Until then: this Mac only.",
  ]);
});

it("says how the keys are stored", async () => {
  render(<Settings />);
  for (const [provider, label] of [
    ["claude", "Claude API Key"],
    ["openai", "OpenAI API Key"],
  ] as const) {
    await change("AI Provider", provider);
    expect(screen.getByLabelText(label)).toHaveAccessibleDescription(
      "Stored on this Mac, not encrypted",
    );
  }
});

it("does not save an Ollama address without a computer in it", async () => {
  render(<Settings />);
  await change("Ollama URL", "http://");
  save();
  expect(toast.error).toHaveBeenCalledWith(
    expect.stringMatching(/^Not saved\. The Ollama URL must start with/),
  );
  expect(stored).toEqual({});
});

it("shows what is stored after a save that failed halfway", async () => {
  render(<Settings />);
  await change("AI Provider", "claude");
  broken = ["set_setting ollama_model"];
  save();
  await vi.waitFor(() => expect(toast.error).toHaveBeenCalled());
  await vi.waitFor(async () =>
    expect(await box()).toHaveTextContent("In use now: Anthropic."),
  );
});

it("shows no box when the settings cannot be read", async () => {
  broken = ["get_setting ollama_url"];
  render(<Settings />);
  await screen.findByLabelText("AI Provider");
  expect(toast.error).toHaveBeenCalledWith("Failed to load settings: It broke");
  expect(screen.queryByText("What leaves this Mac")).not.toBeInTheDocument();
});
