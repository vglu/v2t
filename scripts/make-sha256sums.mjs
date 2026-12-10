#!/usr/bin/env node
// Card 123: SHA256SUMS of the release files, in the format of `sha256sum` (`<hex>  <name>`, one line per
// file, sorted by name, bare file names). `sha256sum -c SHA256SUMS` in the folder of the files checks
// them. Files are hashed as streams: release files may be large. No network, no dependencies.
//
//   node scripts/make-sha256sums.mjs --out <dir>/SHA256SUMS <file>...
//   node scripts/make-sha256sums.mjs --check <dir>/SHA256SUMS      names of files that differ, exit 1
import { createHash } from "node:crypto";
import { createReadStream, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { pathToFileURL } from "node:url";

export function sha256File(path) {
  return new Promise((done, fail) => {
    const h = createHash("sha256");
    createReadStream(path)
      .on("error", fail)
      .on("data", (d) => h.update(d))
      .on("end", () => done(h.digest("hex")));
  });
}

/** The text of SHA256SUMS for `paths`. Names sha256sum would escape (`\`, line breaks) are refused. */
export async function sha256sums(paths) {
  const seen = new Set();
  const items = [];
  for (const p of paths) {
    const name = basename(p);
    if (/[\\\r\n]/.test(name)) throw new Error(`${JSON.stringify(name)}: this name cannot be written to SHA256SUMS`);
    if (seen.has(name)) throw new Error(`${name}: twice in the list`);
    seen.add(name);
    items.push({ name, path: p });
  }
  items.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
  let text = "";
  for (const it of items) text += `${await sha256File(it.path)}  ${it.name}\n`;
  return text;
}

/** Names in `sumsFile` whose file (beside it) is missing or differs. */
export async function checkSums(sumsFile) {
  const dir = dirname(sumsFile);
  const bad = [];
  for (const line of readFileSync(sumsFile, "utf8").split("\n")) {
    if (!line) continue;
    const m = /^([0-9a-f]{64}) {2}(.+)$/.exec(line);
    if (!m) throw new Error(`not a sha256sum line: ${JSON.stringify(line)}`);
    const got = await sha256File(join(dir, m[2])).catch(() => null);
    if (got !== m[1]) bad.push(m[2]);
  }
  return bad;
}

async function main(argv) {
  if (argv[0] === "--check" && argv[1]) {
    const bad = await checkSums(argv[1]);
    for (const n of bad) console.error(`differs: ${n}`);
    if (bad.length) process.exit(1);
    console.log("all files match");
    return;
  }
  if (argv[0] !== "--out" || !argv[1] || argv.length < 3) {
    throw new Error("usage: make-sha256sums.mjs --out <SHA256SUMS> <file>... | --check <SHA256SUMS>");
  }
  const text = await sha256sums(argv.slice(2));
  writeFileSync(argv[1], text);
  process.stdout.write(text);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  main(process.argv.slice(2)).catch((e) => {
    console.error(`make-sha256sums: ${e.message}`);
    process.exit(1);
  });
}
