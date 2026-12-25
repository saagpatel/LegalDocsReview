import outbound from "./outbound.json";

export interface ProviderChoice {
  provider: string;
  ollamaUrl: string;
  ollamaModel: string;
}

export interface PrivacyLines {
  sends: string;
  to: string;
  leavesThisMac: boolean;
}

function hostOf(address: string): string | null {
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
  const { ollama, destinations } = outbound;
  const outside = destinations.find((d) => d.provider === choice.provider);
  if (outside) {
    const to = `${outside.name} (${outside.host})`;
    return { sends: outside.sends, to, leavesThisMac: true };
  }

  const host = hostOf(choice.ollamaUrl);
  if (!host) {
    const { sendsNothingYet: sends, toNowhere: to } = ollama;
    return { sends, to, leavesThisMac: false };
  }
  const to: string[] = [];
  if (!THIS_MAC.test(host)) {
    to.push(`${ollama.toAddress}: ${choice.ollamaUrl.trim()}`, ollama.proxy);
  }
  if (/cloud$/i.test(choice.ollamaModel.trim())) to.push(ollama.toCloud);
  if (to.length === 0) {
    const { sendsNothing: sends, toThisMac } = ollama;
    return { sends, to: toThisMac, leavesThisMac: false };
  }
  return { sends: ollama.sends, to: to.join("\n"), leavesThisMac: true };
}
