#!/usr/bin/env node
/**
 * Pre-commit check for the public repository: finds what must not be committed or pushed.
 *
 *   node tools/check-public.mjs                 check this repository (the folder above tools/)
 *   node tools/check-public.mjs --root <dir>    check another git working tree
 *   node tools/check-public.mjs --name <acct>   also look for this account name (repeatable)
 *   node tools/check-public.mjs --self-test     run the script's own tests in a temporary git repo
 *
 * Findings (exit 1, one "file:line: [rule] reason" each; "0 findings" and exit 0 when clean):
 *   cargo-path-dep      Cargo.toml (workspace and every crate): `path =` in a dependency table
 *   cargo-patch         Cargo.toml or .cargo/config(.toml): a [patch.*] or [replace] table
 *   cargo-config-paths  .cargo/config(.toml): `paths = [...]` overrides
 *   lock-path-source    Cargo.lock: a package without `source` that is not a package of this repo
 *   lock-local-source   Cargo.lock: a source on the local disk (git+file:, path+, registry/sparse+file:)
 *   private-repo        any tracked text file: a `<name>-private` repository name or address
 *   user-path           any tracked text file: a local home folder with an account name in it,
 *                       Windows `X:\Users\<name>` (also `\\` and `/` separators, also without the drive),
 *                       macOS `/Users/<name>`, Linux `/home/<name>`
 *   appdata-path        any tracked text file: `<name>\AppData\Local|Roaming|LocalLow`, a fragment of a
 *                       Windows profile path that starts at the account name
 *   account-name        any tracked text file: a known account name next to a path separator. Known
 *                       names: --name, CHECK_PUBLIC_NAMES (comma or space separated) and the account
 *                       running this script (USERNAME, USER, home folder name). Names shorter than 3
 *                       characters and "root" are skipped.
 * Placeholders are not findings: a name that starts with < { [ ( $ % ~ * or is a generic word such as
 * "name" or "user" (`C:\Users\<name>`, `/home/$USER`, `%USERPROFILE%\AppData`). Web addresses
 * (http, https, ssh, git) are not paths. A line that contains "check-public: allow" is skipped.
 *
 * Warnings (printed, exit code unchanged): files that are neither tracked nor ignored, so a later
 * `git add .` would publish them unchecked.
 *
 * The file list comes from git (`git ls-files`), so the result is the same on Windows and Linux.
 * Only the account running the script adds to the known account names; pass --name to check for the
 * other PC's account as well. Binary files (a NUL byte in the first 8000 bytes) are skipped.
 * Needs only Node and git (no npm packages).
 */
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, lstatSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const DEFAULT_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const ALLOW_MARK = "check-public: allow";

/** Characters that end a name in a path. */
const NAME_CHARS = "[^\\\\/\\s\"'`()\\[\\]<>|,;]*";
/** Home folder patterns; group 1 is the account name. */
const HOME_RULES = [
  // X:\Users\name, X:\\Users\\name, X:/Users/name (Windows file systems ignore case)
  new RegExp(`\\b[A-Za-z]:(?:\\\\{1,2}|/)users(?:\\\\{1,2}|/)(${NAME_CHARS})`, "gi"),
  // \Users\name without a drive
  new RegExp(`(?<![\\w:\\\\])\\\\{1,2}users\\\\{1,2}(${NAME_CHARS})`, "gi"),
  // /Users/name (macOS)
  new RegExp(`(?<![\\w:.])/Users/(${NAME_CHARS})`, "g"),
  // /home/name (Linux)
  new RegExp(`(?<![\\w.$~-])/home/(${NAME_CHARS})`, "g"),
];
/** `<seg>\AppData\Local`: group 1 is the folder before AppData. */
const APPDATA_RULE = /([^\\/\s"'`()[\]<>|,;]+)(?:\\{1,2}|\/)AppData(?:\\{1,2}|\/)(?:Local|Roaming|LocalLow)\b/gi;
/** `<name>-private` as a word: a repository name or the end of its address. */
const PRIVATE_RULE = /[A-Za-z0-9][\w.]*-private(?![\w-])/gi;
/** Web addresses are not local paths. */
const URL_SCHEME = /\b(?:https?|ssh|git):\/\//i;

const GENERIC_NAMES = new Set([
  "name", "user", "username", "user_name", "user-name", "yourname", "your_name", "you", "me",
  "someone", "example", "public", "default", "account", "이름", "사용자",
]);

const isPlaceholder = (name) => /^[<{[($%~*]/.test(name) || name.startsWith("...") || name.startsWith("…") || GENERIC_NAMES.has(name.toLowerCase());
const trimName = (name) => name.replace(/[.:]+$/, "");
const escapeRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** True when the match at `index` sits inside a web address (the token before it has a scheme). */
function inUrl(line, index) {
  let start = index;
  while (start > 0 && !/[\s"'`(<[]/.test(line[start - 1])) start--;
  return URL_SCHEME.test(line.slice(start, index + 1));
}

function excerpt(line) {
  const t = line.trim();
  return t.length > 160 ? `${t.slice(0, 157)}...` : t;
}

/**
 * Account names to look for: explicit ones, then (when `fromEnv`) CHECK_PUBLIC_NAMES and the account
 * running this script.
 */
export function knownNames(explicit = [], fromEnv = true) {
  const names = [...explicit];
  if (fromEnv) {
    const env = process.env.CHECK_PUBLIC_NAMES;
    if (env) names.push(...env.split(/[\s,]+/));
    try { names.push(os.userInfo().username); } catch { /* no passwd entry */ }
    names.push(process.env.USERNAME ?? "", process.env.USER ?? "", path.basename(os.homedir()));
  }
  const out = new Set();
  for (const n of names) {
    const t = n.trim();
    if (t.length >= 3 && t.toLowerCase() !== "root" && !isPlaceholder(t)) out.add(t);
  }
  return [...out];
}

function git(root, args) {
  return execFileSync("git", ["-C", root, ...args], { encoding: "utf8", maxBuffer: 64 << 20 });
}
const zsplit = (s) => s.split("\0").filter(Boolean);

/** Strips a TOML comment (a # outside a string). */
function stripTomlComment(line) {
  let quote = null;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (quote) {
      if (c === "\\" && quote === '"') i++;
      else if (c === quote) quote = null;
    } else if (c === '"' || c === "'") quote = c;
    else if (c === "#") return line.slice(0, i);
  }
  return line;
}

const TOML_HEADER = /^\s*\[\[?\s*([^\]]+?)\s*\]\]?\s*$/;
const isDepTable = (t) => /(^|\.)(dev-|build-)?dependencies(\.|$)/.test(t);
const isPatchTable = (t) => /^patch(\.|$)/.test(t) || t === "replace";

function checkCargoToml(lines, add) {
  let table = "";
  lines.forEach((raw, i) => {
    const line = stripTomlComment(raw);
    const h = line.match(TOML_HEADER);
    if (h) {
      table = h[1].replace(/\s+/g, "");
      if (isPatchTable(table)) add(i, "cargo-patch", `[${table}] table: dependencies replaced by another source`);
      return;
    }
    if ((isDepTable(table) || isPatchTable(table)) && /\bpath\s*=/.test(line)) {
      // SockWorker is a workspace: a relative path that stays below the manifest's folder (no
      // "..", not absolute) names a crate of this tree, which is published with it.
      const m = line.match(/\bpath\s*=\s*["']([^"']*)["']/);
      const p = m ? m[1].replace(/\\/g, "/") : null;
      const inTree = p !== null && p !== "" && !p.startsWith("/") && !/^[A-Za-z]:/.test(p) &&
        !p.split("/").includes("..");
      if (!inTree || isPatchTable(table)) {
        add(i, "cargo-path-dep", `path dependency in [${table}]: it exists only on this PC`);
      }
    }
  });
}

function checkCargoConfig(lines, add) {
  lines.forEach((raw, i) => {
    const line = stripTomlComment(raw);
    const h = line.match(TOML_HEADER);
    if (h && isPatchTable(h[1].replace(/\s+/g, ""))) add(i, "cargo-patch", `[${h[1]}] table in cargo config`);
    if (/^\s*paths\s*=/.test(line)) add(i, "cargo-config-paths", "`paths` override in cargo config: local crate folders");
  });
}

/** Package names of the repository's own crates (Cargo.lock lists them without a source). */
function ownPackages(tomls) {
  const names = new Set();
  for (const lines of tomls) {
    let table = "";
    for (const raw of lines) {
      const line = stripTomlComment(raw);
      const h = line.match(TOML_HEADER);
      if (h) { table = h[1].trim(); continue; }
      const m = table === "package" && line.match(/^\s*name\s*=\s*"([^"]+)"/);
      if (m) names.add(m[1]);
    }
  }
  return names;
}

function checkCargoLock(lines, own, add) {
  const flush = (pkg) => {
    if (!pkg || pkg.nameLine < 0) return;
    if (pkg.source === null) {
      if (!own.has(pkg.name)) add(pkg.nameLine, "lock-path-source", `package ${pkg.name} has no source: a path dependency outside this repository`);
    } else if (/^(git\+file:|path\+|registry\+file:|sparse\+file:)/.test(pkg.source)) {
      add(pkg.sourceLine, "lock-local-source", `package ${pkg.name} comes from the local disk`);
    }
  };
  let pkg = null;
  lines.forEach((line, i) => {
    if (/^\s*\[\[package\]\]\s*$/.test(line)) {
      flush(pkg);
      pkg = { name: "", nameLine: -1, source: null, sourceLine: -1 };
      return;
    }
    if (/^\s*\[/.test(line)) { flush(pkg); pkg = null; return; }
    if (!pkg) return;
    let m = line.match(/^\s*name\s*=\s*"([^"]+)"/);
    if (m) { pkg.name = m[1]; pkg.nameLine = i; }
    m = line.match(/^\s*source\s*=\s*"([^"]*)"/);
    if (m) { pkg.source = m[1]; pkg.sourceLine = i; }
  });
  flush(pkg);
}

function checkText(lines, names, add) {
  const nameRules = names.map((n) => ({
    name: n,
    re: new RegExp(`(?:(?<![\\w.-])${escapeRe(n)}(?=[\\\\/])|(?<=[\\\\/])${escapeRe(n)}(?![\\w.-]))`, "gi"),
  }));
  lines.forEach((line, i) => {
    if (line.includes(ALLOW_MARK)) return;
    let homeHit = false;
    for (const rule of HOME_RULES) {
      for (const m of line.matchAll(rule)) {
        const name = trimName(m[1]);
        if (!name || isPlaceholder(name) || inUrl(line, m.index)) continue;
        add(i, "user-path", `local home folder with an account name (${name})`);
        homeHit = true;
      }
    }
    if (!homeHit) {
      for (const m of line.matchAll(APPDATA_RULE)) {
        const seg = m[1];
        if (isPlaceholder(seg) || /userprofile|home/i.test(seg) || inUrl(line, m.index)) continue;
        add(i, "appdata-path", `Windows profile path fragment (${seg}\\AppData): ${seg} looks like an account name`);
      }
      for (const { name, re } of nameRules) {
        for (const m of line.matchAll(re)) {
          if (inUrl(line, m.index)) continue;
          add(i, "account-name", `account name ${name} in a path`);
        }
      }
    }
    for (const m of line.matchAll(PRIVATE_RULE)) {
      add(i, "private-repo", `private repository name or address (${m[0]})`);
    }
  });
}

const isBinary = (buf) => buf.subarray(0, 8000).includes(0);

/**
 * Checks the git working tree at `root`. Returns { findings: [{file, line, rule, reason, text}],
 * warnings: [string] }. `names`: account names to look for (see knownNames).
 */
export function scan(root, names) {
  const tracked = zsplit(git(root, ["ls-files", "-z"]));
  const untracked = zsplit(git(root, ["ls-files", "-z", "--others", "--exclude-standard"]));
  const findings = [];
  const seen = new Set();
  const files = new Map();
  for (const rel of tracked) {
    const abs = path.join(root, rel);
    let st;
    try { st = lstatSync(abs); } catch { continue; } // deleted in the working tree
    if (!st.isFile()) continue;
    const buf = readFileSync(abs);
    if (isBinary(buf)) continue;
    files.set(rel, buf.toString("utf8").split(/\r?\n/));
  }
  const adder = (rel, lines) => (i, rule, reason) => {
    const key = `${rel}\0${i}\0${rule}`;
    if (seen.has(key)) return;
    seen.add(key);
    findings.push({ file: rel, line: i + 1, rule, reason, text: excerpt(lines[i] ?? "") });
  };
  const tomls = [...files].filter(([rel]) => path.posix.basename(rel) === "Cargo.toml");
  const own = ownPackages(tomls.map(([, lines]) => lines));
  for (const [rel, lines] of files) {
    const add = adder(rel, lines);
    const base = path.posix.basename(rel);
    if (base === "Cargo.toml") checkCargoToml(lines, add);
    if (/(^|\/)\.cargo\/config(\.toml)?$/.test(rel)) checkCargoConfig(lines, add);
    if (base === "Cargo.lock") checkCargoLock(lines, own, add);
    checkText(lines, names, add);
  }
  findings.sort((a, b) => a.file.localeCompare(b.file) || a.line - b.line || a.rule.localeCompare(b.rule));
  const warnings = untracked.map((rel) => `not tracked and not ignored: ${rel}`);
  return { findings, warnings };
}

function report({ findings, warnings }) {
  for (const f of findings) {
    console.log(`${f.file}:${f.line}: [${f.rule}] ${f.reason}`);
    console.log(`    ${f.text}`);
  }
  for (const w of warnings) console.log(`warning: ${w}`);
  console.log(`${findings.length} findings`);
  if (warnings.length) console.log(`${warnings.length} warnings`);
}

// ---------------------------------------------------------------------------------------------
// Self-test: a throwaway git repository with known bad and harmless lines. The bad paths are built
// from pieces so that this file itself stays free of findings.

function selfTest() {
  const B = "\\";
  const U = "Us" + "ers";
  const H = "ho" + "me";
  const P = "-pri" + "vate";
  const ACCT = "zed42";
  /** [path, [[line, expected rule or null], ...]] */
  const fixtures = [
    ["Cargo.toml", [
      ["[package]", null],
      ['name = "demo"', null],
      ["[dependencies]", null],
      ['worker-ui = { path = "../WorkerUI" }', "cargo-path-dep"],
      ['serde = "1"', null],
      [`worker = { git = "https://github.com/acme/WorkerUI${P}" }`, "private-repo"],
      ['# old = { path = "../old" }', null],
      ["[target.'cfg(windows)'.dependencies.foo]", null],
      ['path = "../foo"', "cargo-path-dep"],
      ["[[bin]]", null],
      ['name = "tool"', null],
      ['path = "src/tool.rs"', null],
      ["[patch.crates-io]", "cargo-patch"],
      ['egui = { git = "https://github.com/someone/egui" }', null],
    ]],
    ["crates/sub/Cargo.toml", [
      ["[package]", null],
      ['name = "sub"', null],
      ["[dev-dependencies]", null],
      ['bar = { version = "1", path = "../../bar" }', "cargo-path-dep"],
    ]],
    ["Cargo.lock", [
      ["version = 4", null],
      ["", null],
      ["[[package]]", null],
      ['name = "demo"', null],
      ['version = "0.1.0"', null],
      ["", null],
      ["[[package]]", null],
      ['name = "outside"', "lock-path-source"],
      ['version = "0.1.0"', null],
      ["", null],
      ["[[package]]", null],
      ['name = "serde"', null],
      ['source = "registry+https://github.com/rust-lang/crates.io-index"', null],
      ["", null],
      ["[[package]]", null],
      ['name = "worker-ui"', null],
      [`source = "git+https://github.com/acme/WorkerUI${P}?rev=abc#abc"`, "private-repo"],
      ["", null],
      ["[[package]]", null],
      ['name = "local-git"', null],
      ['source = "git+file:///srv/git/local-git#abc"', "lock-local-source"],
      ["", null],
      ["[[package]]", null],
      ['name = "sub"', null],
    ]],
    [".cargo/config.toml", [
      ["[patch.crates-io]", "cargo-patch"],
      ['paths = ["../override"]', "cargo-config-paths"],
      ["[target.x86_64-pc-windows-msvc]", null],
      ['rustflags = ["-C", "target-feature=+crt-static"]', null],
    ]],
    ["docs/notes.md", [
      [`Build at C:${B}${U}${B}alice${B}src${B}app`, "user-path"],
      [`Escaped: "C:${B}${B}${U}${B}${B}bob${B}${B}x"`, "user-path"],
      [`Forward: c:/${U.toLowerCase()}/dan/x`, "user-path"],
      [`No drive: ${B}${U}${B}eve${B}x`, "user-path"],
      [`Example: C:${B}${U}${B}<name>${B}.cargo`, null],
      [`Linux: /${H}/carol/work`, "user-path"],
      [`Mac: /${U}/dave/code`, "user-path"],
      [`Placeholders: /home/<name>/, /${U}/<name>/, /home/$USER/, C:${B}${U}${B}%USERNAME%${B}x`, null],
      [`Profile: %USERPROFILE%${B}AppData${B}Local and ~${B}AppData${B}Roaming`, null],
      [`Fragment: erin${B}AppData${B}Roaming${B}x`, "appdata-path"],
      [`Account fragment: work${B}${ACCT}${B}RouteWorker`, "account-name"],
      [`Account at the end: D:${B}src${B}${ACCT}`, "account-name"],
      [`Not the account: ${ACCT}abc${B}x and ${ACCT}.io/x`, null],
      [`Link: https://example.com/home/frank/${U}/x`, null],
      [`Repo: git@github.com:acme/SOCKWorker${P}.git`, "private-repo"],
      [`Words: the \`${P}\` suffix`, null],
      [`Allowed: /${H}/gina/x ${ALLOW_MARK}`, null],
      [`Empty: C:${B}${U}${B}`, null],
    ]],
  ];

  const tmp = mkdtempSync(path.join(os.tmpdir(), "check-public-"));
  const failures = [];
  try {
    const repo = path.join(tmp, "repo");
    mkdirSync(repo);
    git(repo, ["init", "-q"]);
    git(repo, ["config", "core.autocrlf", "false"]);
    const expected = [];
    for (const [rel, rows] of fixtures) {
      const abs = path.join(repo, rel);
      mkdirSync(path.dirname(abs), { recursive: true });
      writeFileSync(abs, rows.map(([t]) => t).join("\n") + "\n");
      rows.forEach(([, rule], i) => { if (rule) expected.push(`${rel}:${i + 1}:${rule}`); });
    }
    // Binary file with a path inside: skipped.
    writeFileSync(path.join(repo, "blob.bin"), Buffer.concat([Buffer.from([0, 1, 2]), Buffer.from(`C:${B}${U}${B}alice`)]));
    writeFileSync(path.join(repo, ".gitignore"), "ignored.txt\n");
    git(repo, ["add", "-A"]);
    // Not added: one ignored (no warning), one not ignored (warning only, not a finding).
    writeFileSync(path.join(repo, "ignored.txt"), `/${H}/carol/x\n`);
    writeFileSync(path.join(repo, "scratch.txt"), `/${H}/carol/x\n`);

    const got = scan(repo, knownNames([ACCT], false));
    const gotKeys = got.findings.map((f) => `${f.file}:${f.line}:${f.rule}`);
    const missing = expected.filter((k) => !gotKeys.includes(k));
    const extra = gotKeys.filter((k) => !expected.includes(k));
    for (const k of missing) failures.push(`missed: ${k}`);
    for (const k of extra) failures.push(`unexpected: ${k}`);
    const wantWarn = ["not tracked and not ignored: scratch.txt"];
    if (JSON.stringify(got.warnings) !== JSON.stringify(wantWarn)) {
      failures.push(`warnings: got ${JSON.stringify(got.warnings)}, want ${JSON.stringify(wantWarn)}`);
    }

    // A clean repository: 0 findings, 0 warnings.
    const clean = path.join(tmp, "clean");
    mkdirSync(clean);
    git(clean, ["init", "-q"]);
    git(clean, ["config", "core.autocrlf", "false"]);
    writeFileSync(path.join(clean, "README.md"), `Home: C:${B}${U}${B}<name>, /home/<name>/, ~/.cargo\n`);
    writeFileSync(path.join(clean, "Cargo.toml"), '[package]\nname = "clean"\n[dependencies]\nserde = "1"\n');
    git(clean, ["add", "-A"]);
    const c = scan(clean, knownNames([ACCT], false));
    if (c.findings.length || c.warnings.length) {
      failures.push(`clean repo: ${c.findings.length} findings, ${c.warnings.length} warnings`);
    }

    // Name list: placeholders, short names and root are dropped.
    const n = knownNames(["<name>", "ab", "root", ACCT], false);
    if (JSON.stringify(n) !== JSON.stringify([ACCT])) failures.push(`knownNames: ${JSON.stringify(n)}`);

    if (failures.length) {
      for (const f of failures) console.log(`FAIL ${f}`);
      console.log(`self-test: ${failures.length} failures`);
      return 1;
    }
    console.log(`self-test: ok (${expected.length} expected findings caught, clean repo 0 findings)`);
    return 0;
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

// ---------------------------------------------------------------------------------------------

function main(argv) {
  let root = DEFAULT_ROOT;
  const names = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--self-test") return selfTest();
    if (a === "--root" && i + 1 < argv.length) root = path.resolve(argv[++i]);
    else if (a === "--name" && i + 1 < argv.length) names.push(argv[++i]);
    else {
      console.error(`check-public: unknown argument ${a}`);
      console.error("usage: node tools/check-public.mjs [--root <dir>] [--name <account>]... | --self-test");
      return 2;
    }
  }
  let result;
  try {
    result = scan(root, knownNames(names));
  } catch (e) {
    console.error(`check-public: ${e.message}`);
    return 2;
  }
  report(result);
  return result.findings.length ? 1 : 0;
}

process.exitCode = main(process.argv.slice(2));
