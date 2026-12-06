#!/usr/bin/env node
/**
 * Card 108: the responsive checks again with every English word 40% longer (pseudo-locale).
 * The words are lengthened inside the page by `ui-shots/responsive.spec.ts`; nothing reaches the build.
 * Usage: npm run check:responsive:pseudo
 */
import { spawnSync } from "node:child_process";

// Extra arguments (for example `-g "home--pseudo"`) replace the default `-g pseudo`.
const extra = process.argv.slice(2);
const args = ["playwright", "test", "-c", "playwright.shots.config.ts", "responsive", ...(extra.length ? extra : ["-g", "pseudo"])];
const run = spawnSync("npx", args, {
  stdio: "inherit",
  shell: process.platform === "win32",
  env: { ...process.env, V2T_PSEUDO: "1" },
});
process.exit(run.status ?? 1);
