#!/usr/bin/env node
// Card 118: the source archive of a release. No network: `git archive` of a ref into a zip, then the
// list of files in it, the path and the SHA-256. See docs/release-sources.md.
//
//   node scripts/source-archive.mjs                 -> HEAD, version from package.json, into dist-sources/
//   node scripts/source-archive.mjs --ref v3.0.0    -> another ref
//   node scripts/source-archive.mjs --out <folder>
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** Kept out of the archive even when tracked: notes of the agents and local task cards. */
const EXCLUDED = [".scratch", ".cursor/tasks"];

export const archiveName = (version) => `v2t-${version}-sources.zip`;

/** The arguments of `git`, never a shell line. */
export function archiveArgs(ref, outFile) {
  return ["archive", "--format=zip", `--output=${outFile}`, ref, "--", ".", ...EXCLUDED.map((p) => `:(exclude)${p}`)];
}

export function sha256File(path) {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

function git(args) {
  const r = spawnSync("git", ["-C", ROOT, ...args], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  if (r.status !== 0) throw new Error(`git ${args[0]} failed: ${r.stderr || r.error?.message}`);
  return r.stdout;
}

function main(argv) {
  const opt = (name) => {
    const at = argv.indexOf(name);
    return at >= 0 ? argv[at + 1] : undefined;
  };
  const ref = opt("--ref") ?? "HEAD";
  if (!/^[A-Za-z0-9._/-]+$/.test(ref)) throw new Error(`unsafe ref: ${ref}`);
  const out = opt("--out") ?? join(ROOT, "dist-sources");
  const version = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf8")).version;
  mkdirSync(out, { recursive: true });
  const file = join(out, archiveName(version));
  git(archiveArgs(ref, file));
  const commit = git(["rev-parse", ref]).trim();
  const files = git(["ls-tree", "-r", "--name-only", ref])
    .split("\n")
    .filter((f) => f && !EXCLUDED.some((p) => f === p || f.startsWith(`${p}/`)));
  const sum = sha256File(file);
  writeFileSync(`${file}.files.txt`, `${files.join("\n")}\n`);
  writeFileSync(`${file}.sha256`, `${sum}  ${archiveName(version)}\n`);
  console.log(`ref: ${ref} (${commit})`);
  console.log(`archive: ${file}`);
  console.log(`files: ${files.length} (list: ${file}.files.txt)`);
  console.log(`sha256: ${sum}`);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    console.error(e instanceof Error ? e.message : String(e));
    process.exit(1);
  }
}
