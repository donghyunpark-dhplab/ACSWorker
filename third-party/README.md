# third-party/

Inputs for `tools/gen-third-party-notices.mjs` that cannot be taken from the dependency packages
themselves. The notice file it writes is a legal notice shipped with the app: **everything here is
copied verbatim from the source recorded in the manifest. Never write, paraphrase or "fix up" a licence
text or a copyright line.** The script and this folder are ported from RouteWorker and SockWorker (same rules); the
licence policy (the accepted-licence list) lives inside the generator (`ALLOWED_LIST`).

## Output

`node tools/gen-third-party-notices.mjs` audits the dependency graph of the app (package `acsworker`,
binary `acsworker`: Rust crates with the release features, normal + build
dependencies, union of Windows x86_64 and Linux x86_64, platform-only crates marked) and writes
`THIRD-PARTY-NOTICES.txt` in the repository root; `--check` audits without writing and fails on findings
or a stale output (the Windows release build runs it before building).

It needs only Node built-ins, cargo and rustc. The graph is resolved from `cargo metadata` and
`rustc --print cfg --target <t>` as a native build on each platform would resolve it (see the script
header), so the output does not depend on the machine that generates it. Every run also compares that
graph with `cargo tree` for the machine's own platform (exact there) and fails if they differ.

Entries in this folder that the graph no longer uses are reported as stale (`WARNING`); remove them.
The generated file and the sha256 checks ignore CR, so a Windows checkout with CRLF line endings (git
`autocrlf`) verifies the same as an LF one.

## license-texts/ — supplementary licence texts

For a component whose published crate contains no text for the licence ACSWorker uses. One file per
component and licence: `<name>-<version>.<SPDX>.txt`, plus an entry in `manifest.json` with `kind`,
`component`, `version`, `spdx`, `file`, `sha256` (of the file with LF line endings), `source` (`url`, and
for an upstream repository also `repository`, `commit`, `path`), `retrieved` and a `note`.

Where to get the text, in this order:

1. The crate's registry source (`~/.cargo/registry/src/…`), when it holds the text.
2. The component's own upstream repository at the commit or tag of the published version (for crates,
   `.cargo_vcs_info.json` in the registry source gives the commit). Use a raw URL pinned to that commit
   and record URL and commit in the manifest. If that commit is not in the public repository, use the
   commit of the release tag of that version and say so in the `note` (the egui 0.37.0 crates whose
   commit is 7c0b404… are recorded this way).
3. If none of these gives the text with certainty: leave the component flagged and ask; do not use a
   generic text.

Rules the script enforces:

- Files are copied byte for byte from their source (no edits). The manifest `sha256` is over the content
  with line endings normalised to LF.
- An override is used only when the package itself ships no text for the chosen licence (in its root or
  a `LICENSES/` folder), and only when kind, name **and** version match exactly. After a version bump the
  component is flagged again (`TEXT MISSING`) until someone re-verifies the text for the new version and
  adds a new entry.
- The file's sha256 must match the manifest, the file must be recognised as the declared licence, the
  licence must be on the allow-list, and every file in the folder must be in the manifest.
- Entries that are no longer needed are reported as `WARNING`; remove them.

## additional-notices/ — licences covering part of a component beyond its declared licence

For a component whose upstream states that part of the shipped code is covered by a further licence file
that the declared licence does not include. Now: accesskit and its adapters (source files that begin
"Derived from Chromium's accessibility abstraction … governed by a BSD-style license … in the
LICENSE.chromium file"). (The fonts come from the OS through worker-ui; egui's `default_fonts` is off.) Add an entry only when the upstream itself says so explicitly.

Same file and manifest rules as `license-texts/` (the source must be the upstream repository at the
published commit or release tag, raw URL pinned to it; byte-exact copy; `sha256` over LF; the licence must
be on the allow-list and the file must be recognised as it), plus `covers`: which part of the code the
text applies to (printed in the component list as "Also under"). When the component's version in the
graph has no entry, the run fails (`ADDITIONAL NOTICE not verified`) until someone re-checks that version.

## embedded-assets/ — third-party files embedded in an executable

For files that come from a third-party package outside the dependency graph and are embedded in the
ACSWorker executable. Now: the lucide icon font subset of the worker-ui crate
(`crates/worker-ui/assets/lucide-subset.ttf`, made from the npm package `lucide-static`; the provenance
header of that crate's `src/lucide.gen.rs` records `// source-package:`, `// source-sha256:`, `// output:`,
`// output-sha256:`; found through `cargo metadata`). ACSWorker has no icon subset of its own yet; one
would be a second `embeddedIn` entry of the same manifest entry.

The run fails (`EMBEDDED ASSET not verified`) when the provenance names another package version or source
file than the manifest, or when the embedded file's sha256 differs from its provenance (regenerate it).
Regenerating with a different icon list from the same source needs no manifest change; a new upstream
version does: fetch its licence file again and update the entry.
