/**
 * Card 110: the old interface is gone and the new one is the only one. Each name
 * here is one the card lists (the old settings window, the setup wizard,
 * profiles, dead code of functions 171–174, the approved items 35 and 58).
 * The replacements are tested where they live (settings screen, queue, consent).
 */
import { describe, expect, it } from "vitest";
import help from "./components/HelpSheet.tsx?raw";
import queue from "./components/QueuePanel.tsx?raw";
import settingsScreen from "./components/shell/SettingsScreen.tsx?raw";
import app from "./App.tsx?raw";
import { REMOVED_KEYS } from "./locales/removedKeys";

const modules = Object.keys({
  ...import.meta.glob("./components/*.tsx"),
  ...import.meta.glob("./lib/*.ts"),
}).map((path) => path.replace(/^.*\//, "").replace(/\.(tsx|ts)$/, ""));

type Tree = { [key: string]: string | Tree };
const localeFiles = import.meta.glob<Tree>("./locales/*/{readiness,queue}.json", {
  eager: true,
  import: "default",
});
const wordsOf = (lang: string, file: string): Tree => localeFiles[`./locales/${lang}/${file}.json`];
const LANGS = ["en", "ru", "uk", "de", "es", "fr", "pl", "pt"];
/** The wizard (function 142) is gone, in every language that named it. */
const WIZARD =
  /setup guide|руководств|посібник|leitfaden|setup-anleitung|asistente de configuraci|gu[ií]a de configuraci|guide d.installation|guide de mise|przewodnik|instrukcji do konfiguracji/i;
const SETTINGS = /settings|настро|налаштув|einstellungen|ajustes|configura|paramètres|ustawieni/i;

describe("the texts no longer send a person to the removed wizard", () => {
  it.each(LANGS)("%s: readiness (folder, key) and the queue banner name Settings only", (lang) => {
    const readiness = wordsOf(lang, "readiness") as { checks?: Record<string, { hint_missing?: string }> } & Tree;
    const rows = Object.values(readiness).flatMap((v) => (typeof v === "object" ? Object.values(v) : []));
    const hints = rows.flatMap((row) =>
      typeof row === "object" && typeof row.hint_missing === "string" ? [row.hint_missing] : [],
    );
    expect(hints.length).toBeGreaterThan(3);
    for (const hint of hints) expect(hint).not.toMatch(WIZARD);
    const banner = ((wordsOf(lang, "queue").empty_hint as Tree).finish_setup_first as string);
    expect(banner).not.toMatch(WIZARD);
    expect(banner).toMatch(SETTINGS);
  });
});

const everyLocale = import.meta.glob<Tree>("./locales/*/*.json", { eager: true, import: "default" });
function flat(tree: Tree, prefix = "", out: string[] = []): string[] {
  for (const [key, value] of Object.entries(tree)) {
    const path = prefix ? `${prefix}.${key}` : key;
    if (typeof value === "string") out.push(path);
    else flat(value, path, out);
  }
  return out;
}
/** Keys of the removed windows: no language keeps them (card 110, round 2). */
const GONE_KEYS: Array<[namespace: string, key: RegExp]> = [
  ["settings", /^screen\.old_settings/],
  ["settings", /^rest\.(old_|msg_)/],
  ["help", /^open_setup$/],
  ["help", /profiles_title$|^overview\.(profile_(simple|quality|power)|note)$/],
  ["queue", /^log\.show_percents$/],
  ["queue", /^ocr_cost\./],
  ["common", /^header\.setup_guide_/],
  ["common", /^preferences\.(?!open$)/],
  ["common", /^context\./],
];

describe("the keys, styles and wrappers of the removed windows are gone", () => {
  it.each(LANGS)("%s: no key of the old settings window, wizard, profiles, price estimate", (lang) => {
    const left = Object.entries(everyLocale).flatMap(([file, tree]) => {
      const match = file.match(/^\.\/locales\/(\w+)\/(\w+)\.json$/);
      if (!match || match[1] !== lang) return [];
      return flat(tree)
        .filter((key) => GONE_KEYS.some(([ns, re]) => ns === match[2] && re.test(key)))
        .map((key) => `${match[2]}.${key}`);
    });
    expect(left).toEqual([]);
  });

  it("has no style of the wizard, the profile bar, the save bar of the old window", async () => {
    const css = (await import("./App.css?raw")).default;
    expect(css).not.toMatch(/\.onboarding-/);
    expect(css).not.toMatch(/\.preferences-(profile|depth-tab|savebar|save-|close-confirm)/);
  });

  it("has no wrapper for a command only the old window called, and no unused type", async () => {
    const invoke = (await import("./lib/invokeSafe.ts?raw")).default;
    expect(invoke).not.toMatch(/installDeno|downloadMediaTools|downloadWhisperCli/);
    const types = (await import("./types/settings.ts?raw")).default;
    expect(types).not.toMatch(/CostEstimate|DownloadedMediaTools|DownloadedWhisperCli|InstalledDeno/);
    const prefs = (await import("./types/preferences.ts?raw")).default;
    expect(prefs).not.toContain("PrefsDepth");
  });
});

describe("card 109: dead texts are gone from every language", () => {
  it("lists a few hundred keys, so the check below is not empty", () => {
    expect(REMOVED_KEYS.length).toBeGreaterThan(150);
  });

  it.each(LANGS)("%s: holds none of the keys no screen reads", (lang) => {
    const held = new Set<string>();
    for (const [file, tree] of Object.entries(everyLocale)) {
      const match = file.match(/^\.\/locales\/(\w+)\/(\w+)\.json$/);
      if (!match || match[1] !== lang) continue;
      for (const key of flat(tree)) held.add(`${match[2]}.${key}`);
    }
    expect(REMOVED_KEYS.filter((key) => held.has(key))).toEqual([]);
  });
});

describe("the old interface is gone", () => {
  it.each([
    "SettingsPanel",
    "PreferencesSheet",
    "OnboardingWizard",
    "onboardingSteps",
    "profiles",
    "WorkbenchContext",
    "DependencyBar",
    "outputTemplate",
  ])("has no module %s", (name) => {
    expect(modules).not.toContain(name);
  });

  it("has no way into the old window, the wizard or a profile", () => {
    expect(settingsScreen).not.toContain("settings-open-old");
    expect(help).not.toContain("onOpenSetup");
    expect(app).not.toMatch(/PreferencesSheet|OnboardingWizard|wizardOpen|prefsOpen/);
    expect(queue).not.toContain("reconcileProfileId");
  });

  it("has no price estimate, percent switch or dead helper in the queue (35, 58, 173)", () => {
    expect(queue).not.toContain("ocr-cost-badge");
    expect(queue).not.toContain("estimateOcrBatch");
    expect(queue).not.toContain("show_percents");
    expect(queue).not.toContain("stripPlaylistParams");
  });
});
