/** Screenshot harness (card 92). Separate from `playwright.config.ts`, so `npm run e2e` stays as it was. */
import { defineConfig, devices } from "@playwright/test";

const selftestOnly = process.env.SHOTS_SELFTEST === "1";

export default defineConfig({
  testDir: "./ui-shots",
  outputDir: "test-results/shots",
  fullyParallel: true,
  workers: 4,
  reporter: "list",
  timeout: 60_000,
  use: {
    ...devices["Desktop Chrome"],
    baseURL: "http://localhost:1420",
  },
  // The built app, never a dev server that happens to be running.
  webServer: selftestOnly
    ? undefined
    : {
        command: "npm run build && npx vite preview --host localhost --port 1420 --strictPort",
        url: "http://localhost:1420",
        reuseExistingServer: false,
        timeout: 180_000,
      },
});
