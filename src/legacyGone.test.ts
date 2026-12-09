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

const modules = Object.keys({
  ...import.meta.glob("./components/*.tsx"),
  ...import.meta.glob("./lib/*.ts"),
}).map((path) => path.replace(/^.*\//, "").replace(/\.(tsx|ts)$/, ""));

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
