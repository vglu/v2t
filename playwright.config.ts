import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
  testDir: "./e2e",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: 1,
  reporter: "list",
  use: {
    baseURL: "http://localhost:1420",
    trace: "on-first-retry",
    ...devices["Desktop Chrome"],
  },
  webServer: {
    // Run against the production build: the Vite dev server serves hundreds of unbundled
    // modules (every locale JSON separately) and the first page load took ~30 s, which sat
    // exactly on the 30 s test timeout and made the first test flaky.
    command: "npm run build && npx vite preview --host localhost --port 1420 --strictPort",
    url: "http://localhost:1420",
    reuseExistingServer: !process.env.CI,
    timeout: 180_000,
  },
});
