import { fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@/__mocks__/tauri";
import type { ProviderChoice } from "@/lib/privacy";
import Settings from "./Settings";

const toast = vi.hoisted(() => ({ error: vi.fn(), success: vi.fn() }));
vi.mock("react-hot-toast", () => ({ default: toast }));

let stored: Partial<ProviderChoice>;
/** What a save waits for. */
let onItsWay: Promise<void>;
let broken: string[];
beforeEach(() => {
  stored = {};
  broken = [];
  toast.error.mockClear();
  onItsWay = Promise.resolve();
  invoke.mockImplementation(async (command: string, args) => {
    if (broken.includes(command)) throw new Error("It broke");
    if (command === "save_provider_choice") {
      const { choice } = args as { choice: ProviderChoice };
      await onItsWay;
      stored = { ...choice };
    }
    if (command === "get_provider_choice")
      return {
        provider: "ollama",
        ollamaUrl: "http://localhost:11434",
        ollamaModel: "llama3",
        ...stored,
      };
    return null;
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
  stored.provider = "claude";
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
    /If you save another provider, address or model while that runs, the app stops at once.*Until the change is saved, it can go on sending there.*already sent or is on its way cannot be taken back/,
  );
  expect(stored.provider).toBe("ollama");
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

it("says that a save failed and goes on showing what is stored", async () => {
  render(<Settings />);
  await change("AI Provider", "claude");
  broken = ["save_provider_choice"];
  save();
  await vi.waitFor(() =>
    expect(toast.error).toHaveBeenCalledWith("Not saved: It broke"),
  );
  await vi.waitFor(async () =>
    expect(await box()).toHaveTextContent(
      "Not saved. After saving: Anthropic. Until then: this Mac only.",
    ),
  );
  expect(stored).toEqual({});
});

const saves = () =>
  invoke.mock.calls.filter(([command]) => command === "save_provider_choice");

it("says that both may apply while a save runs, and starts no second one", async () => {
  let finish = () => {};
  onItsWay = new Promise((resolve) => (finish = resolve));
  invoke.mockClear();
  const { unmount } = render(<Settings />);
  await change("AI Provider", "claude");
  save();
  const during =
    "Being saved. Until that is done, it can be either: this Mac only, or Anthropic. After that: Anthropic.";
  await vi.waitFor(async () => expect(await box()).toHaveTextContent(during));
  // The box stays with what is being saved, also when something else is chosen meanwhile.
  await change("AI Provider", "openai");
  expect(await box()).toHaveTextContent(during);
  const waiting = screen.getByRole("button", { name: "Saving..." });
  expect(waiting).toBeDisabled();
  fireEvent.click(waiting);
  expect(saves()).toHaveLength(1);

  // A page that is left and opened again waits, or it would show the choice from before.
  unmount();
  render(<Settings />);
  expect(screen.queryByText("What leaves this Mac")).not.toBeInTheDocument();
  finish();
  expect(await box()).toHaveTextContent("In use now: Anthropic.");
  expect(saves()).toHaveLength(1);
});

it("saves what was changed during a save once the button is free again", async () => {
  let finish = () => {};
  onItsWay = new Promise((resolve) => (finish = resolve));
  render(<Settings />);
  await change("AI Provider", "claude");
  save();
  await screen.findByRole("button", { name: "Saving..." });
  await change("AI Provider", "ollama");
  finish();
  await screen.findByRole("button", { name: "Save Settings" });
  expect(await box()).toHaveTextContent(
    "Not saved. After saving: this Mac only. Until then: Anthropic.",
  );
  save();
  await vi.waitFor(async () =>
    expect(await box()).toHaveTextContent("In use now: this Mac only."),
  );
  expect(stored.provider).toBe("ollama");
});

it("promises nothing about this Mac until the switch back to it is saved", async () => {
  stored = { provider: "claude" };
  let fail = () => {};
  onItsWay = new Promise((_, reject) => (fail = () => reject("It broke")));
  render(<Settings />);
  await screen.findByText("In use now: Anthropic.", {
    selector: "[aria-hidden]",
  });
  await change("AI Provider", "ollama");
  save();
  await vi.waitFor(async () =>
    expect(await box()).toHaveTextContent(
      "Being saved. Until that is done, it can be either: Anthropic, or this Mac only. After that: this Mac only.",
    ),
  );
  fail();
  await vi.waitFor(async () =>
    expect(await box()).toHaveTextContent(
      "Not saved. After saving: this Mac only. Until then: Anthropic.",
    ),
  );
});

it("shows no box when the settings cannot be read", async () => {
  broken = ["get_provider_choice"];
  render(<Settings />);
  await screen.findByLabelText("AI Provider");
  expect(toast.error).toHaveBeenCalledWith("Failed to load settings: It broke");
  expect(screen.queryByText("What leaves this Mac")).not.toBeInTheDocument();
});
