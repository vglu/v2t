#!/usr/bin/env node
// Card 120: make the Portable ZIP from files that are already built. No network, no dependencies,
// no build: the release exe (src-tauri/target/release/v2t.exe), the staged components
// (src-tauri/bundle-staging, `npm run bundle:prepare`), `licenses/` and the font license are put at
// the same places as the Standard installer puts them (src-tauri/tauri.bundle.conf.json), plus the
// marker `portable.txt` and `README.txt`, under one top folder `v2t-<version>/`.
//
//   node scripts/make-portable.mjs --list [--out <dir>]   the content of the ZIP; nothing is written
//   node scripts/make-portable.mjs [--out <dir>]          write the ZIP and <zip>.sha256, print size and sha256
import { createHash } from "node:crypto";
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync, writeSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import zlib from "node:zlib";
import { safeRelPath } from "./prepare-bundle.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
/** Same name as `PORTABLE_MARKER` in src-tauri/src/portable.rs. */
export const PORTABLE_MARKER = "portable.txt";
export const README = "README.txt";
export const EXE = "v2t.exe";
const DEFAULT_OUT = (root) => join(root, "src-tauri", "target", "release", "bundle", "portable");

/** Every name must be a safe relative path, and unique without regard to case (Windows). */
export function checkNames(names) {
  const seen = new Map();
  for (const name of names) {
    const rel = safeRelPath(name);
    if (!rel || rel !== name) throw new Error(`unsafe name in the ZIP: ${JSON.stringify(name)}`);
    const key = name.toLowerCase();
    if (seen.has(key)) throw new Error(`${name}: twice in the ZIP (also ${seen.get(key)})`);
    seen.set(key, name);
  }
}

export function readmeText(version) {
  return [
    `v2t ${version} — Portable`,
    "",
    "Run v2t.exe from this folder. Nothing is installed.",
    "",
    `- ${PORTABLE_MARKER} marks this copy as portable: v2t does not offer to install its own updates.`,
    "  Download a new ZIP instead. Components (yt-dlp, ffmpeg, deno) can still be updated in Settings.",
    "- Data is NOT kept in this folder. Settings, the queue, logs, downloaded components and models are in",
    "  %APPDATA%\\com.v2t.app (the same folder as an installed v2t). API keys are in Windows",
    "  Credential Manager (entries of v2t).",
    "- Microsoft Edge WebView2 Runtime is needed. Windows 10/11 usually has it; if v2t says it cannot open",
    "  its window, install the Evergreen WebView2 Runtime from",
    "  https://developer.microsoft.com/microsoft-edge/webview2/",
    "- To remove: delete this folder. To remove the data too: delete %APPDATA%\\com.v2t.app and the v2t",
    "  entries in Credential Manager. An installed v2t uses the same data: do not delete it if you keep one.",
    "- Licenses of the bundled programs: the licenses folder.",
    "",
    `v2t ${version} — портативная версия`,
    "",
    "Запускайте v2t.exe из этой папки. Ничего не устанавливается.",
    "",
    `- ${PORTABLE_MARKER} отмечает портативную копию: v2t не предлагает установить своё обновление —`,
    "  скачайте новый ZIP. Компоненты (yt-dlp, ffmpeg, deno) обновляются в настройках как обычно.",
    "- Данные НЕ хранятся в этой папке. Настройки, очередь, журналы, скачанные компоненты и модели — в",
    "  %APPDATA%\\com.v2t.app (та же папка, что у установленной v2t). Ключи API — в «Диспетчер учётных данных»",
    "  Windows (записи v2t).",
    "- Нужен Microsoft Edge WebView2 Runtime. В Windows 10/11 он обычно есть; если v2t пишет, что не смог",
    "  открыть окно, установите WebView2 Runtime «Evergreen» с",
    "  https://developer.microsoft.com/microsoft-edge/webview2/",
    "- Удалить: удалите эту папку. Удалить и данные: удалите %APPDATA%\\com.v2t.app и записи v2t в",
    "  «Диспетчер учётных данных». Установленная v2t использует те же данные — не удаляйте их, если она есть.",
    "- Лицензии вложенных программ — в папке licenses.",
    "",
  ].join("\r\n");
}

function walk(dir, prefix = "") {
  if (!existsSync(dir) || !statSync(dir).isDirectory()) return null;
  const out = [];
  for (const name of readdirSync(dir).sort()) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p, `${prefix}${name}/`));
    else out.push({ rel: `${prefix}${name}`, source: p });
  }
  return out;
}

/** What goes into the ZIP (names relative to the top folder) and what is missing on disk. */
export function portablePlan({ root = ROOT, version, overlay }) {
  const tauri = join(root, "src-tauri");
  overlay ??= JSON.parse(readFileSync(join(tauri, "tauri.bundle.conf.json"), "utf8")).bundle.resources;
  const entries = [{ name: EXE, source: join(tauri, "target", "release", EXE) }];
  const missing = [];
  for (const [src, target] of Object.entries(overlay)) {
    const from = resolve(tauri, src);
    if (target.endsWith("/")) {
      const files = walk(from);
      if (!files || files.length === 0) missing.push(from);
      for (const f of files ?? []) entries.push({ name: `${target}${f.rel}`, source: f.source });
    } else {
      entries.push({ name: target, source: from });
    }
  }
  entries.push({ name: PORTABLE_MARKER, data: Buffer.from(`v2t ${version} portable. Do not delete: v2t then offers app updates it cannot install.\r\n`) });
  entries.push({ name: README, data: Buffer.from(readmeText(version)) });
  checkNames(entries.map((e) => e.name));
  for (const e of entries) if (e.source && !existsSync(e.source)) missing.push(e.source);
  const top = `v2t-${version}`;
  return { top, zipName: `${top}-portable-x64.zip`, entries, missing };
}

// ---------- zip writer (deflate, UTF-8 names, no zip64) ----------

const DOS_DATE = ((2026 - 1980) << 9) | (1 << 5) | 1; // fixed: the same input gives the same ZIP
const LIMIT = 0xfffffffe;

/** Writes `entries` ({ name, data } or { name, source }) into a new zip file. */
export function writeZip(file, entries) {
  checkNames(entries.map((e) => e.name));
  if (entries.length >= 0xffff) throw new Error("too many files for a zip without zip64");
  const fd = openSync(file, "w");
  const central = [];
  let offset = 0;
  const put = (buf) => {
    writeSync(fd, buf);
    offset += buf.length;
  };
  try {
    for (const e of entries) {
      const data = e.data ?? readFileSync(e.source);
      const packed = zlib.deflateRawSync(data);
      if (data.length > LIMIT || packed.length > LIMIT || offset > LIMIT) throw new Error(`${e.name}: the ZIP would need zip64`);
      const name = Buffer.from(e.name, "utf8");
      const crc = zlib.crc32(data);
      const local = Buffer.alloc(30);
      local.writeUInt32LE(0x04034b50, 0);
      local.writeUInt16LE(20, 4);
      local.writeUInt16LE(0x0800, 6); // names are UTF-8
      local.writeUInt16LE(8, 8);
      local.writeUInt16LE(0, 10);
      local.writeUInt16LE(DOS_DATE, 12);
      local.writeUInt32LE(crc, 14);
      local.writeUInt32LE(packed.length, 18);
      local.writeUInt32LE(data.length, 22);
      local.writeUInt16LE(name.length, 26);
      const c = Buffer.alloc(46);
      c.writeUInt32LE(0x02014b50, 0);
      c.writeUInt16LE(20, 4);
      c.writeUInt16LE(20, 6);
      c.writeUInt16LE(0x0800, 8);
      c.writeUInt16LE(8, 10);
      c.writeUInt16LE(DOS_DATE, 14);
      c.writeUInt32LE(crc, 16);
      c.writeUInt32LE(packed.length, 20);
      c.writeUInt32LE(data.length, 24);
      c.writeUInt16LE(name.length, 28);
      c.writeUInt32LE(offset, 42);
      central.push(Buffer.concat([c, name]));
      put(local);
      put(name);
      put(packed);
    }
    const dir = Buffer.concat(central);
    const start = offset;
    put(dir);
    const end = Buffer.alloc(22);
    end.writeUInt32LE(0x06054b50, 0);
    end.writeUInt16LE(entries.length, 8);
    end.writeUInt16LE(entries.length, 10);
    end.writeUInt32LE(dir.length, 12);
    end.writeUInt32LE(start, 16);
    put(end);
  } finally {
    closeSync(fd);
  }
}

/** Checks every input, then writes the ZIP and `<zip>.sha256`. */
export function makePortable({ root = ROOT, version, out, overlay, log = console.log }) {
  const plan = portablePlan({ root, version, overlay });
  if (plan.missing.length) {
    throw new Error(`missing (build the release and run npm run bundle:prepare first):\n  ${plan.missing.join("\n  ")}`);
  }
  mkdirSync(out, { recursive: true });
  const zip = join(out, plan.zipName);
  const entries = plan.entries.map((e) => ({ ...e, name: `${plan.top}/${e.name}` }));
  try {
    writeZip(zip, entries);
  } catch (e) {
    rmSync(zip, { force: true });
    throw e;
  }
  const buf = readFileSync(zip);
  const sha256 = createHash("sha256").update(buf).digest("hex");
  writeFileSync(`${zip}.sha256`, `${sha256}  ${plan.zipName}\n`);
  log(`${zip}: ${buf.length} bytes, sha256 ${sha256}`);
  return { zip, size: buf.length, sha256 };
}

function main(argv) {
  let list = false;
  let out = DEFAULT_OUT(ROOT);
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--list") list = true;
    else if (a === "--out") {
      const v = argv[++i];
      if (!v) throw new Error("--out needs a folder");
      out = resolve(v);
    } else throw new Error(`unknown argument ${a}`);
  }
  const version = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf8")).version;
  if (list) {
    const plan = portablePlan({ root: ROOT, version });
    for (const e of plan.entries) console.log(`${plan.top}/${e.name}`);
    for (const m of plan.missing) console.error(`not built yet: ${m}`);
    return;
  }
  makePortable({ root: ROOT, version, out });
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  try {
    main(process.argv.slice(2));
  } catch (e) {
    console.error(`make-portable: ${e.message}`);
    process.exit(1);
  }
}
