// Compares the shipped source with record.json and with src/lib/outbound.json, the text the app shows
// people. It fails when the source reaches somewhere, or asks for something to be sent, in a place the
// record does not list. What is sent and when is for a person to write, and for a person to read.
//
// It looks for the patterns it knows, in text. It does not look inside packages, and code written to
// fool it can fool it.
const TEXT_FOR_PEOPLE = "src/lib/outbound.json";
const LOADS_TEST =
  /\b(from|import|require)\b[\s(]*["'`][^"'`\n]*(\.(test|spec|examples)\b|__mocks__|test-setup)/;
const LOOPBACK = /^((ipc\.)?localhost|127(\.\d{1,3}){3}|0\.0\.0\.0|\[::1?\])$/i;
const NAMESPACE = /^https?:\/\/www\.w3\.org\/(1999|2000)\/[\w/]+$/;
const ADDRESSES = [
  // Before a space, as in "start with http:// and", it is a word in a sentence.
  /\b(?:https?|wss?|ftp):\/\/(?!\s)([^\s"'`<>\\)]*)/gi,
  /["'`]\/\/([\w-]+\.[^\s"'`<>\\)]*)/g,
  /["'`]((?:[a-z0-9-]+\.)+(?:com|net|org|io|dev|ai|app|co|cloud|xyz|me|us|uk|eu|de|fr|tech|site|online))(?=["'`/:])/gi,
  /["'`](\d{1,3}(?:\.\d{1,3}){3})(?=["'`/:])/g,
];

export const WAYS_OUT = {
  networkCalls: [
    /\breqwest\b/g,
    /\bClient(Builder)?::/g,
    /\.send\s*\(\s*\)/g,
    /\b(ureq|hyper|isahc|surf|tungstenite|tokio_tungstenite)::/g,
    /\b(Tcp(Stream|Listener|Socket)|UdpSocket|ToSocketAddrs|lookup_host)\b/g,
    /\b(RemoteCallbacks|(Fetch|Push)Options|RepoBuilder|find_remote|remote_anonymous)\b/g,
    /\bRepository::clone\w*|\b(find_)?submodules?\s*\(|\.clone_recurse\b|\.remote\s*\(/g,
    /(?<![\w.]|\bfn |\bfunction )(window\.|globalThis\.|self\.)?fetch(\(|\?\.)|\{\s*fetch\s*[,}]/g,
    /\b(XMLHttpRequest|WebSocket|EventSource|RTCPeerConnection|WebTransport|sendBeacon|importScripts)\b/g,
    /\baxios\b/g,
    /@tauri-apps\/plugin-(http|websocket|upload)\b/g,
    // Who else could read what is sent.
    /\.proxy\s*\(|\bdanger_accept_invalid_\w+|\badd_root_certificate\b/g,
  ],
  programs: [
    /\bCommand::new\b/g,
    /\bsidecar\b/g,
    /\b(ShellExt|tauri_plugin_shell)\b|\.shell\s*\(\s*\)|plugin:shell|@tauri-apps\/plugin-shell/g,
  ],
  links: [
    /\bwindow\s*\.\s*open\b/g,
    /\blocation\s*\.\s*(assign|replace|href)\b|\bwindow\.location\s*=(?!=)/g,
    /\bhref=\{(?!["`]#)/g,
    /\b(OpenerExt|open_url|open_path|openUrl|openPath)\b|\.opener\s*\(\s*\)|plugin:opener|@tauri-apps\/plugin-opener/g,
    /<webview\b|http-equiv/gi,
    /\bWebviewWindowBuilder\b|\bnew WebviewWindow\b|\bWebviewUrl::External\b|\.navigate\s*\(/g,
  ],
};

const count = (text, pattern) => [...text.matchAll(pattern)].length;

/** What the source has, in the shape of the record. Only files with something in them are listed. */
export function takeStock(files, senders) {
  const stock = { requests: {}, networkCalls: {}, programs: {}, links: {} };
  stock.senders = Object.fromEntries(senders.map((name) => [name, {}]));
  for (const [file, text] of Object.entries(files)) {
    if (file === TEXT_FOR_PEOPLE) continue;
    for (const [kind, patterns] of Object.entries(WAYS_OUT)) {
      const found = patterns.reduce((n, p) => n + count(text, p), 0);
      if (found) stock[kind][file] = found;
    }
    for (const name of senders) {
      const uses = count(text, new RegExp(`\\b${name}\\b`, "g"));
      if (uses) stock.senders[name][file] = uses;
    }
    // What each request of a client goes to, word for word.
    const requests = [
      ...text.matchAll(/\bclient\s*\.\s*(\w+\s*\((?:[^()]|\([^()]*\))*\))/g),
    ].map(([, call]) => call.replace(/\s+/g, ""));
    if (requests.length) stock.requests[file] = requests;
  }
  return stock;
}

/** One plain sentence for each place that does not match the record. */
export function findUndeclared({ destinations, record, files, packages }) {
  const problems = [];
  const compare = (what, found, listed) => {
    for (const file of Object.keys({ ...found, ...listed })) {
      const [now, before] = [found, listed].map((l) => String(l[file] ?? 0));
      if (now !== before)
        problems.push(
          `${file}: ${now} in "${what}", the record says ${before}`,
        );
    }
  };
  const { senders, ...kinds } = takeStock(files, Object.keys(record.senders));
  for (const [kind, found] of Object.entries(kinds))
    compare(kind, found, record[kind]);
  for (const [name, found] of Object.entries(senders))
    compare(name, found, record.senders[name]);

  const hosts = new Set(destinations.map(({ host }) => host));
  const seen = new Set();
  for (const [file, text] of Object.entries(files)) {
    if (file === TEXT_FOR_PEOPLE) continue;
    if (LOADS_TEST.test(text))
      problems.push(
        `${file} loads a test file, which this check does not read`,
      );
    const clients = /\bClient(Builder)?::(new|builder|default)\b/g;
    const staying =
      /\.redirect\s*\(\s*((reqwest::)?redirect::)?Policy::none\(\)\s*,?\s*\)/g;
    if (count(text, clients) !== count(text, staying))
      problems.push(`${file} has a client that follows redirects`);

    const found = ADDRESSES.flatMap((pattern) => [...text.matchAll(pattern)]);
    for (const [shown, rest] of found) {
      const plain = shown.replace(/^["'`]/, "");
      if (record.notContacted.includes(plain) || NAMESPACE.test(plain))
        continue;
      const host = rest
        .replace(/^[^/@]*@/, "")
        .match(/^(\[[^\]]*\]|[^/:?#;]*)/)[0]
        .toLowerCase();
      if (hosts.has(host)) seen.add(host);
      else if (!LOOPBACK.test(host))
        problems.push(
          `${file} names ${plain}. If the app contacts it, say so to people; if not, add it to notContacted`,
        );
    }
  }
  for (const host of hosts) {
    if (!seen.has(host))
      problems.push(
        `people are told of ${host}, but the source has no such address`,
      );
  }

  for (const [file, lines] of Object.entries(record.limits)) {
    const text = files[file]?.replace(/\s+/g, "") ?? "";
    for (const line of lines) {
      if (!text.includes(line.replace(/\s+/g, "")))
        problems.push(`${file} no longer has the limit ${line}`);
    }
  }
  // Tauri lays other config files over the main one, and they can replace the policy.
  for (const file of Object.keys(files)) {
    if (/^src-tauri\/[^/]+$/.test(file) && !record.configFiles.includes(file))
      problems.push(`${file} is a new config file. Read it, then list it`);
  }

  const sorted = [...record.networkPackages, ...record.offlinePackages];
  for (const name of packages.filter((p) => !sorted.includes(p)))
    problems.push(`package ${name} is in neither list of packages`);
  for (const name of sorted.filter((p) => !packages.includes(p)))
    problems.push(`the record lists package ${name}, which is gone`);
  return problems;
}
