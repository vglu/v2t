// Card 117: the build version comes from one place. tauri.conf.json is the source; package.json and
// src-tauri/Cargo.toml must say the same, or this test fails.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (p) => readFileSync(join(root, p), "utf8");

test("tauri.conf.json, package.json and Cargo.toml carry the same version", () => {
  const tauri = JSON.parse(read("src-tauri/tauri.conf.json")).version;
  const pkg = JSON.parse(read("package.json")).version;
  const pkgSection = read("src-tauri/Cargo.toml").split(/^\[/m).find((s) => s.startsWith("package]"));
  const cargo = pkgSection?.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
  assert.match(tauri, /^\d+\.\d+\.\d+/);
  assert.deepEqual({ pkg, cargo }, { pkg: tauri, cargo: tauri });
});

test("the installer overlay does not set its own version", () => {
  const overlay = JSON.parse(read("src-tauri/tauri.bundle.conf.json"));
  assert.equal(overlay.version, undefined);
});
