// Card 118: licenses of the bundled components (node:test, no network, no dependencies).
// Run: npm run test:bundle
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { overlayResources, LICENSE_RESOURCES } from "./prepare-bundle.mjs";
import { parseCargoLock, parsePackageLock, thirdPartyMarkdown, THIRD_PARTY } from "./gen-third-party.mjs";
import { archiveArgs, archiveName, sha256File } from "./source-archive.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const json = (p) => JSON.parse(readFileSync(join(root, p), "utf8"));
const manifest = json("src-tauri/components.manifest.json");
const notices = json("licenses/notices.json");

/**
 * The only places where "unknown" is allowed, each with the reason. A new "unknown" breaks the test
 * until it is written here.
 */
const UNKNOWN_ALLOWED = [
  { name: "whisper-models", field: "version", why: "each model is pinned by its file and SHA-256 in the model catalog; there is no one version" },
  { name: "noto-sans", field: "version", why: "the version of the two .ttf files in src-tauri/assets/fonts was never recorded (research/28 §3)" },
];

function checkEntry(e) {
  for (const field of ["name", "version", "license", "license_file", "source_url"]) {
    assert.equal(typeof e[field], "string", `${e.name}: ${field} must be a string`);
    assert.ok(e[field].trim().length > 0, `${e.name}: ${field} is empty`);
    if (e[field] === "unknown") {
      assert.ok(
        UNKNOWN_ALLOWED.some((u) => u.name === e.name && u.field === field),
        `${e.name}: ${field} is "unknown" but not in UNKNOWN_ALLOWED`,
      );
    }
  }
  if (e.source_url !== "unknown") assert.match(e.source_url, /^https:\/\//, `${e.name}: source_url is https`);
  assert.ok(!e.license_file.includes(".."), `${e.name}: license_file stays inside the repository`);
  assert.ok(existsSync(join(root, e.license_file)), `${e.name}: ${e.license_file} does not exist`);
}

test("every component of the manifest has a license, a license file that exists, a source address and a version", () => {
  assert.ok(manifest.components.length >= 3);
  for (const c of manifest.components) checkEntry(c);
});

test("the licenses of the manifest are the ones of research/28 §3", () => {
  const by = Object.fromEntries(manifest.components.map((c) => [c.name, c.license]));
  assert.equal(by["yt-dlp"], "GPL-3.0-or-later");
  assert.equal(by.deno, "MIT");
  assert.equal(by.ffmpeg, "LGPL-2.1-or-later");
  assert.equal(by["whisper-cli"], "MIT");
  assert.equal(by["whisper-cli-vulkan"], "MIT AND (Apache-2.0 OR MIT)");
});

test("the ffmpeg pin is an LGPL build on a month-end autobuild tag (BtbN prunes the daily tags after ~2 weeks)", () => {
  const f = manifest.components.find((c) => c.name === "ffmpeg");
  const m = /\/releases\/download\/autobuild-(\d{4})-(\d{2})-(\d{2})-\d{2}-\d{2}\/([^/]+)$/.exec(f.url);
  assert.ok(m, `ffmpeg url is a dated autobuild asset: ${f.url}`);
  const [, y, mo, d, file] = m;
  assert.match(file, /-win64-lgpl-\d+\.\d+\.zip$/, "static LGPL build, never -gpl");
  assert.ok(!/-gpl/.test(file.replace("-lgpl", "")), "no GPL build");
  assert.ok(file.includes(f.version), "file name carries the manifest version");
  const lastDay = new Date(Date.UTC(Number(y), Number(mo), 0)).getUTCDate();
  assert.equal(Number(d), lastDay, "month-end tags are kept by the upstream; daily ones are deleted");
  const folder = file.replace(/\.zip$/, "");
  assert.deepEqual(f.files, [`${folder}/bin/ffmpeg.exe`, `${folder}/bin/ffprobe.exe`]);
  assert.equal(f.entry, `${folder}/bin/ffmpeg.exe`);
  assert.ok(f.source_url.endsWith(f.url.split("/")[7]), "source_url points at the same tag");
});

test("whisper.cpp carries the real MIT text of the build (LICENSES.txt of the archives), not a placeholder", () => {
  for (const file of ["licenses/whisper.cpp-MIT.txt", "licenses/whisper-cli-vulkan-LICENSES.txt"]) {
    const text = readFileSync(join(root, file), "utf8");
    assert.match(text, /Copyright \(c\) 2023-2026 The ggml authors/, file);
    assert.match(text, /Permission is hereby granted, free of charge/, file);
    assert.match(text, /96ec4d9823e9d0211944172da35f9f29134af990/, file);
    assert.doesNotMatch(text, /placeholder|TO BE ADDED/i, file);
  }
  const notice = notices.notices.find((n) => n.name === "whisper.cpp");
  assert.equal(notice.license_file, "licenses/whisper.cpp-MIT.txt");
  assert.match(notice.source_url, /96ec4d9823e9d0211944172da35f9f29134af990/);
});

test("what is bundled but not in the manifest (whisper.cpp, models, VAD, fonts) has the same fields", () => {
  const names = notices.notices.map((n) => n.name);
  for (const n of ["whisper.cpp", "whisper-models", "silero-vad", "noto-sans"]) assert.ok(names.includes(n), n);
  for (const n of notices.notices) checkEntry(n);
  const fonts = notices.notices.find((n) => n.name === "noto-sans");
  assert.equal(fonts.license, "OFL-1.1");
  assert.equal(fonts.license_file, "src-tauri/assets/fonts/OFL.txt");
});

test("every unknown allowed is still used (the list does not rot)", () => {
  const all = [...manifest.components, ...notices.notices];
  for (const u of UNKNOWN_ALLOWED) {
    assert.equal(all.find((e) => e.name === u.name)?.[u.field], "unknown", `${u.name}.${u.field} is no longer unknown`);
  }
});

test("both installer overlays carry the licenses folder and keep the font license", () => {
  const base = json("src-tauri/tauri.conf.json");
  const standard = json("src-tauri/tauri.bundle.conf.json");
  const lite = json("src-tauri/tauri.lite.conf.json");
  assert.deepEqual(LICENSE_RESOURCES, { "../licenses/": "licenses/" });
  for (const [label, conf] of [["standard", standard], ["lite", lite]]) {
    const r = conf.bundle.resources;
    assert.equal(typeof r, "object", `${label}: resources is an object (merge patch replaces the array)`);
    assert.equal(r["assets/fonts/OFL.txt"], "assets/fonts/OFL.txt", `${label}: OFL.txt stays`);
    assert.equal(r["../licenses/"], "licenses/", `${label}: licenses/ is bundled`);
    for (const b of base.bundle.resources) assert.equal(r[b], b, `${label}: base resource ${b} stays`);
  }
  assert.deepEqual(standard.bundle.resources, overlayResources(manifest, base.bundle.resources));
  assert.deepEqual(lite.bundle.resources, overlayResources({ components: [] }, base.bundle.resources));
});

test("the third-party list reads Cargo.lock and package-lock.json", () => {
  const crates = parseCargoLock(
    '[[package]]\nname = "serde"\nversion = "1.0.1"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n\n[[package]]\nname = "v2t"\nversion = "3.0.0"\n',
  );
  assert.deepEqual(crates, [
    { name: "serde", version: "1.0.1", source: "crates.io", license: "see crate" },
  ]);
  const npm = parsePackageLock({
    packages: {
      "": { name: "v2t" },
      "node_modules/react": { version: "19.0.0", license: "MIT" },
      "node_modules/@scope/x": { version: "1.0.0", dev: true },
    },
  });
  assert.deepEqual(npm, [
    { name: "@scope/x", version: "1.0.0", license: "unknown", dev: true },
    { name: "react", version: "19.0.0", license: "MIT", dev: false },
  ]);
  const md = thirdPartyMarkdown({ crates, npm });
  assert.match(md, /not reviewed by a lawyer/i);
  assert.match(md, /\| serde \| 1\.0\.1 \| crates\.io \| see crate \|/);
  assert.match(md, /\| react \| 19\.0\.0 \| MIT \|/);
});

test("licenses/THIRD-PARTY.md is generated from the lock files of the repository and up to date", () => {
  assert.equal(THIRD_PARTY, join(root, "licenses", "THIRD-PARTY.md"));
  const crates = parseCargoLock(readFileSync(join(root, "src-tauri/Cargo.lock"), "utf8"));
  const npm = parsePackageLock(json("package-lock.json"));
  assert.ok(crates.length > 50 && npm.length > 50);
  // A checkout with autocrlf turns the line ends into CRLF; the list itself is the same.
  assert.equal(readFileSync(THIRD_PARTY, "utf8").replace(/\r\n/g, "\n"), thirdPartyMarkdown({ crates, npm }), "run: node scripts/gen-third-party.mjs");
});

test("the source archive is git archive of a ref into a zip, named by version", () => {
  assert.equal(archiveName("3.0.0"), "v2t-3.0.0-sources.zip");
  const args = archiveArgs("HEAD", "out/v2t.zip");
  assert.deepEqual(args.slice(0, 4), ["archive", "--format=zip", "--output=out/v2t.zip", "HEAD"]);
  assert.ok(args.includes(":(exclude).scratch"), "notes of the agents stay out");
  const dir = mkdtempSync(join(tmpdir(), "v2t-src-"));
  writeFileSync(join(dir, "a.txt"), "abc");
  assert.equal(sha256File(join(dir, "a.txt")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
  const doc = readFileSync(join(root, "docs/release-sources.md"), "utf8");
  for (const w of ["yt-dlp", "ffmpeg", "whisper", "source-archive.mjs", "sha256"]) assert.ok(doc.includes(w), w);
});
