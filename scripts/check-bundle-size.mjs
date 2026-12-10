#!/usr/bin/env node
/**
 * Card 128: the entry JS chunk loaded by dist/index.html must stay under a limit.
 * Run after `npm run build`:  node scripts/check-bundle-size.mjs [--dist=dist] [--max-kb=500]
 * kB = 1000 bytes, as Vite prints them. Exit 1 when over the limit or when dist is missing.
 */
import { readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

function arg(name, fallback) {
  const hit = process.argv.find((a) => a.startsWith(`--${name}=`));
  return hit ? hit.slice(name.length + 3) : fallback;
}

export function entryScripts(html) {
  return [...html.matchAll(/<script[^>]*type="module"[^>]*src="([^"]+\.js)"/g)].map((m) => m[1]);
}

export function checkBundle(dist, maxKb) {
  const html = readFileSync(join(dist, "index.html"), "utf8");
  const entries = entryScripts(html);
  if (entries.length === 0) throw new Error("no module <script src> in dist/index.html");
  return entries.map((src) => {
    const bytes = statSync(join(dist, src.replace(/^\//, ""))).size;
    return { src, bytes, kb: bytes / 1000, ok: bytes < maxKb * 1000 };
  });
}

const isMain = !!process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const dist = resolve(arg("dist", "dist"));
  const maxKb = Number(arg("max-kb", "500"));
  try {
    const rows = checkBundle(dist, maxKb);
    for (const r of rows) {
      console.log(`${r.ok ? "ok  " : "FAIL"} ${r.src}: ${r.kb.toFixed(2)} kB (limit ${maxKb} kB)`);
    }
    process.exit(rows.every((r) => r.ok) ? 0 : 1);
  } catch (error) {
    console.error(`FAIL ${error instanceof Error ? error.message : String(error)} (run npm run build first)`);
    process.exit(1);
  }
}
