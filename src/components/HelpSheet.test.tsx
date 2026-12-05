import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import en from "../locales/en/help.json";
import ru from "../locales/ru/help.json";
import uk from "../locales/uk/help.json";
import { HELP_LINKS, HELP_SECTION_IDS } from "../lib/helpContent";
import {
  REMOVED_CONTROLS,
  SETTINGS_CATALOG,
} from "../lib/settingsCatalog";
import { defaultAppSettings, type AppSettings } from "../types/settings";
import { HelpSheet } from "./HelpSheet";

const LANGUAGES = { en, ru, uk };

/** Every string of a translation file with its key. */
function strings(node: unknown, at = ""): Array<[string, string]> {
  if (typeof node === "string") return [[at, node]];
  return Object.entries(node as Record<string, unknown>).flatMap(([key, value]) =>
    strings(value, at ? `${at}.${key}` : key),
  );
}

/** How a help text would speak of each removed control. */
const REMOVED_WORDS: Record<string, RegExp> = {
  deleteAudioAfter: /delete (the )?audio after|удалять (аудио|звук) после|видаляти (аудіо|звук) після/i,
  profileId: /profile|профил|профіл/i,
  geminiFreeTier: /free tier|бесплатн\S* тариф|безкоштовн\S* тариф/i,
  brokenLinksPath: /broken[ _]links path|путь [^.]*(битых|нерабочих)|шлях [^.]*(битих|неробочих)/i,
  logDownloadPercentToggle: /download %|(процент|відсот)\S* [^.]*(журнал)/i,
  jsRuntimeChips: /\bdeno\b|nodejs|\bnode\b/i,
};

/** Profiles of 2.x, the first-run wizard and words of the old queue. */
const GONE: RegExp[] = [
  /\b(Simple|Quality|Power)\b/,
  /Простой —|Качество —|Профи|Простий —|Якість —/,
  /wizard|мастер|майстер|setup guide|руководств|посібник/i,
  /Brief chip|чип|чіп|batch|пакет/i,
];

/** The one button that opens the guide, until card 110 removes it. */
const GUIDE_BUTTON = "open_setup";

describe("help words", () => {
  it("has a pattern for every removed control", () => {
    const removed = [
      ...Object.values(SETTINGS_CATALOG)
        .filter((entry) => entry.level === "removed")
        .map((entry) => entry.key as string),
      ...REMOVED_CONTROLS.map((control) => control.id),
    ];
    expect(Object.keys(REMOVED_WORDS).sort()).toEqual(removed.sort());
  });

  it.each(Object.entries(LANGUAGES))(
    "names no profile, wizard or removed control: %s",
    (_, words) => {
      const found = strings(words)
        .filter(([key]) => key !== GUIDE_BUTTON)
        .filter(([, text]) =>
          [...GONE, ...Object.values(REMOVED_WORDS)].some((re) => re.test(text)),
        );
      expect(found).toEqual([]);
    },
  );

  it("has the same keys in en, ru and uk", () => {
    const keys = (words: unknown) => strings(words).map(([key]) => key).sort();
    expect(keys(ru)).toEqual(keys(en));
    expect(keys(uk)).toEqual(keys(en));
  });
});

describe("help links", () => {
  const modes: AppSettings["transcriptionMode"][] = [
    "httpApi",
    "localWhisper",
    "browserWhisper",
  ];

  it("has links", () => {
    expect(HELP_LINKS.length).toBeGreaterThan(8);
  });

  it.each(HELP_LINKS)("points at a field that is on the screen: %s", (key) => {
    const entry = SETTINGS_CATALOG[key];
    expect(entry).toBeDefined();
    expect(["simple", "advanced"]).toContain(entry.level);
    expect(entry.labelKey).toBeDefined();
    for (const transcriptionMode of modes) {
      expect(entry.visible({ ...defaultAppSettings, transcriptionMode })).toBe(true);
    }
  });
});

describe("HelpSheet", () => {
  it("renders nothing when closed", () => {
    const { container } = render(<HelpSheet open={false} onClose={vi.fn()} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("shows every section with a heading and an entry in the contents", () => {
    render(<HelpSheet open onClose={vi.fn()} />);

    expect(screen.getByRole("heading", { level: 2, name: "Help" })).toBeVisible();
    expect(HELP_SECTION_IDS).toEqual([
      "text",
      "summary",
      "files",
      "internet",
      "youtube",
      "limits",
      "trouble",
    ]);
    for (const id of HELP_SECTION_IDS) {
      const link = screen.getByTestId(`help-nav-${id}`);
      expect(link).toHaveAttribute("href", `#help-${id}`);
      const section = document.getElementById(`help-${id}`);
      expect(section?.querySelector("h3")?.textContent).toBeTruthy();
    }
    expect(screen.getByRole("heading", { level: 3, name: "Get the text" })).toBeVisible();
    expect(screen.getByRole("heading", { level: 3, name: "Call summary" })).toBeVisible();
  });

  it("moves focus to the heading of the section chosen in the contents", async () => {
    const user = userEvent.setup();
    render(<HelpSheet open onClose={vi.fn()} />);

    await user.click(screen.getByTestId("help-nav-youtube"));

    expect(document.activeElement).toBe(
      screen.getByRole("heading", { level: 3, name: "YouTube sign-in" }),
    );
    expect(screen.getByTestId("help-nav-youtube")).toHaveAttribute("aria-current", "location");
  });

  it("takes focus on opening, closes on Escape and gives focus back", () => {
    const opener = document.createElement("button");
    document.body.appendChild(opener);
    opener.focus();
    const onClose = vi.fn();
    const { rerender } = render(<HelpSheet open onClose={onClose} />);

    expect(document.activeElement).toBe(screen.getByTestId("help-close"));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);

    rerender(<HelpSheet open={false} onClose={onClose} />);
    expect(document.activeElement).toBe(opener);
    opener.remove();
  });

  it("shows a button for every link and asks for that field", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    const onOpenSetting = vi.fn();
    render(<HelpSheet open onClose={onClose} onOpenSetting={onOpenSetting} />);

    const buttons = [...document.querySelectorAll<HTMLElement>("[data-help-setting]")];
    expect(new Set(buttons.map((b) => b.dataset.helpSetting))).toEqual(new Set(HELP_LINKS));
    expect(buttons[0].textContent).toMatch(/^Open in settings: /);

    await user.click(buttons[0]);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onOpenSetting).toHaveBeenCalledWith(buttons[0].dataset.helpSetting);
  });

  it("closes and opens preferences from the action bar", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    const onOpenPreferences = vi.fn();
    render(<HelpSheet open onClose={onClose} onOpenPreferences={onOpenPreferences} />);

    await user.click(screen.getByTestId("help-open-preferences"));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onOpenPreferences).toHaveBeenCalledTimes(1);
  });
});
