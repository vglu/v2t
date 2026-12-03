// npm run shots                      -> every screen
// npm run shots -- home queue        -> the named screens
// npm run shots -- --selftest        -> the harness tests itself
// SHOTS_DIR overrides the folder for pictures (default .scratch/screens).
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";

const args = process.argv.slice(2);
const selftest = args.includes("--selftest");
const screens = args.filter((a) => !a.startsWith("--"));
const cli = createRequire(import.meta.url).resolve("@playwright/test/cli");

const result = spawnSync(
  process.execPath,
  [cli, "test", "-c", "playwright.shots.config.ts", selftest ? "selftest" : "screens"],
  {
    stdio: "inherit",
    env: {
      ...process.env,
      SHOTS_SCREENS: screens.join(","),
      SHOTS_SELFTEST: selftest ? "1" : "",
    },
  },
);
process.exit(result.status ?? 1);
