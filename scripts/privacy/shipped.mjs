// Reads the source that ends up in the app. Comments count like code, because telling them apart is
// where such a reader goes wrong. Only tests are left out, and only in the shape this repo writes them.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

const SHIPPED = [
  "index.html",
  "public",
  "src",
  "src-tauri/build.rs",
  "src-tauri/capabilities",
  "src-tauri/permissions",
  "src-tauri/src",
];
const TAURI_CONFIG = /^tauri.*\.(json5?|toml)$|^Info.*\.plist$/i;
const TEXT =
  /\.(rs|[cm]?[jt]sx?|json5?|html?|s?css|less|svg|plist|toml|txt|md)$/i;
const PICTURE = /\.(png|jpe?g|gif|webp|ico|icns|woff2?)$|\/\.DS_Store$/i;
const TEST_FILE =
  /^src\/(.*\.(test|spec|examples)\.\w+|(.*\/)?__mocks__\/.*|test-setup\.ts)$/;
const RUST_TESTS = /^#\[cfg\(test\)\]\nmod tests \{\n[\s\S]*?^\}$/gm;
const RUST_MODULE =
  /^([ \t]*#\[cfg\(test\)\]\n)?[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;/gm;

function walk(root, path) {
  const stat = statSync(join(root, path), { throwIfNoEntry: false });
  if (!stat?.isDirectory()) return stat ? [path] : [];
  const names = readdirSync(join(root, path));
  return names.flatMap((name) => walk(root, `${path}/${name}`));
}

/** The shipped source by path. It stops at a kind of file it does not know. */
export function readShipped(root) {
  const config = readdirSync(join(root, "src-tauri"))
    .filter((name) => TAURI_CONFIG.test(name))
    .map((name) => `src-tauri/${name}`);
  const files = {};
  const onlyTests = new Map();
  for (const path of [...SHIPPED, ...config].flatMap((p) => walk(root, p))) {
    if (TEST_FILE.test(path) || PICTURE.test(path)) continue;
    if (!TEXT.test(path))
      throw new Error(`${path}: this check cannot read this kind of file`);
    const text = readFileSync(join(root, path), "utf8");
    files[path] = text;
    if (!path.endsWith(".rs")) continue;
    if (/#\s*!?\s*\[[^\]]*\bpath\s*=/.test(text))
      throw new Error(`${path}: a module with its own path is not understood`);
    if (/\binclude!\s*\(/.test(text))
      throw new Error(`${path}: code taken in with include! is not understood`);
    files[path] = text.replace(RUST_TESTS, (tests) => {
      // An earlier end, such as "} // tests", would hide the code after it.
      if (/^\}[^\n]/m.test(tests))
        throw new Error(`${path}: the end of its tests is not understood`);
      return "";
    });
    const folder = path.replace(/(\/(lib|main|mod))?\.rs$/, "");
    for (const [, mark, name] of files[path].matchAll(RUST_MODULE)) {
      const module = `${folder}/${name}`;
      onlyTests.set(module, !!mark && (onlyTests.get(module) ?? true));
    }
  }
  for (const [module, isTest] of onlyTests) {
    for (const path of isTest ? Object.keys(files) : []) {
      if (path === `${module}.rs` || path.startsWith(`${module}/`))
        delete files[path];
    }
  }
  return files;
}

/** The direct packages that ship: declared ones, and any other a script imports. */
export function packageNames(packageJson, cargoToml, files = {}) {
  const { dependencies, optionalDependencies } = JSON.parse(packageJson);
  const declared = { ...dependencies, ...optionalDependencies };
  const names = new Set(Object.keys(declared));
  // What ships is another package than the name says.
  if (/"npm:/.test(JSON.stringify(declared)) || /\bpackage\s*=/.test(cargoToml))
    throw new Error("a package under a changed name is not understood");
  for (const [file, text] of Object.entries(files)) {
    if (!/\.[cm]?[jt]sx?$/.test(file)) continue;
    for (const [, name] of text.matchAll(
      /\b(?:from|import|require)\b[\s(]*["'`]([a-z][^"'`/\n]*|@[^"'`/\n]+\/[^"'`/\n]+)/gi,
    ))
      names.add(name);
  }
  let table = "";
  for (const line of cargoToml.split("\n")) {
    const heading = line.match(/^\s*\[+\s*([^\]]*?)\s*\]/)?.[1];
    table = heading ?? table;
    // Better to stop than to miss something.
    const known =
      /^((dev-|build-)?dependencies|package|lib|features|lints(\.\w+)?|profile\..+)$/.test(
        table,
      );
    if (line.trim() && !known)
      throw new Error(`Cargo.toml: this line is not understood: ${line}`);
    if (table !== "dependencies" || heading !== undefined) continue;
    const name = line.match(/^\s*"?([\w-]+)"?\s*[=.]/)?.[1];
    if (name) names.add(name);
  }
  return [...names];
}
