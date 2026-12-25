import { describe, expect, it } from "vitest";
import { describePrivacy } from "./privacy";
import examples from "./this-mac.examples.json";

const ollama = (ollamaUrl: string, ollamaModel = "llama3") =>
  describePrivacy({ provider: "ollama", ollamaUrl, ollamaModel });

describe("describePrivacy", () => {
  it.each([...examples.thisMac, " http://LOCALHOST:11434/ "])(
    "keeps %s on this Mac",
    (url) => {
      expect(ollama(url).to).toMatch(/^This Mac only, unless/);
      expect(ollama(url).toShort).toBe("this Mac only");
      expect(ollama(url).leavesThisMac).toBe(false);
    },
  );

  it.each(examples.elsewhere)("never calls %j this Mac", (url) => {
    const lines = ollama(url);
    if (/^https?:\/\/\w|^https?:\/\/\[/.test(url)) {
      expect(lines.to).toContain(`Contracts are sent to this address: ${url}`);
      expect(lines.leavesThisMac).toBe(true);
    } else {
      expect(lines.sends).toMatch(/refuses to send/);
      expect(lines.to).toMatch(/^No full address yet/);
    }
  });

  it.each([
    "kimi-k2.5:cloud",
    "gpt-oss:120b-cloud",
    "gemma4:Cloud ",
    "gpt-oss:cloud@sha256:12ab",
  ])("says that %s goes on to Ollama's servers", (model) => {
    const here = ollama("http://localhost:11434", model);
    expect(here.leavesThisMac).toBe(true);
    expect(here.to).toMatch(/^For a model .* on to its own servers/);
    const there = ollama("http://192.168.1.20:11434", model);
    expect(there.to).toContain("sent to this address");
    expect(there.to).toContain("its own servers");
  });

  it("does not mistake a model that only mentions clouds", () => {
    const lines = ollama("http://localhost:11434", "cloudy:7b");
    expect(lines.leavesThisMac).toBe(false);
  });

  it("says whether the text is encrypted on the way", () => {
    expect(ollama("http://192.168.1.20:11434").to).toContain("unencrypted");
    expect(ollama("https://ollama.example.com").to).not.toContain(
      "unencrypted",
    );
  });

  it.each([
    ["claude", "Anthropic (api.anthropic.com)"],
    ["openai", "OpenAI (api.openai.com)"],
  ])("names who gets the contract for %s", (provider, to) => {
    const lines = describePrivacy({ provider, ollamaUrl: "", ollamaModel: "" });
    expect(lines.to.startsWith(to)).toBe(true);
    expect(lines.leavesThisMac).toBe(true);
    expect(lines.sends).toMatch(/contract's text.*API key/);
  });
});
