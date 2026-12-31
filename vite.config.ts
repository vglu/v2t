import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(async () => ({
  plugins: [react()],

  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },

  test: {
    environment: "jsdom",
    // Node 25+ has its own global `localStorage`, which hides the one of jsdom and
    // does not work without a file. Older releases do not know the option.
    execArgv: process.allowedNodeEnvironmentFlags.has("--no-experimental-webstorage")
      ? ["--no-experimental-webstorage"]
      : [],
    globals: true,
    setupFiles: ["./src/test/setup.ts"],
    include: ["src/**/*.{test,spec}.{ts,tsx}"],
    // Style tests read the style sheets as text; without this they arrive empty.
    css: { include: [/\?raw$/] },
    // Card 128: in unit tests the lazily loaded screens are imported statically.
    alias: [{ find: /^(\.\.?\/)+lazyScreens$/, replacement: "/src/test/eagerScreens.ts" }],
  },
}));
