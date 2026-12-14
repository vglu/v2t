/** Card 146: the start-up chunk carries only the English of the first screen. */
import { beforeAll, describe, expect, it, vi } from "vitest";

// i18next adds what it loads to the very object it was given, and the test
// setup loads everything: a copy of the module shows what the app starts with.
let fresh: typeof import("../resources");
beforeAll(async () => {
  vi.resetModules();
  fresh = await import("../resources");
});

describe("the catalogs in the start-up chunk", () => {
  it("leave the settings to the chunk of their screen", async () => {
    const { LAZY_NAMESPACES, loadCatalog, resources } = fresh;
    expect(LAZY_NAMESPACES).toContain("settings");
    expect(Object.keys(resources.en)).not.toContain("settings");
    expect(await loadCatalog("en", "settings")).toHaveProperty("title");
  });

  it("still have what the readiness line says before the settings were opened", () => {
    const readiness = fresh.resources.en.readiness as Record<string, unknown>;
    expect(readiness).toHaveProperty("go_to_field");
    expect(readiness).toHaveProperty("go_to_components");
    expect(readiness).toHaveProperty(["component_name", "ffmpeg"]);
    expect(readiness).toHaveProperty(["component_name", "model"]);
  });
});
