// Card 117: tests of scripts/prepare-bundle.mjs (node:test, no network, no dependencies).
// Run: node --test scripts/prepare-bundle.test.mjs scripts/version-sync.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync, readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";
import {
  WHISPER_PENDING,
  safeRelPath,
  expectedList,
  overlayResources,
  prepareBundle,
  standardComponents,
} from "./prepare-bundle.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const realManifest = JSON.parse(readFileSync(join(root, "src-tauri/components.manifest.json"), "utf8"));
const sha = (b) => createHash("sha256").update(b).digest("hex");

/** A zip with deflated members (enough of the format for the reader). */
function zip(members) {
  const locals = [];
  const centrals = [];
  let offset = 0;
  for (const [name, text] of Object.entries(members)) {
    const data = Buffer.from(text);
    const packed = zlib.deflateRawSync(data);
    const nameBuf = Buffer.from(name);
    const crc = zlib.crc32(data);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(8, 8);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(packed.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(8, 10);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(packed.length, 20);
    central.writeUInt32LE(data.length, 24);
    central.writeUInt16LE(nameBuf.length, 28);
    central.writeUInt32LE(offset, 42);
    locals.push(local, nameBuf, packed);
    centrals.push(central, nameBuf);
    offset += local.length + nameBuf.length + packed.length;
  }
  const cd = Buffer.concat(centrals);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(centrals.length / 2, 8);
  end.writeUInt16LE(centrals.length / 2, 10);
  end.writeUInt32LE(cd.length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, cd, end]);
}

function entry(name, archive, bytes, files, extra = {}) {
  return {
    name,
    version: "1.0.0",
    url: `https://example.invalid/${name}.${archive === "zip" ? "zip" : "exe"}`,
    size: bytes.length,
    sha256: sha(bytes),
    archive,
    files,
    entry: files[0],
    probe_args: ["--version"],
    ...extra,
  };
}

function dirs() {
  const base = mkdtempSync(join(tmpdir(), "v2t-bundle-test-"));
  return { base, from: join(base, "cache"), out: join(base, "staging") };
}

function setup(entries, put) {
  const d = dirs();
  for (const [file, bytes] of Object.entries(put)) {
    writeFileSync(join(mkdirp(d.from), file), bytes);
  }
  return { ...d, manifest: { schema_version: 1, components: entries } };
}

function mkdirp(p) {
  mkdirSync(p, { recursive: true });
  return p;
}

test("safeRelPath refuses every escape the Rust check refuses", () => {
  for (const bad of ["../x.exe", "a/../b.exe", "/abs.exe", "\\abs.exe", "C:/x.exe", "c:x.exe", "a:b",
    "\\\\server\\share\\x.exe", "CON", "bin/nul.txt", "COM1.exe", "LPT\u00b9", "conin$", "x.", "x ", "a//b", ""]) {
    assert.equal(safeRelPath(bad), null, bad);
  }
  assert.equal(safeRelPath("pkg\\bin\\ffmpeg.exe"), "pkg/bin/ffmpeg.exe");
  assert.equal(safeRelPath("deno.exe"), "deno.exe");
});

test("--list prints the expected files of the real manifest with whisper-cli, without files on disk", () => {
  const r = spawnSync(process.execPath, [join(root, "scripts/prepare-bundle.mjs"), "--list"], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  for (const f of ["yt-dlp/yt-dlp.exe", "deno/deno.exe", "ffmpeg/ffmpeg.exe", "ffmpeg/ffprobe.exe", "whisper-cli/whisper-cli.exe"]) {
    assert.match(r.stdout, new RegExp(`^${f.replace(/[.]/g, "\\.")}$`, "m"), f);
  }
  assert.ok(!(r.stdout + r.stderr).includes(WHISPER_PENDING), "whisper-cli is in the manifest now");
  assert.ok(!r.stdout.includes("vulkan"), "the Vulkan build is downloaded on request");
});

test("expectedList names one staged file per manifest file, by component", () => {
  assert.deepEqual(expectedList(realManifest).files, [
    "yt-dlp/yt-dlp.exe",
    "deno/deno.exe",
    "ffmpeg/ffmpeg.exe",
    "ffmpeg/ffprobe.exe",
    "whisper-cli/whisper-cli.exe",
  ]);
  assert.deepEqual(expectedList(realManifest).pending, []);
});

test("the Standard installer takes Windows x64 entries only, and none marked bundle: false", () => {
  const exe = Buffer.from("cpu");
  const entries = [
    entry("whisper-cli", "file", exe, ["whisper-cli.exe"], { platform: "windows-x64" }),
    entry("whisper-cli-vulkan", "file", Buffer.from("vk"), ["whisper-cli.exe"], { platform: "windows-x64", bundle: false }),
    entry("whisper-cli", "file", Buffer.from("mac"), ["whisper-cli"], { platform: "macos-arm64" }),
    entry("tool", "file", Buffer.from("t"), ["tool.exe"]),
  ];
  const s = setup(entries, { "whisper-cli.exe": exe, "tool.exe": Buffer.from("t") });
  assert.deepEqual(standardComponents(s.manifest).map((e) => e.name), ["whisper-cli", "tool"]);
  const written = prepareBundle({ manifest: s.manifest, from: s.from, out: s.out, log: () => {} });
  assert.deepEqual(written, ["whisper-cli/whisper-cli.exe", "tool/tool.exe"]);
  assert.equal(readFileSync(join(s.out, "whisper-cli/whisper-cli.exe"), "utf8"), "cpu");
  assert.deepEqual(JSON.parse(readFileSync(join(s.out, "PENDING.json"), "utf8")), { pending: [] });
});

test("the real Standard installer holds the processor whisper-cli of the release, pinned", () => {
  const w = standardComponents(realManifest).find((e) => e.name === "whisper-cli");
  assert.equal(w.platform, "windows-x64");
  assert.equal(w.url, "https://github.com/vglu/v2t/releases/download/whisper-cli-v1.9.6/whisper-cli-v1.9.6-windows-x64-cpu.zip");
  assert.equal(w.sha256, "3e3a3b8fc28f41bc7e7f4d4b1244709dd16ef1329f85e352c0a4a33a6639addc");
  assert.equal(w.size, 1121350);
  assert.ok(!standardComponents(realManifest).some((e) => e.name === "whisper-cli-vulkan"));
  for (const e of realManifest.components) {
    assert.equal(new URL(e.url).protocol, "https:", e.name);
    assert.equal(new URL(e.url).host, "github.com", e.name);
    assert.match(e.sha256, /^[0-9a-f]{64}$/, e.name);
  }
});

test("the installer overlay takes exactly the staged files and puts them beside the program", () => {
  const conf = JSON.parse(readFileSync(join(root, "src-tauri/tauri.bundle.conf.json"), "utf8"));
  const base = JSON.parse(readFileSync(join(root, "src-tauri/tauri.conf.json"), "utf8"));
  // A merge patch replaces the array: the resources of the base config must be kept by the overlay.
  assert.deepEqual(conf.bundle.resources, overlayResources(realManifest, base.bundle.resources));
  assert.equal(conf.bundle.resources["assets/fonts/OFL.txt"], "assets/fonts/OFL.txt");
  assert.equal(conf.bundle.windows.nsis.installMode, "currentUser");
  assert.equal(conf.bundle.windows.webviewInstallMode.type, "downloadBootstrapper");
  assert.equal(conf.identifier, undefined, "the overlay must not change identifier");
  assert.ok(!("signCommand" in (conf.bundle.windows ?? {})) && !conf.bundle.windows.certificateThumbprint);
  assert.equal(base.identifier, "com.v2t.app");
  const hooks = readFileSync(join(root, "src-tauri", conf.bundle.windows.nsis.installerHooks), "utf8");
  const text = hooks.match(/^LangString deleteAppData 1033 "([^"]+)"/m)?.[1] ?? "";
  assert.match(text, /settings/i, "the delete-data checkbox names the settings");
  assert.match(text, /models/i, "the delete-data checkbox names the models");
  assert.ok(!JSON.stringify(base.bundle.resources).includes("bundle-staging"), "dev builds must not need the bundle");
});

test("a plain file with the right size and sum is staged", () => {
  const bytes = Buffer.from("tool binary");
  const s = setup([entry("tool", "file", bytes, ["tool.exe"])], { "tool.exe": bytes });
  const written = prepareBundle({ manifest: s.manifest, from: s.from, out: s.out, log: () => {} });
  assert.deepEqual(written, ["tool/tool.exe"]);
  assert.equal(readFileSync(join(s.out, "tool/tool.exe"), "utf8"), "tool binary");
});

test("a wrong SHA-256 is an error that names the component, and nothing is staged", () => {
  const bytes = Buffer.from("tool binary");
  const s = setup([entry("tool", "file", bytes, ["tool.exe"])], { "tool.exe": Buffer.from("tool binarX") });
  assert.throws(() => prepareBundle({ manifest: s.manifest, from: s.from, out: s.out, log: () => {} }), /tool: SHA-256/);
  assert.ok(!existsSync(join(s.out, "tool")));
});

test("a wrong size is an error that names the component", () => {
  const bytes = Buffer.from("tool binary");
  const s = setup([entry("tool", "file", bytes, ["tool.exe"])], { "tool.exe": Buffer.from("tool binary!") });
  assert.throws(() => prepareBundle({ manifest: s.manifest, from: s.from, out: s.out, log: () => {} }), /tool: size/);
});

test("a missing archive is an error that names the component and the file looked for", () => {
  const bytes = Buffer.from("tool binary");
  const s = setup([entry("tool", "file", bytes, ["tool.exe"])], {});
  assert.throws(() => prepareBundle({ manifest: s.manifest, from: s.from, out: s.out, log: () => {} }), /tool: .*tool\.exe/);
});

test("a zip is unpacked only for the files of the manifest, flat under the component", () => {
  const z = zip({ "pkg/bin/ffmpeg.exe": "FF", "pkg/bin/ffprobe.exe": "FP", "pkg/doc/readme.txt": "R", "../evil.txt": "E" });
  const e = entry("ffmpeg", "zip", z, ["pkg/bin/ffmpeg.exe", "pkg/bin/ffprobe.exe"]);
  const s = setup([e], { "ffmpeg.zip": z });
  const written = prepareBundle({ manifest: s.manifest, from: s.from, out: s.out, log: () => {} });
  assert.deepEqual(written, ["ffmpeg/ffmpeg.exe", "ffmpeg/ffprobe.exe"]);
  assert.equal(readFileSync(join(s.out, "ffmpeg/ffprobe.exe"), "utf8"), "FP");
  assert.deepEqual(readdirSync(join(s.out, "ffmpeg")).sort(), ["ffmpeg.exe", "ffprobe.exe"]);
  assert.ok(!existsSync(join(s.base, "evil.txt")) && !existsSync(join(s.out, "evil.txt")));
});

test("an unsafe file name in the manifest is refused before anything is written", () => {
  for (const bad of ["../evil.exe", "C:/evil.exe", "/evil.exe", "pkg/../../evil.exe"]) {
    const z = zip({ [bad]: "E" });
    const s = setup([entry("evil", "zip", z, [bad])], { "evil.zip": z });
    assert.throws(() => prepareBundle({ manifest: s.manifest, from: s.from, out: s.out, log: () => {} }), /evil: unsafe/, bad);
    assert.ok(!existsSync(join(s.base, "evil.exe")) && !existsSync(s.out), bad);
  }
});

test("a file named in the manifest but missing from the zip is an error naming the component", () => {
  const z = zip({ "pkg/other.exe": "O" });
  const s = setup([entry("tool", "zip", z, ["pkg/tool.exe"])], { "tool.zip": z });
  assert.throws(() => prepareBundle({ manifest: s.manifest, from: s.from, out: s.out, log: () => {} }), /tool: .*pkg\/tool\.exe/);
});

test("a whisper-cli absent from the manifest is reported as pending, not an error", () => {
  const bytes = Buffer.from("x");
  const s = setup([entry("tool", "file", bytes, ["tool.exe"])], { "tool.exe": bytes });
  const lines = [];
  prepareBundle({ manifest: s.manifest, from: s.from, out: s.out, log: (l) => lines.push(l) });
  assert.ok(lines.includes(WHISPER_PENDING), lines.join("\n"));
  const pending = JSON.parse(readFileSync(join(s.out, "PENDING.json"), "utf8"));
  assert.deepEqual(pending, { pending: ["whisper-cli"] });
});
