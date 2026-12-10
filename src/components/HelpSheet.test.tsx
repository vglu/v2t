import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import en from "../locales/en/help.json";
import ru from "../locales/ru/help.json";
import uk from "../locales/uk/help.json";
import de from "../locales/de/help.json";
import es from "../locales/es/help.json";
import fr from "../locales/fr/help.json";
import pl from "../locales/pl/help.json";
import pt from "../locales/pt/help.json";
import enShell from "../locales/en/shell.json";
import ruShell from "../locales/ru/shell.json";
import ukShell from "../locales/uk/shell.json";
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

describe("help statements", () => {
  const shell = { en: enShell, ru: ruShell, uk: ukShell };
  const cases = (["en", "ru", "uk"] as const).map((lang) => [lang, LANGUAGES[lang]] as const);

  it.each(cases)("names the FDD files as the code does: %s", (_, words) => {
    // brief_result::file_name and brief_input::free_stem
    for (const name of [".fdd.md", ".fdd.pdf", ".fdd.brief.json"]) {
      expect(words.brief.output).toContain(name);
    }
    expect(words.brief.output).not.toMatch(/(instead of|вместо|замість) \.brief/i);
  });

  it.each(cases)("says the webhook may also point at this computer: %s", (_, words) => {
    expect(words.guide.internet.item7).toMatch(
      /this computer|этот компьютер|цей комп/i,
    );
  });

  it.each(cases)("lists both subtitle files in one line: %s", (_, words) => {
    expect(words.guide.files.item2).toMatch(/\.srt\/\.vtt/);
  });

  it.each(cases)("starts the internet section with the default case: %s", (_, words) => {
    // A new install transcribes on this computer (`AppSettings::new_install` in
    // settings.rs: LocalWhisper); `defaultAppSettings` mirrors the 2.x serde default.
    expect(words.guide.internet.intro).toMatch(/this computer|этом компьютере|цьому комп/i);
    expect(words.guide.internet.item1).not.toMatch(
      /passed to the site|передаётся сайту|передается сайту|передається сайту/i,
    );
  });

  it.each(cases)("explains cookies once: %s", (_, words) => {
    const said = strings(words).filter(([, text]) => /cookies/i.test(text));
    expect(said.map(([key]) => key)).toEqual(["guide.youtube.reads"]);
  });

  it.each(cases)("repeats a summary with the button of the screen: %s", (lang, words) => {
    expect(words.guide.summary.wrong).toContain(shell[lang].summary.again);
  });

});

describe("what goes to the internet, all languages", () => {
  const ALL = { en, ru, uk, de, es, fr, pl, pt };
  const all = Object.entries(ALL);
  // A new install transcribes on this computer, so no language may say that by
  // default (or at the start) the sound goes to an online service.
  const BY_DEFAULT =
    /by default|изначально|по умолчанию|спочатку|за замовчуванням|standardmäßig|por defecto|par défaut|domyślnie|por padrão/i;
  const ONLINE = /online|онлайн|en línea|en ligne/i;
  const THIS_COMPUTER =
    /this computer|этом компьютере|цьому комп|diesem Computer|este ordenador|cet ordinateur|tym komputerze|neste computador/i;
  const marks = (text: string) => (text.match(/\{\{[^}]+\}\}|<\/?[a-z0-9]+>/gi) ?? []).sort();

  it.each(all)("does not say the sound goes online by default: %s", (_, words) => {
    for (const [, text] of strings(words.guide.internet)) {
      for (const sentence of text.split(/(?<=[.!?])\s+/)) {
        expect(BY_DEFAULT.test(sentence) && ONLINE.test(sentence), sentence).toBe(false);
      }
    }
    expect(words.guide.internet.intro).toMatch(THIS_COMPUTER);
  });

  it.each(all)("has the keys and the placeholders of English: %s", (_, words) => {
    const base = strings(en.guide.internet);
    const here = new Map(strings(words.guide.internet));
    expect([...here.keys()].sort()).toEqual(base.map(([key]) => key).sort());
    for (const [key, text] of base) {
      expect(marks(here.get(key) ?? ""), key).toEqual(marks(text));
    }
  });
});

describe("help layout", () => {
  const paragraphs = (id: string) =>
    [...document.querySelectorAll(`#help-${id} p`)].map((p) => p.textContent);

  it("opens the first section with the simple way", () => {
    render(<HelpSheet open onClose={vi.fn()} />);
    expect(paragraphs("text")[0]).toBe(en.guide.text.simple);
  });

  it("says whom the summary is for and leads to what is sent", async () => {
    const user = userEvent.setup();
    render(<HelpSheet open onClose={vi.fn()} />);
    expect(paragraphs("summary")[0]).toBe(en.guide.summary.audience);

    await user.click(screen.getByRole("link", { name: en.guide.summary.to_internet }));

    expect(document.activeElement).toBe(
      screen.getByRole("heading", { level: 3, name: en.guide.internet.title }),
    );
  });

  it("splits what goes online into the usual and the switched on", () => {
    render(<HelpSheet open onClose={vi.fn()} />);
    const lists = [...document.querySelectorAll("#help-internet ul")];
    expect(lists.map((list) => list.children.length)).toEqual([3, 4]);
  });

  it("puts the closed videos first and keeps two groups of limits and failures", () => {
    render(<HelpSheet open onClose={vi.fn()} />);
    expect(document.querySelector("#help-limits li")?.textContent).toBe(en.guide.limits.item6);
    const heads = (id: string) =>
      [...document.querySelectorAll(`#help-${id} h4`)].map((h) => h.textContent);
    expect(heads("limits").slice(0, 2)).toEqual([
      en.guide.limits.everyone_title,
      en.guide.limits.more_title,
    ]);
    expect(heads("trouble")).toEqual([
      en.guide.trouble.everyone_title,
      en.guide.trouble.more_title,
    ]);
    expect(document.querySelectorAll("#help-trouble h5")).toHaveLength(5);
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
