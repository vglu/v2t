#!/usr/bin/env node
// Card 117: prepare the files of the Standard installer from src-tauri/components.manifest.json.
//
// No network: every archive must already lie in the cache folder (--from, default
// src-tauri/bundle-cache), named like the last part of its manifest URL. Each one is checked against
// the manifest (size, then SHA-256) before anything is unpacked; from a zip only the files the
// manifest names are taken, with the same path rules as the Rust component manager
// (components.rs, safe_rel_path). The result goes flat under src-tauri/bundle-staging/<component>/,
// which src-tauri/tauri.bundle.conf.json puts beside the program. bundle-staging and bundle-cache are
// in .gitignore: binaries are never committed.
//
//   node scripts/prepare-bundle.mjs --list            expected files of the installer, nothing read
//   node scripts/prepare-bundle.mjs [--from <dir>] [--out <dir>]
//   node scripts/prepare-bundle.mjs --download [...]  CI only (CI=true): fetch the archives into --from
//                                                     from the manifest URLs, each checked before use
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import zlib from "node:zlib";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
export const MANIFEST = join(ROOT, "src-tauri", "components.manifest.json");
export const DEFAULT_FROM = join(ROOT, "src-tauri", "bundle-cache");
export const DEFAULT_OUT = join(ROOT, "src-tauri", "bundle-staging");
/** Folder name of the staged files as the Tauri overlay sees it (relative to src-tauri). */
export const STAGING_REL = "bundle-staging";
/** Said only for a manifest without whisper-cli (the real one has it since ADR 0006, "First run"). */
export const WHISPER_PENDING = "whisper-cli: not in the manifest yet (card 114/owner decision)";

const DEVICES = new Set(["con", "prn", "aux", "nul", "conin$", "conout$"]);

/** A safe relative path with `/` separators, or null. Mirrors safe_rel_path in components.rs. */
export function safeRelPath(raw) {
  if (typeof raw !== "string") return null;
  let s = raw.replace(/\\/g, "/");
  if (s.endsWith("/")) s = s.slice(0, -1);
  if (s === "" || s.startsWith("/")) return null;
  const parts = s.split("/");
  for (const part of parts) {
    const stem = part.split(".")[0].trimEnd().toLowerCase();
    const numbered = /^(com|lpt)[0-9¹²³]$/u.test(stem);
    if (
      part === "" ||
      part === "." ||
      part === ".." ||
      part.endsWith(".") ||
      part.endsWith(" ") ||
      part.includes(":") ||
      part.includes("\0") ||
      DEVICES.has(stem) ||
      numbered
    ) {
      return null;
    }
  }
  return parts.join("/");
}

const baseName = (rel) => rel.slice(rel.lastIndexOf("/") + 1);

/** The platform of the Standard installer (ADR 0006: entries may name one platform). */
export const STANDARD_PLATFORM = "windows-x64";

/**
 * The entries the Standard installer carries: those for every platform or for Windows x64, minus
 * `"bundle": false` (the Vulkan build of whisper-cli is downloaded on request). The same rule as
 * `ComponentEntry::in_standard` in components.rs.
 */
export function standardComponents(manifest) {
  return (manifest.components ?? []).filter(
    (e) => (e.platform === undefined || e.platform === STANDARD_PLATFORM) && e.bundle !== false,
  );
}

/** What the installer holds by manifest: staged files per component, and what is still pending. */
export function plan(manifest) {
  const components = [];
  const seen = new Map();
  for (const e of standardComponents(manifest)) {
    if (!safeRelPath(e.name) || e.name.includes("/")) throw new Error(`${e.name}: unsafe component name`);
    const files = e.files.map((f) => {
      const rel = safeRelPath(f);
      if (!rel) throw new Error(`${e.name}: unsafe file name in the manifest: ${JSON.stringify(f)}`);
      const base = baseName(rel);
      // Everything lands beside the program: two files of one name would overwrite each other.
      if (seen.has(base)) throw new Error(`${e.name}: ${base} is also a file of ${seen.get(base)}`);
      seen.set(base, e.name);
      return { member: rel, target: `${e.name}/${base}`, base };
    });
    let archiveName;
    try {
      archiveName = decodeURIComponent(new URL(e.url).pathname.split("/").pop() ?? "");
    } catch {
      archiveName = "";
    }
    if (!safeRelPath(archiveName) || archiveName.includes("/")) {
      throw new Error(`${e.name}: unsafe archive name in the URL ${e.url}`);
    }
    components.push({ name: e.name, version: e.version, archive: e.archive ?? "file", archiveName, size: e.size, sha256: e.sha256.trim().toLowerCase(), files });
  }
  const pending = components.some((c) => c.name === "whisper-cli") ? [] : ["whisper-cli"];
  return { components, pending };
}

/** The expected list of staged files (the "file list check" of card 117), without any disk access. */
export function expectedList(manifest) {
  const p = plan(manifest);
  return { files: p.components.flatMap((c) => c.files.map((f) => f.target)), pending: p.pending };
}

/**
 * `bundle.resources` of tauri.bundle.conf.json: staged file -> bare name beside the program. Tauri
 * merges `--config` as a JSON merge patch, so this object replaces the array of tauri.conf.json:
 * its entries (`baseResources`) are kept at the same place.
 */
/**
 * Card 118: the license texts of the repository (`licenses/`) go beside the program as `licenses/`.
 * Both overlays (Standard and Lite) carry it; the Portable ZIP takes the same folder (card 120).
 */
export const LICENSE_RESOURCES = Object.freeze({ "../licenses/": "licenses/" });

export function overlayResources(manifest, baseResources = []) {
  const out = {};
  for (const r of baseResources) out[r] = r;
  Object.assign(out, LICENSE_RESOURCES);
  for (const c of plan(manifest).components) {
    for (const f of c.files) out[`${STAGING_REL}/${f.target}`] = f.base;
  }
  return out;
}

// ---------- zip (stored and deflate; no zip64, no encryption) ----------

export function readZip(buf, component) {
  const fail = (m) => {
    throw new Error(`${component}: ${m}`);
  };
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 0xffff); i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) fail("not a zip archive");
  const count = buf.readUInt16LE(eocd + 10);
  const cdOffset = buf.readUInt32LE(eocd + 16);
  if (count === 0xffff || cdOffset === 0xffffffff) fail("zip64 archives are not supported");
  const entries = new Map();
  let p = cdOffset;
  for (let i = 0; i < count; i++) {
    if (p + 46 > buf.length || buf.readUInt32LE(p) !== 0x02014b50) fail("damaged zip directory");
    const flags = buf.readUInt16LE(p + 8);
    const method = buf.readUInt16LE(p + 10);
    const crc = buf.readUInt32LE(p + 16);
    const packed = buf.readUInt32LE(p + 20);
    const size = buf.readUInt32LE(p + 24);
    const n = buf.readUInt16LE(p + 28);
    const x = buf.readUInt16LE(p + 30);
    const c = buf.readUInt16LE(p + 32);
    const local = buf.readUInt32LE(p + 42);
    const name = buf.subarray(p + 46, p + 46 + n).toString("utf8");
    entries.set(name.replace(/\\/g, "/"), { flags, method, crc, packed, size, local });
    p += 46 + n + x + c;
  }
  return entries;
}

export function extract(buf, e, component, member) {
  const fail = (m) => {
    throw new Error(`${component}: ${member}: ${m}`);
  };
  if (e.flags & 1) fail("encrypted members are not supported");
  if (e.packed === 0xffffffff || e.size === 0xffffffff) fail("zip64 members are not supported");
  if (buf.readUInt32LE(e.local) !== 0x04034b50) fail("damaged local header");
  const start = e.local + 30 + buf.readUInt16LE(e.local + 26) + buf.readUInt16LE(e.local + 28);
  const raw = buf.subarray(start, start + e.packed);
  let data;
  if (e.method === 0) data = Buffer.from(raw);
  else if (e.method === 8) data = zlib.inflateRawSync(raw, { maxOutputLength: e.size || 1 });
  else fail(`compression method ${e.method} is not supported`);
  if (data.length !== e.size) fail("unpacked size differs from the zip directory");
  if (zlib.crc32(data) !== e.crc) fail("CRC mismatch");
  return data;
}

// ---------- prepare ----------

/** Check every archive, then write the staged files. Returns the staged paths (relative to `out`). */
export function prepareBundle({ manifest, from = DEFAULT_FROM, out = DEFAULT_OUT, log = console.log }) {
  const p = plan(manifest);
  // 1. Everything is read and checked before anything is written.
  const ready = [];
  for (const c of p.components) {
    const file = join(from, c.archiveName);
    if (!existsSync(file)) throw new Error(`${c.name}: ${c.archiveName} not found in ${from} (no network: put it there first)`);
    const buf = readFileSync(file);
    if (buf.length !== c.size) throw new Error(`${c.name}: size ${buf.length}, the manifest says ${c.size}`);
    const got = createHash("sha256").update(buf).digest("hex");
    if (got !== c.sha256) throw new Error(`${c.name}: SHA-256 ${got}, the manifest says ${c.sha256}`);
    if (c.archive === "zip") {
      const entries = readZip(buf, c.name);
      for (const f of c.files) {
        const e = entries.get(f.member);
        if (!e) throw new Error(`${c.name}: ${f.member} is not in ${c.archiveName}`);
        ready.push({ target: f.target, data: extract(buf, e, c.name, f.member) });
      }
    } else if (c.archive === "file") {
      if (c.files.length !== 1) throw new Error(`${c.name}: a plain file component names one file`);
      ready.push({ target: c.files[0].target, data: buf });
    } else {
      throw new Error(`${c.name}: archive kind ${JSON.stringify(c.archive)} is not supported`);
    }
    log(`${c.name} ${c.version}: size and SHA-256 match the manifest`);
  }
  // 2. Write: only the folders of the manifest components and PENDING.json are replaced.
  mkdirSync(out, { recursive: true });
  for (const c of p.components) rmSync(join(out, c.name), { recursive: true, force: true });
  for (const r of ready) {
    const dest = join(out, ...r.target.split("/"));
    if (!resolve(dest).startsWith(resolve(out))) throw new Error(`${r.target}: outside ${out}`);
    mkdirSync(dirname(dest), { recursive: true });
    writeFileSync(dest, r.data);
  }
  writeFileSync(join(out, "PENDING.json"), JSON.stringify({ pending: p.pending }) + "\n");
  for (const name of p.pending) if (name === "whisper-cli") log(WHISPER_PENDING);
  return ready.map((r) => r.target);
}

// ---------- download (card 123: CI only) ----------

/**
 * Fetch every archive of the manifest into `to`. Each download is checked here (https only, size,
 * then SHA-256) before it is written; a mismatch writes nothing and stops. `prepareBundle` then
 * checks the files once more. Only the release workflow uses this (`--download` needs CI=true).
 */
export async function downloadComponents({ manifest, to, fetchImpl = globalThis.fetch, log = console.log }) {
  const p = plan(manifest);
  const written = [];
  for (const c of p.components) {
    const url = standardComponents(manifest).find((e) => e.name === c.name).url;
    if (new URL(url).protocol !== "https:") throw new Error(`${c.name}: only https URLs are downloaded: ${url}`);
    const res = await fetchImpl(url, { redirect: "follow" });
    if (!res.ok) throw new Error(`${c.name}: HTTP ${res.status} for ${url}`);
    const buf = Buffer.from(await res.arrayBuffer());
    if (buf.length !== c.size) throw new Error(`${c.name}: size ${buf.length}, the manifest says ${c.size}`);
    const got = createHash("sha256").update(buf).digest("hex");
    if (got !== c.sha256) throw new Error(`${c.name}: SHA-256 ${got}, the manifest says ${c.sha256}`);
    mkdirSync(to, { recursive: true });
    writeFileSync(join(to, c.archiveName), buf);
    written.push(c.archiveName);
    log(`${c.name} ${c.version}: downloaded, size and SHA-256 match the manifest`);
  }
  return written;
}

async function main(argv) {
  const args = { list: false, download: false, from: DEFAULT_FROM, out: DEFAULT_OUT };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--list") args.list = true;
    else if (a === "--download") args.download = true;
    else if (a === "--from" || a === "--out") {
      const v = argv[++i];
      if (!v) throw new Error(`${a} needs a folder`);
      args[a.slice(2)] = resolve(v);
    } else throw new Error(`unknown argument ${a}`);
  }
  if (args.download && process.env.CI !== "true") {
    throw new Error("--download is for CI only (the release workflow); put the archives in the cache folder by hand");
  }
  const manifest = JSON.parse(readFileSync(MANIFEST, "utf8"));
  if (args.download) await downloadComponents({ manifest, to: args.from });
  if (args.list) {
    const { files, pending } = expectedList(manifest);
    for (const f of files) console.log(f);
    for (const name of pending) if (name === "whisper-cli") console.error(`warning: ${WHISPER_PENDING}`);
    return;
  }
  const written = prepareBundle({ manifest, from: args.from, out: args.out });
  const bytes = written.reduce((sum, t) => sum + statSync(join(args.out, ...t.split("/"))).size, 0);
  console.log(`staged ${written.length} files in ${args.out}: ${bytes} bytes on disk`);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  main(process.argv.slice(2)).catch((e) => {
    console.error(`prepare-bundle: ${e.message}`);
    process.exit(1);
  });
}
