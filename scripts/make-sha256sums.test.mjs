// Card 123: tests of scripts/make-sha256sums.mjs (node:test, no network).
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { sha256sums, checkSums } from "./make-sha256sums.mjs";

const script = join(dirname(fileURLToPath(import.meta.url)), "make-sha256sums.mjs");
const sha = (b) => createHash("sha256").update(b).digest("hex");

function files() {
  const dir = mkdtempSync(join(tmpdir(), "v2t-sums-test-"));
  const put = { "v2t-3.0.0-standard-x64-setup.exe": "standard", "Видео в текст 3.0.0.zip": "кириллица и пробелы", "a b.dmg": "" };
  for (const [name, text] of Object.entries(put)) writeFileSync(join(dir, name), text);
  return { dir, put, paths: Object.keys(put).map((n) => join(dir, n)) };
}

test("card123: SHA256SUMS has one sha256sum line per file, sorted by name", async () => {
  const { put, paths } = files();
  const text = await sha256sums(paths);
  const lines = text.split("\n");
  assert.equal(lines.pop(), "", "ends with a newline");
  const names = Object.keys(put).sort();
  assert.deepEqual(lines, names.map((n) => `${sha(Buffer.from(put[n]))}  ${n}`));
});

test("card123: the written SHA256SUMS matches the files (Cyrillic and spaces), and a change is found", async () => {
  const { dir, paths } = files();
  const out = join(dir, "SHA256SUMS");
  const r = spawnSync(process.execPath, [script, "--out", out, ...paths], { encoding: "utf8" });
  assert.equal(r.status, 0, r.stderr);
  assert.deepEqual(await checkSums(out), []);
  writeFileSync(join(dir, "Видео в текст 3.0.0.zip"), "changed");
  assert.deepEqual(await checkSums(out), ["Видео в текст 3.0.0.zip"]);
  assert.match(readFileSync(out, "utf8"), /^[0-9a-f]{64} {2}a b\.dmg\n/);
});

test("card123: two files of one name or a name sha256sum would escape are refused", async () => {
  const { dir, paths } = files();
  await assert.rejects(sha256sums([paths[0], paths[0]]), /twice/);
  const odd = join(dir, "line\nbreak.txt");
  await assert.rejects(sha256sums([odd]), /cannot be written/);
});
