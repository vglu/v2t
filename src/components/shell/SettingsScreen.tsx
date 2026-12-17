/**
 * The settings screen (card 102), built from the catalogue of card 82: the
 * simple fields, and the advanced ones behind one button. Every field is saved
 * at once (ADR 0002). The advanced groups fold (card 103); the REST server and
 * the log have blocks of their own (card 104).
 */
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { Fragment, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { serviceLabel } from "../../lib/addInput";
import { briefServiceReady, isLocalAddress } from "../../lib/briefService";
import type { FieldSaves, SettingsChange } from "../../lib/fieldSaves";
import { clampBrowserWhisperModel, isBrowserWhisperModelSafe } from "../../lib/browserWhisper";
import { detectGpu, listWhisperModels } from "../../lib/invokeSafe";
import { isProbablyWindows } from "../../lib/platform";
import {
  SETTINGS_CATALOG,
  SETTINGS_GROUPS,
  type CatalogEntry,
  type SettingsGroup,
} from "../../lib/settingsCatalog";
import type { SettingKey } from "../../lib/settingsFocus";
import { SPEECH_LANGUAGE_OPTIONS } from "../../lib/speechLanguages";
import type { AppSettings, GpuInfo, WhisperModelMeta } from "../../types/settings";
import { CloudServiceField } from "./CloudService";
import { ComponentsSection, type ComponentsProps } from "./ComponentsSection";
import { LicensesSection } from "./LicensesSection";
import { LogSettings } from "./LogSettings";
import { RecordsSection } from "./RecordsSection";
import { RestSettings, type RestServer } from "./RestSettings";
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
import { settingNotes } from "./settingNotes";

/** A request to show one field, or the section of components; `turn` tells two requests apart. */
export type SettingFocus = { key: SettingKey | "components"; turn: number };

type Props = {
  settings: AppSettings;
  saves: FieldSaves;
  focus: SettingFocus | null;
  documentsPath: string | null;
  onBack: () => void;
  rest: RestServer;
  /** The lines of the log of the main screen. */
  logLines: () => string[];
  /** Shows another field, from the reason beside this one. */
  onGo: (key: SettingFocus["key"]) => void;
  components: ComponentsProps;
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
]);
const FOLDERS: ReadonlySet<SettingKey> = new Set(["whisperModelsDir"]);

const FIRST_GROUPS: SettingsGroup[] = ["result", "summary", "appearance", "download"];
const GROUP_ORDER: SettingsGroup[] = [
  ...FIRST_GROUPS,
  ...SETTINGS_GROUPS.filter((g) => !FIRST_GROUPS.includes(g)),
];

/** The advanced level: what is needed more often is higher. */
const ADVANCED_GROUPS: SettingsGroup[] = [
  "recognition",
  "result",
  "summary",
  "download",
  "images",
  "developer",
];

/** The same inside a group; a field not named keeps its place after these. */
const FIELD_ORDER: SettingKey[] = [
  "transcriptionMode",
  "apiKey",
  "apiBaseUrl",
  "apiModel",
  "whisperModel",
  "whisperAcceleration",
  "whisperCliPath",
  "whisperModelsDir",
  "exportWebVtt",
  "keepDownloadedAudio",
  "downloadedAudioFormat",
  "keepRecordAudio",
  "keepDownloadedVideo",
  "keepMediaInfo",
  "keepSrt",
  "recursiveFolderScan",
  "filenameTemplate",
  "generateBrief",
  "briefDocMode",
  "geminiApiKey",
  "briefBaseUrl",
  "briefOpenaiModel",
  "briefApiKey",
  "briefModelProfile",
  "briefModel",
  "briefModelAccurate",
  "briefCropParticipantPanel",
  "briefFailPolicy",
  "briefPartChars",
  "useSubtitlesWhenAvailable",
  "subtitlePriorityLangs",
  "downloadMinIntervalMs",
  "downloadJitterMs",
  "ytDlpIgnoreConfig",
  "ytDlpJsRuntimes",
  "ytDlpPath",
  "ffmpegPath",
];
const place = (key: SettingKey) => {
  const at = FIELD_ORDER.indexOf(key);
  return at < 0 ? FIELD_ORDER.length : at;
};

/** Seconds a pause may be, as in the old window. */
const SECONDS_RANGE: Partial<Record<SettingKey, [number, number]>> = {
  downloadMinIntervalMs: [1, 300],
  downloadJitterMs: [0, 120],
};

/** A block of advanced fields that folds. How it starts is decided once, so a
 * save never folds the block under the person's hands. */
function FoldingGroup({
  title,
  startOpen,
  children,
}: {
  title: string;
  startOpen: boolean;
  children: React.ReactNode;
}) {
  const [open] = useState(startOpen);
  return (
    <section className="settings-group" aria-label={title}>
      <details open={open}>
        <summary>
          <h3>{title}</h3>
        </summary>
        {children}
      </details>
    </section>
  );
}

/** How long the head of the screen says "Saved". */
const SAVED_SHOWN_MS = 2000;

/** The field a request lands on: the sign-in block holds the profile too. */
const landing = (key: SettingFocus["key"]): SettingFocus["key"] =>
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
  onGo,
  rest,
  logLines,
  components,
}: Props) {
  const { t } = useTranslation("settings");
  const { t: tQueue } = useTranslation("queue");
  const target =focus ? landing(focus.key) : null;
  const targetAdvanced =
    target !== null &&
    (target === "components" || SETTINGS_CATALOG[target].level === "advanced");
  const [advanced, setAdvanced] = useState(targetAdvanced);
  const [setup, setSetup] = useState(false);
  /** Redraws the list of consents after the service changed. */
  const [serviceTurn, setServiceTurn] = useState(0);
  const [models, setModels] = useState<WhisperModelMeta[]>([]);
  const [openError, setOpenError] = useState<string | null>(null);

  // Writes made before the screen was opened are not announced.
  const announced = useRef(saves.written);
  const [justSaved, setJustSaved] = useState(false);
  useEffect(() => {
    if (saves.written === announced.current) return;
    announced.current = saves.written;
    setJustSaved(true);
    const timer = setTimeout(() => setJustSaved(false), SAVED_SHOWN_MS);
    return () => clearTimeout(timer);
  }, [saves.written]);

  /** The results folder, shown the way a finished text is shown in its folder. */
  async function openResults(path: string) {
    setOpenError(null);
    try {
      const { revealItemInDir } = await import("@tauri-apps/plugin-opener");
      await revealItemInDir(path);
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setOpenError(tQueue("error.open_folder", { message }));
    }
  }
  const root = useRef<HTMLDivElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);

  useEffect(() => {
    if (targetAdvanced) setAdvanced(true);
  }, [focus, targetAdvanced]);

  // Bring the asked field into sight; without a request, start at the top.
  const arrived = useRef<number | null>(null);
  // The heading takes the focus when the screen opens or the request changes,
  // not when the advanced level opens (card 131).
  const headed = useRef<SettingFocus | null | undefined>(undefined);
  useEffect(() => {
    if (!focus || !target) {
      if (headed.current === focus) return;
      headed.current = focus;
      heading.current?.focus();
      return;
    }
    headed.current = undefined;
    if (arrived.current === focus.turn) return;
    if (target === "components") {
      const title = root.current?.querySelector<HTMLElement>('[data-testid="settings-components"] h3');
      if (!title) return;
      arrived.current = focus.turn;
      title.parentElement?.scrollIntoView?.({ block: "start" });
      title.focus({ preventScroll: true });
      return;
    }
    const box =root.current?.querySelector<HTMLElement>(`[data-setting="${target}"]`);
    if (!box) return;
    arrived.current = focus.turn;
    const folded = box.closest("details");
    if (folded) folded.open = true;
    // The whole block from its top where the field then still fits, so no field
    // above it is cut in half under the sticky heading. The margins are in the style.
    const block = box.closest<HTMLElement>(".settings-group");
    const room = Math.min(root.current!.clientHeight, window.innerHeight) - 54;
    const fits =
      block !== null &&
      box.getBoundingClientRect().bottom - block.getBoundingClientRect().top <= room;
    (fits ? block : box).scrollIntoView?.({ block: "start" });
    box.querySelector<HTMLElement>("input, select, textarea, button")?.focus({ preventScroll: true });
  }, [focus, target, advanced]);

  useEffect(() => {
    if (!advanced) return;
    void listWhisperModels().then((list) => setModels(list ?? []));
  }, [advanced]);

  // The video card the app found, said beside "Acceleration" (function 99).
  const [gpu, setGpu] = useState<GpuInfo | null>(null);
  useEffect(() => {
    if (!advanced || !isProbablyWindows()) return;
    let alive = true;
    void detectGpu().then((found) => alive && setGpu(found));
    return () => {
      alive = false;
    };
  }, [advanced]);

  const gpuNote = (): string | null => {
    if (!gpu) return null;
    if (gpu.kind === "none") return t("screen.gpu.none");
    const name = gpu.names.join(", ") || t("screen.gpu.unknown");
    return t(gpu.kind === "nvidia" ? "screen.gpu.nvidia" : "screen.gpu.other", { name });
  };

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
      case "whisperModel": {
        const inApp = settings.transcriptionMode === "browserWhisper";
        const chosen = inApp
          ? clampBrowserWhisperModel(settings.whisperModel)
          : settings.whisperModel;
        const ids = [...new Set([chosen, ...models.map((m) => m.id)])];
        return ids
          .filter((id) => !inApp || isBrowserWhisperModelSafe(id))
          .map((id) => {
            const size = models.find((m) => m.id === id)?.sizeMib;
            return {
              value: id,
              label: size ? `${id} · ${t("components.mb", { size: `~${size}` })}` : id,
            };
          });
      }
      case "whisperAcceleration":
        return of([
          ["auto", t("local_whisper.accel.auto")],
          ["cuda", t("local_whisper.accel.cuda")],
          ["vulkan", t("local_whisper.accel.vulkan")],
          ["cpu", t("local_whisper.accel.cpu")],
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
          ["brief", t("screen.doc_mode.brief")],
          ["fdd", t("screen.doc_mode.fdd")],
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

  /** A hint about the chosen value, where the list of all values says too much. */
  const chosenHint = (key: SettingKey): string | undefined => {
    if (key === "briefDocMode") return t(`screen.doc_hint.${settings.briefDocMode}`);
    if (key !== "transcriptionMode") return undefined;
    if (settings.transcriptionMode === "localWhisper") return t("screen.mode_hint.local");
    if (settings.transcriptionMode === "browserWhisper") return t("screen.mode_hint.app");
    return isLocalAddress(settings.apiBaseUrl)
      ? t("screen.mode_hint.service_here")
      : t("screen.paid.recognition");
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
        const range = SECONDS_RANGE[key];
        const number = asNumber(entered);
        next = range ? Math.min(range[1], Math.max(range[0], number)) * 1000 : number;
      } else if (list) next = asList(entered, /[,\s]+/);
      else if (NULLABLE.has(key) && !String(entered).trim()) next = null;
      return () => ({ [key]: next }) as Partial<AppSettings>;
    };
    const words = catalogWords(t, entry);
    return {
      id: key,
      kind: entry.control,
      ...words,
      hint: chosenHint(key) ?? words.hint,
      stored:
        entry.control === "toggle"
          ? Boolean(value)
          : IN_SECONDS.has(key)
            ? String(Number(value) / 1000)
            : list
              ? (value as string[]).join(", ")
              : key === "briefPartChars" && !value
                ? ""
                : key === "whisperModel" && settings.transcriptionMode === "browserWhisper"
                  ? clampBrowserWhisperModel(settings.whisperModel)
                  : String(value ?? ""),
      notes: [
        ...settingNotes(settings, key).map(({ key: words, warn, go, name }) => ({
          text: t(words, { name }),
          warn,
          // Not to the field the line already stands beside.
          go: go && go !== key ? () => onGo(go) : undefined,
        })),
        // One choice in two places: this list points at the other (card 115).
        ...(key === "whisperModel" && settings.transcriptionMode === "localWhisper"
          ? [{ text: t("screen.model_in_components"), warn: false, go: () => onGo("components") }]
          : []),
        ...(key === "whisperAcceleration" && gpuNote()
          ? [{ text: gpuNote() as string, warn: false, go: undefined }]
          : []),
      ],
      change,
      options: options(key),
      pick: entry.control === "path" ? () => pickPath(FOLDERS.has(key)) : undefined,
      hasSecret: secret && Boolean(value),
    };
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
        <SaveState
          name={words.label}
          status={saves.status.outputDir}
          unsaved={draft !== undefined}
          onRetry={() => draft !== undefined && take(draft)}
        />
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
          <button
            type="button"
            disabled={!settings.outputDir}
            onClick={() => settings.outputDir && void openResults(settings.outputDir)}
          >
            {t("screen.open_results")}
          </button>
        </div>
        {openError ? (
          <p className="setting-error" role="alert">
            {openError}
          </p>
        ) : null}
        <p className="hint">{words.hint}</p>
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
        {/* First, when it is needed (persona of card 81). */}
        <p className="hint">{t("screen.signin_when")}</p>
        <YouTubeSignIn
          settings={shown}
          onChange={take}
          onUseFirefox={take}
          more={<p>{t("screen.signin_account")}</p>}
          notice={
            <SaveState
              name={t("catalog.cookiesFromBrowser.label")}
              status={saves.status.cookiesFromBrowser}
              unsaved={draft !== undefined}
              onRetry={() => draft && take(draft)}
            />
          }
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
        <SaveState
          name={words.label}
          status={saves.status.briefProvider}
          unsaved={draft !== undefined}
          onRetry={() => draft && take(draft)}
        />
        <p className="hint">{words.hint}</p>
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
      case "apiKey":
        // The ready choice of the service stands above its key (card 162).
        return (
          <Fragment key="apiKey">
            <CloudServiceField settings={settings} saves={saves} />
            {box("apiKey", <SettingControlView control={generic(entry)} saves={saves} />)}
          </Fragment>
        );
      case "apiServer":
        return box("apiServer", <RestSettings settings={settings} saves={saves} server={rest} />);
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
    return (level === "simple" ? GROUP_ORDER : ADVANCED_GROUPS).map((group) => {
      const own = entries.filter((e) => e.group === group);
      if (own.length === 0) return null;
      const title = t(`screen.group.${group}`);
      if (level === "advanced") {
        return (
          <FoldingGroup
            key={group}
            title={title}
            startOpen={
              group === "recognition" ||
              // The parts of the REST server are drafted as "apiServer.port".
              own.some((e) => Object.keys(saves.drafts).some((id) => id.split(".")[0] === e.key))
            }
          >
            {group === "result" ? <p className="hint">{t("screen.result_blog")}</p> : null}
            {own.sort((a, b) => place(a.key) - place(b.key)).map(field)}
          </FoldingGroup>
        );
      }
      return (
        <section className="settings-group" key={group} aria-label={title}>
          <h3>{title}</h3>
          {own.map(field)}
          {group === "result" ? (
            <>
              {[t("screen.txt_always"), t("screen.temp_deleted")].map((fact) => (
                <p className="settings-fact" key={fact}>
                  <span aria-hidden="true">ℹ</span>
                  <span>{fact}</span>
                </p>
              ))}
            </>
          ) : null}
        </section>
      );
    });
  };

  return (
    <div className="settings-screen" data-testid="settings-screen" ref={root}>
      <header className="settings-head" data-testid="settings-head">
        <button type="button" data-testid="settings-back" onClick={onBack}>
          <span aria-hidden="true">← </span>
          {t("screen.back")}
        </button>
        <h2 ref={heading} tabIndex={-1}>
          {t("title")}
        </h2>
        <p className="settings-autosave">{t("screen.autosave")}</p>
        {/* Not a live region: the field itself already says it. */}
        <p className="settings-head-saved">{justSaved ? t("screen.saved") : ""}</p>
      </header>
      <div data-testid="settings-simple">{groups("simple")}</div>
      <RecordsSection />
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
          <ComponentsSection
            {...components}
            settings={settings}
            onGo={onGo}
            onChooseModel={(id) =>
              void saves.save("whisperModel", id, () => ({ whisperModel: id }))
            }
          />
          <LicensesSection />
          {groups("advanced")}
          <LogSettings lines={logLines} />
        </div>
      ) : null}
    </div>
  );
}
