// Card 120: tests of scripts/make-portable.mjs (node:test, no network, no dependencies, no build).
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, readdirSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { readZip, extract } from "./prepare-bundle.mjs";
import {
  PORTABLE_MARKER,
  checkNames,
  portablePlan,
  readmeText,
  writeZip,
  makePortable,
} from "./make-portable.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const version = JSON.parse(readFileSync(join(root, "package.json"), "utf8")).version;
const overlay = JSON.parse(readFileSync(join(root, "src-tauri/tauri.bundle.conf.json"), "utf8")).bundle.resources;

test("the marker name is fixed (same as PORTABLE_MARKER in portable.rs)", () => {
  assert.equal(PORTABLE_MARKER, "portable.txt");
  const rs = readFileSync(join(root, "src-tauri/src/portable.rs"), "utf8");
  assert.match(rs, /pub const PORTABLE_MARKER: &str = "portable\.txt";/);
});

test("--list prints the content without reading or writing build files", () => {
  const out = mkdtempSync(join(tmpdir(), "v2t-portable-list-"));
  const r = spawnSync(process.execPath, [join(root, "scripts/make-portable.mjs"), "--list", "--out", out], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  const lines = r.stdout.trim().split(/\r?\n/);
  const top = `v2t-${version}`;
  for (const name of ["v2t.exe", "portable.txt", "README.txt", "yt-dlp.exe", "deno.exe", "ffmpeg.exe", "ffprobe.exe", "assets/fonts/OFL.txt", "licenses/THIRD-PARTY.md"]) {
    assert.ok(lines.includes(`${top}/${name}`), `${name} missing from:\n${r.stdout}`);
  }
  assert.deepEqual(readdirSync(out), [], "--list wrote files");
});

test("the ZIP holds every file target of the Standard overlay at the same place", () => {
  const plan = portablePlan({ root, version });
  const names = plan.entries.map((e) => e.name);
  for (const target of Object.values(overlay)) {
    if (target.endsWith("/")) assert.ok(names.some((n) => n.startsWith(target)), `${target} is empty`);
    else assert.ok(names.includes(target), `${target} missing`);
  }
  assert.equal(plan.zipName, `v2t-${version}-portable-x64.zip`);
  assert.equal(plan.top, `v2t-${version}`);
});

test("unsafe or clashing names are refused", () => {
  for (const bad of ["../x.txt", "/abs.txt", "C:/x.txt", "a/con.txt", "a/b./c", "a\\..\\b", ""]) {
    assert.throws(() => checkNames([bad]), undefined, JSON.stringify(bad));
  }
  assert.throws(() => checkNames(["README.txt", "readme.TXT"]), /twice/);
  assert.doesNotThrow(() => checkNames(["Мои файлы/лицензия.txt", "v2t.exe"]));
});

test("the zip writer keeps Cyrillic names (UTF-8 flag) and the bytes", () => {
  const dir = mkdtempSync(join(tmpdir(), "v2t-portable-zip-"));
  const src = join(dir, "в файле.bin");
  const big = Buffer.alloc(200_000, 7);
  writeFileSync(src, big);
  const zip = join(dir, "out.zip");
  writeZip(zip, [
    { name: "Мои программы v2t/readme.txt", data: Buffer.from("привет") },
    { name: "Мои программы v2t/big.bin", source: src },
  ]);
  const buf = readFileSync(zip);
  const entries = readZip(buf, "test");
  const a = entries.get("Мои программы v2t/readme.txt");
  assert.ok(a, [...entries.keys()].join(", "));
  assert.ok(a.flags & 0x800, "UTF-8 flag");
  assert.equal(extract(buf, a, "test", "readme").toString("utf8"), "привет");
  assert.ok(extract(buf, entries.get("Мои программы v2t/big.bin"), "test", "big").equals(big));
});

test("README says where data is, how to remove, and that WebView2 is needed", () => {
  const t = readmeText(version);
  for (const s of ["WebView2", "%APPDATA%\\com.v2t.app", "portable.txt", "Credential Manager", "Диспетчер учётных данных", version]) {
    assert.ok(t.includes(s), `README lacks ${s}`);
  }
});

test("a missing release exe stops before any zip is written", () => {
  const fake = mkdtempSync(join(tmpdir(), "v2t-portable-root-"));
  mkdirSync(join(fake, "src-tauri"), { recursive: true });
  const out = join(fake, "out");
  assert.throws(() => makePortable({ root: fake, version, out, overlay, log: () => {} }), /v2t\.exe/);
  assert.equal(existsSync(out) && readdirSync(out).length > 0, false);
});
