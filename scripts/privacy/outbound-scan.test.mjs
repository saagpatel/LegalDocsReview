import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { describe, expect, it } from "vitest";
import { WAYS_OUT, findUndeclared } from "./outbound-scan.mjs";
import { packageNames, readShipped } from "./shipped.mjs";

const root = process.cwd();
const read = (path) => readFileSync(join(root, path), "utf8");
const CONFIG = "src-tauri/tauri.conf.json";
const HTTP = "src-tauri/src/ai/http.rs";
const CLAUDE = "src-tauri/src/ai/claude.rs";
const OLLAMA = "src-tauri/src/ai/ollama.rs";
const REVIEW = "src/pages/ReviewDetail.tsx";

const SHIPPED = readShipped(root);
const PACKAGES = packageNames(
  read("package.json"),
  read("src-tauri/Cargo.toml"),
  SHIPPED,
);

/** The app as it is. `change` may alter its files, its record or its packages. */
function problems(change = () => {}) {
  const app = {
    files: { ...SHIPPED },
    record: JSON.parse(read("scripts/privacy/record.json")),
    destinations: JSON.parse(read("src/lib/outbound.json")).destinations,
    packages: [...PACKAGES],
  };
  change(app);
  return findUndeclared(app).join("\n");
}
const adding = (file, text) =>
  problems(({ files }) => (files[file] = `${files[file] ?? ""}\n${text}`));
const replacing = (file, before, after) =>
  problems(({ files }) => {
    expect(files[file]).toContain(before);
    files[file] = files[file].replace(before, after);
  });

const WHAT_TO_DO =
  "If something new leaves the Mac, change src/lib/outbound.json first, the text people read. Then update scripts/privacy/record.json.";

it("the app does only what the record says", () => {
  expect(problems(), WHAT_TO_DO).toBe("");
});

// One row for each pattern in WAYS_OUT, in the same order.
const SAMPLES = {
  networkCalls: [
    ["use reqwest::Url;"],
    ["Client::new()", "ClientBuilder::new()"],
    ["request.send().await", "x\n  .send( )"],
    ["ureq::get(u)", "hyper::client()", "tokio_tungstenite::connect_async(u)"],
    [
      "TcpStream::connect(a)",
      "TcpSocket::new_v4()",
      "lookup_host(a).await",
      "UdpSocket::bind(a)",
    ],
    [
      'repo.find_remote("origin")',
      "FetchOptions::new()",
      "RemoteCallbacks::new()",
    ],
    [
      "Repository::clone(u, p)",
      'repo.remote("x", u)',
      "repo.find_submodule(n)",
      "repo.submodules()",
    ],
    [
      "await fetch(u)",
      "window.fetch(u)",
      "fetch?.(u)",
      "createClient({ fetch })",
    ],
    ["new WebSocket(u)", "navigator.sendBeacon(u)", "new EventSource(u)"],
    ["axios.post(u)"],
    ['from "@tauri-apps/plugin-http"'],
    [
      "builder.proxy(Proxy::all(u)?)",
      "builder.danger_accept_invalid_certs(true)",
      "builder.add_root_certificate(c)",
    ],
  ],
  programs: [
    ['std::process::Command::new("curl")'],
    ['sidecar("x")'],
    ['app.shell().command("git")', 'invoke("plugin:shell|open", { path })'],
  ],
  links: [
    ["window.open(u)"],
    ["location.assign(u)", "window.location.href = u", "window.location = u"],
    ["<a href={u}>", "<a href={`https:${u}`}>"],
    [
      "openUrl(u)",
      "app.opener().reveal(p)",
      'from "@tauri-apps/plugin-opener"',
    ],
    ['<meta http-equiv="refresh">', "<webview src=x>"],
    ["new WebviewWindow(u)", "WebviewUrl::External(u)", "window.navigate(u)"],
  ],
};

describe.each(Object.entries(SAMPLES))("a new way out in %s", (kind, rows) => {
  it("has a sample for each pattern", () => {
    expect(rows.length).toBe(WAYS_OUT[kind].length);
  });
  it.each(rows.flatMap((row, at) => row.map((sample) => [sample, at])))(
    "%s",
    (sample, at) => {
      expect([...sample.matchAll(WAYS_OUT[kind][at])].length).toBeGreaterThan(
        0,
      );
      expect(adding("src/x.ts", sample)).toMatch(`in "${kind}"`);
    },
  );
});

it.each([
  '"https://stats.example.com/v1"',
  '"//stats.example.com/x.js"',
  '"stats.example.com"',
  '"203.0.113.9:443"',
  'format!("https://{}", host)',
  '"https://api.anthropic.com@stats.example.com/"',
  '"http://" + host',
])("notices the new address %s", (address) => {
  expect(adding("src/App.tsx", address)).toMatch(/App\.tsx names /);
});

it("notices when a request goes elsewhere, or a client follows redirects", () => {
  expect(replacing(CLAUDE, ".post(API_URL)", ".post(url)")).toMatch(
    /post\(url\).*"requests"/,
  );
  expect(
    replacing(
      CLAUDE,
      "https://api.anthropic.com/v1/messages",
      "http://api.anthropic.com/",
    ),
  ).toMatch(/no longer has the limit/);
  expect(replacing(OLLAMA, "self.base_url))", "other))")).toMatch(
    /no longer has the limit/,
  );
  expect(replacing(HTTP, ".redirect(Policy::none())", "")).toMatch(
    /follows redirects/,
  );
  expect(adding(HTTP, "ClientBuilder::new().build()")).toMatch(
    /follows redirects/,
  );
});

it.each([
  [OLLAMA, "client_for(other)"],
  [
    "src-tauri/src/commands/document_commands.rs",
    "let p = create_provider(&db)?;",
  ],
  [
    "src-tauri/src/commands/document_commands.rs",
    "run_full_analysis(&db, p, &id).await",
  ],
  // Something new that is sent through a function that sends already.
  [
    CLAUDE,
    "async fn compare_history(&self, all: &str) { self.call_api(SYSTEM, all, 4096).await }",
  ],
  [
    "src-tauri/src/ai/openai.rs",
    "async fn compare_history(&self, all: &str) { self.call_api(SYSTEM, all, 4096, true).await }",
  ],
  [
    OLLAMA,
    "async fn compare_history(&self, all: &str) { self.generate_text(SYSTEM, all).await }",
  ],
  [OLLAMA, "self.generate_json(SYSTEM, all).await"],
  [OLLAMA, "self.ask_ollama(SYSTEM, all, false, 0.3, 2048).await"],
  [OLLAMA, "self.check_version().await"],
  [OLLAMA, "self.model_limit().await"],
  [
    "src-tauri/src/commands/template_commands.rs",
    "provider.text_budget_bytes(&kind).await",
  ],
  // More contracts than the one a person chose, through a function that takes a provider.
  [
    "src-tauri/src/commands/analysis_commands.rs",
    "for d in documents::list(&conn)? { run_extraction(&db, provider.clone(), &d.id).await?; }",
  ],
  [
    "src-tauri/src/commands/report_commands.rs",
    "for d in documents::list(&conn)? { compose_report(&db, provider.clone(), &d.id).await?; }",
  ],
  [
    "src-tauri/src/commands/template_commands.rs",
    "run_risk_assessment(&db, p, &id, &extraction).await",
  ],
  [
    "src-tauri/src/commands/template_commands.rs",
    "read_contract(&p, &pages, &kind, 12).await",
  ],
  [
    "src-tauri/src/commands/template_commands.rs",
    "run_extraction_with(&db, p, &id, 12).await",
  ],
  [
    "src/pages/Upload.tsx",
    'invoke("save_provider_choice", { choice: { provider: "openai" } })',
  ],
  // Another way to change who gets the contract, which would stop nothing.
  [
    "src-tauri/src/commands/template_commands.rs",
    "settings_commands::save_choice(&db, &new, &Choice::default())?;",
  ],
  [
    "src-tauri/src/commands/template_commands.rs",
    'settings::set(&conn, "ai_provider", "openai")?;',
  ],
  [
    "src-tauri/src/commands/template_commands.rs",
    'invoke("set_setting", { key: "claude_model", value: "x" })',
  ],
  ["src/pages/Upload.tsx", 'await setSetting("claude_model", "x");'],
  ["src/pages/Upload.tsx", "await analyzeDocument(doc.id);"],
  ["src/pages/Upload.tsx", 'invoke("analyze_document", { documentId })'],
  [REVIEW, "useEffect(() => { handleAnalyze(); }, []);"],
])("%s: notices a new place that leads to a request, %s", (file, text) => {
  expect(adding(file, text)).toMatch(`${file}: `);
});

it("notices when a limit of the app is loosened or laid over", () => {
  expect(replacing(CONFIG, "default-src 'self'", "default-src *")).toMatch(
    /no longer has the limit "csp"/,
  );
  expect(
    replacing("src-tauri/src/lib.rs", ".plugin(navigation::guard())", ""),
  ).toMatch(/no longer has the limit/);
  expect(replacing(HTTP, "builder = builder.no_proxy();", "")).toMatch(
    /no longer has the limit/,
  );
  expect(adding("src-tauri/tauri.macos.conf.json", "{}")).toMatch(
    /new config file/,
  );
});

it("notices what is gone, and a package nobody has sorted", () => {
  const gone = problems(({ files }) => delete files[CLAUDE]);
  expect(gone).toMatch(/people are told of api\.anthropic\.com/);
  expect(gone).toMatch(/claude\.rs: 0 in "networkCalls", the record says 2/);
  expect(problems(({ packages }) => packages.push("new-one"))).toMatch(
    /new-one is in neither/,
  );
  expect(problems(({ packages }) => packages.shift())).toMatch(/which is gone/);
});

it("notices a shipped file that loads a test file", () => {
  for (const load of [
    'import x from "./a.test";',
    'import "./lib/__mocks__/a";',
  ])
    expect(adding("src/App.tsx", load)).toMatch(/loads a test file/);
});

it("raises no alarm for ordinary code", () => {
  for (const code of [
    "<p>Generate reports, or generate one here</p>",
    "const location = useLocation(); query.refetch();",
    '"http://localhost:1420"; "http://www.w3.org/2000/svg"; "Could not fetch (offline)"',
    "<a href={`#${id}`}>",
  ])
    expect(adding("src/App.tsx", code)).toBe("");
});

describe("the source that ships", () => {
  const TESTS =
    "#[cfg(test)]\nmod tests {\n    fn a() {\n        x()\n    }\n}";
  function shipped(files) {
    const folder = mkdtempSync(join(tmpdir(), "outbound-"));
    try {
      for (const [name, text] of Object.entries({
        "src-tauri/a": "",
        ...files,
      })) {
        mkdirSync(dirname(join(folder, name)), { recursive: true });
        writeFileSync(join(folder, name), text);
      }
      return readShipped(folder);
    } finally {
      rmSync(folder, { recursive: true });
    }
  }

  it("is everything but tests", () => {
    const lib = `mod shared;\n#[cfg(test)]\nmod only;\n${TESTS}\nfn last() {}`;
    const files = shipped({
      "index.html": "a",
      "public/a.test.js": "ships",
      "public/b.htm": "ships",
      "src/a.scss": "ships",
      "src/a.ts": "// comments count: fetch(u)",
      "src/a.test.ts": "x",
      "src/__mocks__/a.ts": "x",
      "src/icon.png": "x",
      "src-tauri/tauri.linux.conf.json": "{}",
      "src-tauri/src/lib.rs": lib,
      "src-tauri/src/main.rs": "#[cfg(test)]\nmod shared;",
      "src-tauri/src/shared.rs": "ships",
      "src-tauri/src/only.rs": "x",
      "src-tauri/src/only/deep.rs": "x",
    });
    expect(Object.keys(files).sort()).toEqual([
      "index.html",
      "public/a.test.js",
      "public/b.htm",
      "src-tauri/src/lib.rs",
      "src-tauri/src/main.rs",
      "src-tauri/src/shared.rs",
      "src-tauri/tauri.linux.conf.json",
      "src/a.scss",
      "src/a.ts",
    ]);
    expect(files["src-tauri/src/lib.rs"]).not.toMatch(/x\(\)/);
    expect(files["src-tauri/src/lib.rs"]).toMatch(/fn last/);
  });

  it("stops at a file it cannot read", () => {
    expect(() => shipped({ "public/a.wasm": "x" })).toThrow(
      /a\.wasm.*cannot read/,
    );
    for (const unclear of [
      '#[path = "x.rs"]\nmod a;',
      'include!("x.rs");',
      `${TESTS} // tests\nfn hidden() {}\n${TESTS}`,
    ])
      expect(() => shipped({ "src-tauri/src/lib.rs": unclear })).toThrow(
        /not understood/,
      );
  });

  it("counts every package, declared or only imported", () => {
    const page =
      '{"dependencies":{"react":"19"},"optionalDependencies":{"b":"1"}}';
    const cargo =
      '[dependencies]\nserde = "1"\nd.version = "1"\n[dev-dependencies]\ntool = "1"';
    const script =
      'import {\n  a,\n} from "hidden/sub";\nimport "side";\nawait import("@hidden/two");\nimport b from "./own";\nimport c from "@/own";';
    expect(packageNames(page, cargo, { "src/x.ts": script })).toEqual([
      "react",
      "b",
      "hidden",
      "side",
      "@hidden/two",
      "serde",
      "d",
    ]);
    const harmless = "[features]\na = []\n[profile.release]\nlto = true";
    expect(packageNames("{}", `${harmless}\n[lints.rust]\nb = "deny"`)).toEqual(
      [],
    );
    for (const unclear of [
      '[dependencies]\nfine = { version = "1", package = "git2" }',
      '[dependencies.git2]\nversion = "1"',
      '[target."cfg(unix)".dependencies]\ncurl = "1"',
      'dependencies.a = "1"',
    ])
      expect(() => packageNames("{}", unclear)).toThrow(/not understood/);
    expect(() =>
      packageNames('{"dependencies":{"a":"npm:b@1"}}', ""),
    ).toThrow();
  });
});
