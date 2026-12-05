/**
 * The settings screen (card 102), built from the catalogue of card 82: the
 * simple fields, and the advanced ones behind one button. Every field is saved
 * at once (ADR 0002). The advanced groups are filled out by cards 103 and 104.
 */
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { serviceLabel } from "../../lib/addInput";
import { briefServiceReady, isLocalAddress } from "../../lib/briefService";
import type { FieldSaves, SettingsChange } from "../../lib/fieldSaves";
import { listWhisperModels } from "../../lib/invokeSafe";
import { isProbablyWindows } from "../../lib/platform";
import {
  SETTINGS_CATALOG,
  SETTINGS_GROUPS,
  type CatalogEntry,
  type SettingsGroup,
} from "../../lib/settingsCatalog";
import type { SettingKey } from "../../lib/settingsFocus";
import { SPEECH_LANGUAGE_OPTIONS } from "../../lib/speechLanguages";
import type { ApiServerSettings, AppSettings } from "../../types/settings";
import { SendConsents } from "../SendConsents";
import { ServiceSetup } from "../ServiceSetup";
import { YouTubeSignIn, type SignInFields } from "../YouTubeSignIn";
import {
  catalogWords,
  SaveState,
  SettingBox,
  SettingControlView,
  type Control,
  type Option,
} from "./SettingField";

/** A request to show one field; `turn` tells two requests for it apart. */
export type SettingFocus = { key: SettingKey; turn: number };

type Props = {
  settings: AppSettings;
  saves: FieldSaves;
  focus: SettingFocus | null;
  documentsPath: string | null;
  onBack: () => void;
  /** Downloads of components and models and the REST buttons live there still. */
  onOpenOld: () => void;
};

const UI_LANGUAGES: Option[] = [
  { value: "en", label: "English" },
  { value: "uk", label: "Українська" },
  { value: "ru", label: "Русский" },
  { value: "de", label: "Deutsch" },
  { value: "es", label: "Español" },
  { value: "fr", label: "Français" },
  { value: "pl", label: "Polski" },
  { value: "pt", label: "Português" },
];

/** Stored in milliseconds, shown and typed in seconds. */
const IN_SECONDS: ReadonlySet<SettingKey> = new Set(["downloadMinIntervalMs", "downloadJitterMs"]);
/** Empty means "none" in the file. */
const NULLABLE: ReadonlySet<SettingKey> = new Set([
  "outputDir",
  "ffmpegPath",
  "ytDlpPath",
  "ytDlpJsRuntimes",
  "language",
  "whisperCliPath",
  "whisperModelsDir",
  "diarizePythonPath",
  "diarizeScriptPath",
]);
const FOLDERS: ReadonlySet<SettingKey> = new Set(["whisperModelsDir"]);

const GROUP_ORDER: SettingsGroup[] = [
  "appearance",
  ...SETTINGS_GROUPS.filter((g) => g !== "appearance"),
];

/** The field a request lands on: the sign-in block holds the profile too. */
const landing = (key: SettingKey): SettingKey =>
  key === "cookiesProfile" ? "cookiesFromBrowser" : key;

const asNumber = (text: string | boolean) => Math.max(0, Math.floor(Number(text) || 0));
const asList = (text: string | boolean, by: RegExp) =>
  String(text)
    .split(by)
    .map((s) => s.trim())
    .filter(Boolean);

async function pickPath(directory: boolean): Promise<string | null> {
  const path = await openDialog({ directory, multiple: false });
  return typeof path === "string" && path ? path : null;
}

export function SettingsScreen({
  settings,
  saves,
  focus,
  documentsPath,
  onBack,
  onOpenOld,
}: Props) {
  const { t } = useTranslation("settings");
  const target = focus ? landing(focus.key) : null;
  const targetAdvanced = target !== null && SETTINGS_CATALOG[target].level === "advanced";
  const [advanced, setAdvanced] = useState(targetAdvanced);
  const [setup, setSetup] = useState(false);
  /** Redraws the list of consents after the service changed. */
  const [serviceTurn, setServiceTurn] = useState(0);
  const [models, setModels] = useState<string[]>([]);
  const root = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);

  useEffect(() => {
    if (targetAdvanced) setAdvanced(true);
  }, [focus, targetAdvanced]);

  // Bring the asked field into sight; without a request, start at the top.
  const arrived = useRef<number | null>(null);
  useEffect(() => {
    if (!focus || !target) {
      heading.current?.focus();
      return;
    }
    if (arrived.current === focus.turn) return;
    const box = root.current?.querySelector<HTMLElement>(`[data-setting="${target}"]`);
    if (!box) return;
    arrived.current = focus.turn;
    box.scrollIntoView?.({ block: "center" });
    box.querySelector<HTMLElement>("input, select, textarea, button")?.focus({ preventScroll: true });
  }, [focus, target, advanced]);

  useEffect(() => {
    if (!advanced) return;
    void listWhisperModels().then((list) => setModels(list?.map((m) => m.id) ?? []));
  }, [advanced]);

  const options = (key: SettingKey): Option[] | undefined => {
    const of = (pairs: Array<[string, string]>) => pairs.map(([value, label]) => ({ value, label }));
    switch (key) {
      case "language": {
        const list = SPEECH_LANGUAGE_OPTIONS.map((o) => ({
          value: o.value as string,
          label: t(`language_iso.options.${o.key}`),
        }));
        const own = settings.language;
        return own && !list.some((o) => o.value === own)
          ? [...list, { value: own, label: own }]
          : list;
      }
      case "uiLanguage":
        return [{ value: "auto", label: t("screen.auto_language") }, ...UI_LANGUAGES];
      case "uiTheme":
        return of([
          ["system", t("appearance.theme_system")],
          ["light", t("appearance.theme_light")],
          ["dark", t("appearance.theme_dark")],
        ]);
      case "uiSkin":
        return of([
          ["auto", t("appearance.skin_auto")],
          ["paper", t("appearance.skin_paper")],
          ["studio", t("appearance.skin_studio")],
        ]);
      case "downloadedAudioFormat":
        return of([
          ["original", t("audio_format.original")],
          ["m4a", t("audio_format.m4a")],
          ["mp3", t("audio_format.mp3")],
        ]);
      case "transcriptionMode":
        return of([
          ["httpApi", t("transcription.mode_options.http_api")],
          ["localWhisper", t("transcription.mode_options.local")],
          ["browserWhisper", t("transcription.mode_options.browser")],
        ]);
      case "whisperModel":
        return [...new Set([settings.whisperModel, ...models])].map((m) => ({ value: m, label: m }));
      case "whisperAcceleration":
        return of([
          ["auto", t("local_whisper.accel.auto")],
          ["cuda", t("local_whisper.accel.cuda")],
          ["vulkan", t("local_whisper.accel.vulkan")],
          ["cpu", t("local_whisper.accel.cpu")],
        ]);
      case "diarizeFailPolicy":
        return of([
          ["keepTranscript", t("output.diarize_fail_keep")],
          ["failJob", t("output.diarize_fail_job")],
        ]);
      case "visionMode":
        return of([
          ["disabled", t("vision.mode_disabled")],
          ["gemini", t("vision.mode_gemini")],
        ]);
      case "geminiModel":
        return [
          ...new Set(["gemini-2.5-flash", "gemini-2.5-flash-lite", settings.geminiModel]),
        ].map((m) => ({ value: m, label: m }));
      case "briefDocMode":
        return of([
          ["brief", t("brief.mode_brief")],
          ["fdd", t("brief.mode_fdd")],
        ]);
      case "briefFailPolicy":
        return of([
          ["keepTranscript", t("brief.fail_keep")],
          ["failJob", t("brief.fail_job")],
        ]);
      case "briefModelProfile":
        return of([
          ["fast", t("brief.profile_fast")],
          ["accurate", t("brief.profile_accurate")],
        ]);
      default:
        return undefined;
    }
  };

  /** The control of a field that is one value, as the catalogue describes it. */
  const generic = (entry: CatalogEntry): Control => {
    const key = entry.key;
    const value = settings[key];
    const list = key === "subtitlePriorityLangs";
    const secret = entry.control === "secret";
    const change = (entered: string | boolean): SettingsChange => {
      let next: unknown = entered;
      if (entry.control === "number") {
        next = asNumber(entered) * (IN_SECONDS.has(key) ? 1000 : 1);
      } else if (list) next = asList(entered, /[,\s]+/);
      else if (NULLABLE.has(key) && !String(entered).trim()) next = null;
      return () => ({ [key]: next }) as Partial<AppSettings>;
    };
    return {
      id: key,
      kind: entry.control,
      ...catalogWords(t, entry),
      stored:
        entry.control === "toggle"
          ? Boolean(value)
          : IN_SECONDS.has(key)
            ? String(Number(value) / 1000)
            : list
              ? (value as string[]).join(", ")
              : key === "briefPartChars" && !value
                ? ""
                : String(value ?? ""),
      change,
      options: options(key),
      pick: entry.control === "path" ? () => pickPath(FOLDERS.has(key)) : undefined,
      hasSecret: secret && Boolean(value),
    };
  };

  /** The parts of the REST server: each is written into the object as it is now. */
  const restControls = (): Control[] => {
    const api = settings.apiServer;
    return Object.entries(SETTINGS_CATALOG.apiServer.parts!)
      .filter(([, part]) => part.visible(settings))
      .map(([name, part]) => {
        const key = name as keyof ApiServerSettings;
        const value = api[key];
        const lines = Array.isArray(value) || key === "allowedFolders" || key === "webhookAllowedHosts";
        const secret = part.control === "secret";
        return {
          id: `apiServer.${key}`,
          kind: part.control,
          ...catalogWords(t, part),
          stored:
            part.control === "toggle"
              ? Boolean(value)
              : Array.isArray(value)
                ? value.join("\n")
                : String(value ?? ""),
          lines,
          hasSecret: secret && Boolean(value),
          change: (entered) => (fresh) => ({
            apiServer: {
              ...fresh.apiServer,
              [key]: lines
                ? asList(entered, /\n/)
                : part.control === "number"
                  ? Math.min(65535, asNumber(entered))
                  : entered,
            },
          }),
        };
      });
  };

  const box = (key: SettingKey, children: React.ReactNode) => (
    <SettingBox key={key} name={key} found={target === key}>
      {children}
    </SettingBox>
  );

  const outputDir = () => {
    const entry = SETTINGS_CATALOG.outputDir;
    const words = catalogWords(t, entry);
    const draft = saves.drafts.outputDir as string | undefined;
    const path = draft ?? settings.outputDir ?? "";
    const take = (dir: string) =>
      void saves.save("outputDir", dir, () => ({ outputDir: dir }));
    return box(
      "outputDir",
      <div role="group" aria-label={words.label}>
        <p className="setting-label">{words.label}</p>
        <p className="setting-path">{path || t("screen.folder_none")}</p>
        <div className="setting-row">
          <button
            type="button"
            onClick={() => void pickPath(true).then((dir) => dir && take(dir))}
          >
            {t("screen.choose")}
          </button>
          <button
            type="button"
            disabled={!documentsPath}
            onClick={() => documentsPath && take(documentsPath)}
          >
            {t("screen.documents")}
          </button>
        </div>
        <p className="hint">{words.hint}</p>
        <SaveState
          status={saves.status.outputDir}
          unsaved={draft !== undefined}
          onRetry={() => draft !== undefined && take(draft)}
        />
      </div>,
    );
  };

  const signIn = () => {
    const draft = saves.drafts.cookiesFromBrowser as SignInFields | undefined;
    const shown = draft ?? settings;
    const take = (fields: SignInFields) =>
      void saves.save("cookiesFromBrowser", fields, () => ({ ...fields }));
    return box(
      "cookiesFromBrowser",
      <>
        {/* When it is needed and how to get a separate account (persona of card 81). */}
        <p className="hint">{t("screen.signin_when")}</p>
        <YouTubeSignIn settings={shown} onChange={take} onUseFirefox={take} />
        <p className="hint">{t("screen.signin_account")}</p>
        <SaveState
          status={saves.status.cookiesFromBrowser}
          unsaved={draft !== undefined}
          onRetry={() => draft && take(draft)}
        />
      </>,
    );
  };

  const service = () => {
    const words = catalogWords(t, SETTINGS_CATALOG.briefProvider);
    const draft = saves.drafts.briefProvider as Partial<AppSettings> | undefined;
    const take = (patch: Partial<AppSettings>) => {
      setServiceTurn((n) => n + 1);
      void saves.save("briefProvider", patch, () => patch);
    };
    const status = !briefServiceReady(settings)
      ? t("screen.service_none")
      : settings.briefProvider === "gemini"
        ? t("screen.service_gemini")
        : isLocalAddress(settings.briefBaseUrl)
          ? t("screen.service_local")
          : t("screen.service_own", { name: serviceLabel(settings.briefBaseUrl).name });
    return box(
      "briefProvider",
      <div role="group" aria-label={words.label}>
        <p className="setting-label">{words.label}</p>
        <p className="setting-path">{status}</p>
        <button type="button" onClick={() => setSetup(true)}>
          {t("screen.service_choose")}
        </button>
        <p className="hint">{words.hint}</p>
        <SaveState
          status={saves.status.briefProvider}
          unsaved={draft !== undefined}
          onRetry={() => draft && take(draft)}
        />
        <SendConsents key={serviceTurn} />
        {setup ? (
          <ServiceSetup
            settings={settings}
            onClose={() => setSetup(false)}
            onDone={(next) => {
              setSetup(false);
              // Only what the window changed.
              const patch = Object.fromEntries(
                Object.entries(next).filter(
                  ([key, value]) => settings[key as SettingKey] !== value,
                ),
              ) as Partial<AppSettings>;
              if (Object.keys(patch).length > 0) take(patch);
            }}
          />
        ) : null}
      </div>,
    );
  };

  const field = (entry: CatalogEntry) => {
    switch (entry.key) {
      case "outputDir":
        return outputDir();
      case "cookiesFromBrowser":
        return signIn();
      case "briefProvider":
        return service();
      case "apiServer":
        return box(
          "apiServer",
          restControls().map((control) => (
            <SettingControlView key={control.id} control={control} saves={saves} />
          )),
        );
      default:
        return box(entry.key, <SettingControlView control={generic(entry)} saves={saves} />);
    }
  };

  const shownAt = (level: "simple" | "advanced") =>
    Object.values(SETTINGS_CATALOG).filter(
      (entry) =>
        entry.level === level &&
        // The sign-in block holds the profile.
        entry.key !== "cookiesProfile" &&
        (entry.key !== "whisperAcceleration" || isProbablyWindows()) &&
        // A field asked for, or one still not saved, stays in sight.
        (entry.visible(settings) || entry.key === target || entry.key in saves.drafts),
    );

  const groups = (level: "simple" | "advanced") => {
    const entries = shownAt(level);
    return GROUP_ORDER.map((group) => {
      const own = entries.filter((e) => e.group === group);
      if (own.length === 0) return null;
      return (
        <section className="settings-group" key={group} aria-label={t(`screen.group.${group}`)}>
          <h3>{t(`screen.group.${group}`)}</h3>
          {own.map(field)}
          {level === "simple" && group === "result" ? (
            <>
              <p className="settings-fact">{t("screen.txt_always")}</p>
              <p className="settings-fact">{t("screen.temp_deleted")}</p>
            </>
          ) : null}
        </section>
      );
    });
  };

  return (
    <div className="settings-screen" data-testid="settings-screen" ref={root}>
      <header className="settings-head">
        <button type="button" data-testid="settings-back" onClick={onBack}>
          <span aria-hidden="true">← </span>
          {t("screen.back")}
        </button>
        <h2 ref={heading} tabIndex={-1}>
          {t("title")}
        </h2>
      </header>
      <div data-testid="settings-simple">{groups("simple")}</div>
      <button
        type="button"
        className="settings-more"
        data-testid="settings-advanced-toggle"
        aria-expanded={advanced}
        onClick={() => setAdvanced((was) => !was)}
      >
        {advanced ? t("screen.advanced_hide") : t("screen.advanced_show")}
      </button>
      {advanced ? (
        <div data-testid="settings-advanced">
          {groups("advanced")}
          <section className="settings-group">
            <button type="button" data-testid="settings-open-old" onClick={onOpenOld}>
              {t("screen.old_settings")}
            </button>
            <p className="hint">{t("screen.old_settings_hint")}</p>
          </section>
        </div>
      ) : null}
    </div>
  );
}
