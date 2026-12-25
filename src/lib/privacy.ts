import outbound from "./outbound.json";

export interface ProviderChoice {
  provider: string;
  ollamaUrl: string;
  ollamaModel: string;
}

export interface PrivacyLines {
  sends: string;
  to: string;
  /** `to` in a few words, for a sentence. */
  toShort: string;
  leavesThisMac: boolean;
}

/** Null for an address without a computer in it, which the app refuses to use. */
export function hostOf(address: string): string | null {
  try {
    const { protocol, hostname } = new URL(address);
    return /^https?:$/.test(protocol) ? hostname : null;
  } catch {
    return null;
  }
}

// The same rule as is_this_mac in src-tauri/src/ai/http.rs. Both are tested with
// this-mac.examples.json. [::ffff:7f00:1] is how a URL writes 127.0.0.1 in IPv6.
const THIS_MAC =
  /^((.+\.)?localhost\.?|127(\.\d+){3}|0\.0\.0\.0|\[::1?\]|\[::ffff:(7f[\da-f]{2}:[\da-f]+|0:0)\])$/;

/** What is sent and to whom, for one choice of AI provider. */
export function describePrivacy(choice: ProviderChoice): PrivacyLines {
  const { ollama, destinations, proxy } = outbound;
  const outside = destinations.find((d) => d.provider === choice.provider);
  if (outside) {
    return {
      sends: outside.sends,
      to: `${outside.name} (${outside.host})\n${proxy}`,
      toShort: outside.name,
      leavesThisMac: true,
    };
  }

  const address = choice.ollamaUrl.trim();
  const host = hostOf(address);
  if (!host) {
    return {
      sends: ollama.sendsNothingYet,
      to: ollama.toNowhere,
      toShort: "nobody, because the address is not complete",
      leavesThisMac: false,
    };
  }
  const to: string[] = [];
  const toShort: string[] = [];
  if (!THIS_MAC.test(host)) {
    const encrypted = new URL(address).protocol === "https:";
    to.push(
      `${ollama.toAddress}: ${address}`,
      encrypted ? proxy : ollama.notEncrypted,
    );
    toShort.push(address);
  }
  // A name can end in the exact version of a model, as in "x:cloud@sha256:12ab".
  if (/cloud(@.*)?$/i.test(choice.ollamaModel.trim())) {
    to.push(ollama.toCloud);
    toShort.push("Ollama's own servers");
  }
  const leavesThisMac = to.length > 0;
  return {
    sends: leavesThisMac ? ollama.sends : ollama.sendsNothing,
    to: to.join("\n") || ollama.toThisMac,
    toShort: toShort.join(" and ") || "this Mac only",
    leavesThisMac,
  };
}
