// Card 123: tests of `prepare-bundle.mjs --download` (CI only). No network: fetch is replaced.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { downloadComponents } from "./prepare-bundle.mjs";

const script = join(dirname(fileURLToPath(import.meta.url)), "prepare-bundle.mjs");
const sha = (b) => createHash("sha256").update(b).digest("hex");
const good = Buffer.from("the real yt-dlp");

const manifest = (bytes, url = "https://example.invalid/dl/yt-dlp.exe", extra = {}) => ({
  components: [
    { name: "yt-dlp", version: "1", url, size: bytes.length, sha256: sha(bytes), archive: "file", files: ["yt-dlp.exe"], ...extra },
  ],
});

/** A fetch that serves `body` for every URL and records what was asked. */
function fakeFetch(body, status = 200) {
  const asked = [];
  const f = async (url) => {
    asked.push(String(url));
    return new Response(status === 200 ? body : "nope", { status });
  };
  f.asked = asked;
  return f;
}

const tmp = () => mkdtempSync(join(tmpdir(), "v2t-download-test-"));

test("card123: a download that matches size and SHA-256 is written to the cache", async () => {
  const to = tmp();
  const fetch = fakeFetch(good);
  const written = await downloadComponents({ manifest: manifest(good), to, fetchImpl: fetch, log: () => {} });
  assert.deepEqual(fetch.asked, ["https://example.invalid/dl/yt-dlp.exe"]);
  assert.deepEqual(written, ["yt-dlp.exe"]);
  assert.deepEqual(readFileSync(join(to, "yt-dlp.exe")), good);
});

test("card123: another file of the same size is refused by its SHA-256 and not written", async () => {
  const to = tmp();
  const evil = Buffer.from("the fake yt-dl!");
  assert.equal(evil.length, good.length);
  await assert.rejects(
    downloadComponents({ manifest: manifest(good), to, fetchImpl: fakeFetch(evil), log: () => {} }),
    /yt-dlp: SHA-256 .* the manifest says/,
  );
  assert.deepEqual(readdirSync(to), []);
});

test("card123: a download of another size is refused and not written", async () => {
  const to = tmp();
  await assert.rejects(
    downloadComponents({ manifest: manifest(good), to, fetchImpl: fakeFetch(Buffer.from("short")), log: () => {} }),
    /yt-dlp: size 5, the manifest says 15/,
  );
  assert.equal(existsSync(join(to, "yt-dlp.exe")), false);
});

test("card123: an HTTP error stops the download", async () => {
  await assert.rejects(
    downloadComponents({ manifest: manifest(good), to: tmp(), fetchImpl: fakeFetch(good, 404), log: () => {} }),
    /yt-dlp: HTTP 404/,
  );
});

test("card123: only https URLs are fetched", async () => {
  const fetch = fakeFetch(good);
  await assert.rejects(
    downloadComponents({ manifest: manifest(good, "http://example.invalid/yt-dlp.exe"), to: tmp(), fetchImpl: fetch, log: () => {} }),
    /yt-dlp: only https URLs are downloaded/,
  );
  assert.deepEqual(fetch.asked, []);
});

test("card123: --download is refused outside CI (no network on a developer machine)", () => {
  const env = { ...process.env };
  delete env.CI;
  const r = spawnSync(process.execPath, [script, "--download", "--from", tmp(), "--out", tmp()], { encoding: "utf8", env });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /--download is for CI only/);
});
