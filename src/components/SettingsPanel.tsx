import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import {
  defaultDocumentsDir,
  defaultWhisperModelsDir,
  detectGpu,
  downloadMediaTools,
  downloadWhisperCli,
  downloadWhisperModel,
  installDeno,
  listWhisperModels,
  ytDlpVersion,
  type ApiServerInfo,
} from "../lib/invokeSafe";
import { SPEECH_LANGUAGE_OPTIONS } from "../lib/speechLanguages";
import { BriefServiceFields } from "./BriefServiceFields";
import { diarizeBlock, speakersAllowedForLanguage } from "../lib/effectiveSettings";
import {
  clampBrowserWhisperModel,
  isBrowserWhisperModelSafe,
} from "../lib/browserWhisper";
import { isProbablyLinux, isProbablyMac, isProbablyWindows } from "../lib/platform";
import type { PrefsDepth, PrefsFocus } from "../types/preferences";
import type {
  AppSettings,
  BriefProviderKind,
  CookiesFromBrowser,
  GpuInfo,
  TranscriptionMode,
  UiLanguage,
  UiSkin,
  UiTheme,
  VisionMode,
  WhisperAcceleration,
  WhisperModelMeta,
} from "../types/settings";

type Props = {
  settings: AppSettings;
  onChange: (s: AppSettings) => void;
  onSave: () => void;
  apiInfo: ApiServerInfo | null;
  onApplyApiSettings: (s: AppSettings) => Promise<ApiServerInfo>;
  onRegenerateApiToken: () => Promise<void>;
  /** After an `await` (download, system call): save only the changed fields on
   * top of the latest settings, and apply them to the draft too. */
  onPersistChange: (change: (fresh: AppSettings) => AppSettings) => Promise<void>;
  /** After an `await` (system dialog): edit the latest draft without saving. */
  onChangeAfterWait: (change: (draft: AppSettings) => AppSettings) => void;
  /** Re-run dependency check (e.g. after model download). */
  onRefreshReadiness?: () => void;
  /** Persist a UI-language change immediately (also drives i18next.changeLanguage). */
  onLanguageChange: (lang: UiLanguage) => void;
  saving: boolean;
  /** Preferences depth when embedded in PreferencesSheet. Default: show all (legacy). */
  depth?: PrefsDepth;
  focus?: PrefsFocus;
  /** Hide outer title when the sheet already provides one. */
  embeddedInSheet?: boolean;
  /** Simple profile: hide Vision / speakers / REST / recursive (tools stay). */
  simpleSurface?: boolean;
};

/** Full-name labels for the Settings panel switcher. The header switcher uses
 * compact ISO codes — these are the readable-by-natives versions. */
const FULL_LANG_OPTIONS: ReadonlyArray<{ value: UiLanguage; label: string }> = [
  { value: "auto", label: "Auto (system)" },
  { value: "en", label: "English" },
  { value: "uk", label: "Українська" },
  { value: "ru", label: "Русский" },
  { value: "de", label: "Deutsch" },
  { value: "es", label: "Español" },
  { value: "fr", label: "Français" },
  { value: "pl", label: "Polski" },
  { value: "pt", label: "Português" },
];

function friendlyModelLabel(model: WhisperModelMeta): string {
  const tier = model.id.startsWith("tiny")
    ? "Fastest"
    : model.id.startsWith("base")
      ? "Fast"
      : model.id.startsWith("small")
        ? "Balanced"
        : model.id.startsWith("medium")
          ? "More accurate"
          : "Highest accuracy";
  return `${tier} · ~${model.sizeMib} MiB`;
}

function parseYtDlpVersionDate(version: string): Date | null {
  // Expected forms: YYYY.MM.DD (common), YYYY-MM-DD, or with extra prefixes/suffixes.
  const m = version.match(/(\d{4})[.\-](\d{2})[.\-](\d{2})/);
  if (!m) return null;
  const y = Number(m[1]);
  const mo = Number(m[2]);
  const d = Number(m[3]);
  if (!Number.isFinite(y) || !Number.isFinite(mo) || !Number.isFinite(d)) return null;
  // Use UTC to make the "days old" math stable.
  const dt = new Date(Date.UTC(y, mo - 1, d));
  if (Number.isNaN(dt.getTime())) return null;
  return dt;
}

export function SettingsPanel({
  settings,
  onChange,
  onSave,
  apiInfo,
  onApplyApiSettings,
  onRegenerateApiToken,
  onPersistChange,
  onChangeAfterWait,
  onRefreshReadiness,
  saving,
  depth,
  focus = null,
  embeddedInSheet = false,
  simpleSurface = false,
}: Props) {
  const { t } = useTranslation("settings");
  const showEssentials = depth == null || depth === "essentials";
  const showEngine = depth == null || depth === "engine";
  const showAdvanced = depth == null || depth === "advanced";
  const showPowerAdvanced = showAdvanced && !simpleSurface;

  useEffect(() => {
    if (!focus) return;
    const id = `prefs-focus-${focus}`;
    const el = document.querySelector(`[data-prefs-focus="${focus}"], #${id}`);
    if (el instanceof HTMLElement) {
      el.scrollIntoView({ block: "nearest", behavior: "smooth" });
      el.classList.add("settings-focus-flash");
      const timer = window.setTimeout(
        () => el.classList.remove("settings-focus-flash"),
        1600,
      );
      return () => window.clearTimeout(timer);
    }
  }, [focus, depth]);
  const [whisperModels, setWhisperModels] = useState<WhisperModelMeta[]>([]);
  const [defaultModelsPath, setDefaultModelsPath] = useState<string | null>(null);
  const [modelDlMsg, setModelDlMsg] = useState<string | null>(null);
  const [modelDlBusy, setModelDlBusy] = useState(false);
  const [modelDlProgress, setModelDlProgress] = useState<{
    received: number;
    total: number | null;
  } | null>(null);

  const [toolDlMsg, setToolDlMsg] = useState<string | null>(null);
  const [toolDlBusy, setToolDlBusy] = useState(false);
  const [toolDlProgress, setToolDlProgress] = useState<{
    received: number;
    total: number | null;
  } | null>(null);

  const [ytDlpVer, setYtDlpVer] = useState<string | null>(null);
  const [ytDlpOutdated, setYtDlpOutdated] = useState(false);

  const [whisperCliDlBusy, setWhisperCliDlBusy] = useState(false);
  const [whisperCliDlMsg, setWhisperCliDlMsg] = useState<string | null>(null);
  const [whisperCliDlError, setWhisperCliDlError] = useState<string | null>(null);
  const [whisperCliInstallSuccess, setWhisperCliInstallSuccess] = useState(false);
  const [whisperCliDlProgress, setWhisperCliDlProgress] = useState<{
    received: number;
    total: number | null;
  } | null>(null);

  const [denoDlBusy, setDenoDlBusy] = useState(false);
  const [denoDlMsg, setDenoDlMsg] = useState<string | null>(null);
  const [denoDlError, setDenoDlError] = useState<string | null>(null);
  const [denoInstallSuccess, setDenoInstallSuccess] = useState(false);
  const [denoDlProgress, setDenoDlProgress] = useState<{
    received: number;
    total: number | null;
  } | null>(null);

  // ---- REST API server panel ----
  const [apiBusy, setApiBusy] = useState(false);
  const [apiMsg, setApiMsg] = useState<string | null>(null);
  const [apiErr, setApiErr] = useState<string | null>(null);
  const [tokenCopied, setTokenCopied] = useState(false);
  const [tokenShown, setTokenShown] = useState(false);

  async function handleApiApply() {
    setApiBusy(true);
    setApiErr(null);
    setApiMsg(null);
    try {
      const info = await onApplyApiSettings(settings);
      setApiMsg(info.running ? `Server running on :${info.port}` : "Server stopped");
    } catch (e) {
      setApiErr(typeof e === "string" ? e : e instanceof Error ? e.message : "Apply failed");
    } finally {
      setApiBusy(false);
    }
  }

  async function handleApiRegenerate() {
    setApiBusy(true);
    setApiErr(null);
    setApiMsg(null);
    try {
      await onRegenerateApiToken();
      setTokenShown(true);
      setApiMsg("New token generated");
    } catch (e) {
      setApiErr(typeof e === "string" ? e : e instanceof Error ? e.message : "Regenerate failed");
    } finally {
      setApiBusy(false);
    }
  }

  async function handleCopyToken() {
    const token = settings.apiServer.bearerToken;
    if (!token) return;
    try {
      await navigator.clipboard.writeText(token);
      setTokenCopied(true);
      setTimeout(() => setTokenCopied(false), 1500);
    } catch {
      /* clipboard blocked — user can still reveal + select manually */
    }
  }

  const isWin = useMemo(() => isProbablyWindows(), []);
  const isMac = useMemo(() => isProbablyMac(), []);
  const isLinux = useMemo(() => isProbablyLinux(), []);
  const showManagedToolDownloads = isWin || isMac;

  const [gpuInfo, setGpuInfo] = useState<GpuInfo | null>(null);
  useEffect(() => {
    if (!isWin) return;
    void detectGpu().then(setGpuInfo);
  }, [isWin]);

  useEffect(() => {
    void listWhisperModels().then((m) => {
      if (m) setWhisperModels(m);
    });
    void defaultWhisperModelsDir().then(setDefaultModelsPath);
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    const ac = new AbortController();
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<{
          modelId: string;
          phase: string;
          message: string;
          bytesReceived: number;
          totalBytes: number | null;
        }>("model-download-progress", (ev) => {
          if (ac.signal.aborted) return;
          setModelDlMsg(`[${ev.payload.phase}] ${ev.payload.message}`);
          setModelDlProgress({
            received: ev.payload.bytesReceived,
            total: ev.payload.totalBytes,
          });
        }),
      )
      .then((fn) => {
        if (!ac.signal.aborted) unlisten = fn;
      })
      .catch(() => {
        /* web / tests */
      });
    return () => {
      ac.abort();
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    const run = async () => {
      const v = await ytDlpVersion(settings.ytDlpPath);
      if (cancelled) return;
      setYtDlpVer(v);
      if (!v) {
        setYtDlpOutdated(false);
        return;
      }
      const dt = parseYtDlpVersionDate(v);
      if (!dt) {
        setYtDlpOutdated(false);
        return;
      }
      const daysOld = (Date.now() - dt.getTime()) / (24 * 60 * 60 * 1000);
      setYtDlpOutdated(daysOld > 60);
    };
    void run();
    return () => {
      cancelled = true;
    };
  }, [settings.ytDlpPath]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    const ac = new AbortController();
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<{
          tool: string;
          phase: string;
          message: string;
          bytesReceived: number;
          totalBytes: number | null;
        }>("tool-download-progress", (ev) => {
          if (ac.signal.aborted) return;
          const prog = {
            received: ev.payload.bytesReceived,
            total: ev.payload.totalBytes,
          };
          const line = `[${ev.payload.tool}] ${ev.payload.message}`;
          if (ev.payload.tool === "whisper-cli") {
            setWhisperCliDlMsg(line);
            setWhisperCliDlProgress(prog);
          } else if (ev.payload.tool === "deno") {
            setDenoDlMsg(line);
            setDenoDlProgress(prog);
          } else {
            setToolDlMsg(line);
            setToolDlProgress(prog);
          }
        }),
      )
      .then((fn) => {
        if (!ac.signal.aborted) unlisten = fn;
      })
      .catch(() => {});
    return () => {
      ac.abort();
      unlisten?.();
    };
  }, []);

  async function pickOutputDir() {
    const dir = await open({ directory: true, multiple: false });
    if (typeof dir === "string" && dir.length > 0) {
      onChangeAfterWait((draft) => ({ ...draft, outputDir: dir }));
    }
  }

  async function useDocumentsAsOutput() {
    const doc = await defaultDocumentsDir();
    if (!doc?.trim()) return;
    await onPersistChange((fresh) => ({ ...fresh, outputDir: doc }));
  }

  async function pickWhisperModelsDir() {
    const dir = await open({ directory: true, multiple: false });
    if (typeof dir === "string" && dir.length > 0) {
      onChangeAfterWait((draft) => ({ ...draft, whisperModelsDir: dir }));
    }
  }

  async function pickWhisperCliExecutable() {
    const f = await open({ multiple: false });
    if (typeof f === "string" && f.length > 0) {
      onChangeAfterWait((draft) => ({ ...draft, whisperCliPath: f }));
      onRefreshReadiness?.();
    }
  }

  async function onDownloadModel() {
    setModelDlBusy(true);
    setModelDlMsg(null);
    setModelDlProgress(null);
    try {
      await downloadWhisperModel(settings.whisperModel, settings.whisperModelsDir);
      setModelDlMsg(t("local_whisper.model_dl_msg_done"));
      onRefreshReadiness?.();
    } catch (e) {
      const msg =
        typeof e === "string"
          ? e
          : e instanceof Error
            ? e.message
            : "Download failed";
      setModelDlMsg(msg);
    } finally {
      setModelDlBusy(false);
      setModelDlProgress(null);
    }
  }

  async function onDownloadWhisperCliSetup() {
    setWhisperCliDlBusy(true);
    setWhisperCliDlMsg(null);
    setWhisperCliDlError(null);
    setWhisperCliInstallSuccess(false);
    setWhisperCliDlProgress(null);
    try {
      const p = await downloadWhisperCli(isWin ? settings.whisperAcceleration : undefined);
      await onPersistChange((fresh) => ({ ...fresh, whisperCliPath: p.whisperCliPath }));
      setWhisperCliInstallSuccess(true);
      onRefreshReadiness?.();
    } catch (e) {
      const msg =
        typeof e === "string"
          ? e
          : e instanceof Error
            ? e.message
            : "Setup failed";
      setWhisperCliDlError(msg);
    } finally {
      setWhisperCliDlBusy(false);
      setWhisperCliDlProgress(null);
    }
  }

  async function onDownloadMediaTools() {
    setToolDlBusy(true);
    setToolDlMsg(null);
    setToolDlProgress(null);
    try {
      const p = await downloadMediaTools();
      await onPersistChange((fresh) => ({
        ...fresh,
        ffmpegPath: p.ffmpegPath,
        ytDlpPath: p.ytDlpPath,
      }));
      setToolDlMsg(t("media_tools.tools_msg_done"));
      onRefreshReadiness?.();
    } catch (e) {
      const msg =
        typeof e === "string"
          ? e
          : e instanceof Error
            ? e.message
            : "Download failed";
      setToolDlMsg(msg);
    } finally {
      setToolDlBusy(false);
      setToolDlProgress(null);
    }
  }

  async function onInstallDeno() {
    setDenoDlBusy(true);
    setDenoDlMsg(null);
    setDenoDlError(null);
    setDenoInstallSuccess(false);
    setDenoDlProgress(null);
    try {
      const res = await installDeno();
      await onPersistChange((fresh) => ({ ...fresh, ytDlpJsRuntimes: res.jsRuntimes }));
      setDenoInstallSuccess(true);
    } catch (e) {
      const msg =
        typeof e === "string"
          ? e
          : e instanceof Error
            ? e.message
            : "Deno install failed";
      setDenoDlError(msg);
    } finally {
      setDenoDlBusy(false);
      setDenoDlProgress(null);
    }
  }

  const useLocal = settings.transcriptionMode === "localWhisper";
  const useBrowser = settings.transcriptionMode === "browserWhisper";

  return (
    <section
      className={
        embeddedInSheet
          ? "settings-panel settings-panel--sheet"
          : "settings-panel settings-panel--embedded"
      }
      aria-label={t("panel_aria")}
    >
      {!embeddedInSheet ? <h2>{t("title")}</h2> : null}

      {showAdvanced ? (
        <>
          <p className="settings-section-title">{t("section.language")}</p>
          <label className="field">
            <span>{t("language.field_label")}</span>
            <select
              aria-label={t("language.select_aria")}
              data-testid="settings-language-switcher"
              value={settings.uiLanguage}
              onChange={(e) =>
                onChange({
                  ...settings,
                  uiLanguage: e.target.value as UiLanguage,
                })
              }
            >
              {FULL_LANG_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>
            <p className="hint">
              <Trans
                i18nKey="language.hint"
                t={t}
                components={{ strong: <strong />, code: <code /> }}
              />
            </p>
          </label>
        </>
      ) : null}

      {showEssentials ? (
        <>
          <p className="settings-section-title">{t("section.output")}</p>
          <label className="field" data-prefs-focus="output-dir" id="prefs-focus-output-dir">
            <span>{t("output.folder_label")}</span>
            <div className="row-gap">
              <input
                type="text"
                readOnly
                value={settings.outputDir ?? ""}
                placeholder={t("output.folder_placeholder")}
              />
              <button type="button" onClick={() => void pickOutputDir()}>
                {t("output.browse")}
              </button>
              <button type="button" onClick={() => void useDocumentsAsOutput()}>
                {t("output.use_documents")}
              </button>
            </div>
          </label>
          <p className="hint">
            <Trans i18nKey="output.hint" t={t} components={{ strong: <strong /> }} />
          </p>

          <label className="field">
            <span>{t("filename_template_label")}</span>
            <input
              type="text"
              value={settings.filenameTemplate}
              onChange={(e) =>
                onChange({ ...settings, filenameTemplate: e.target.value })
              }
              placeholder={t("filename_template_placeholder")}
            />
          </label>

          <p className="settings-section-title">{t("section.output_pack")}</p>
          <p className="hint">{t("output_pack.intro")}</p>
          <label className="field checkbox">
            <input
              type="checkbox"
              checked={settings.exportWebVtt}
              aria-describedby="export-webvtt-hint"
              onChange={(e) =>
                onChange({ ...settings, exportWebVtt: e.target.checked })
              }
            />
            <span>{t("output.export_webvtt_label")}</span>
          </label>
          <p className="hint" id="export-webvtt-hint">
            {t("output.export_webvtt_hint")}
          </p>
          <label className="field checkbox">
            <input
              type="checkbox"
              checked={settings.keepDownloadedVideo}
              onChange={(e) =>
                onChange({ ...settings, keepDownloadedVideo: e.target.checked })
              }
            />
            <span>{t("keep_video")}</span>
          </label>
          <label className="field checkbox">
            <input
              type="checkbox"
              checked={settings.keepDownloadedAudio}
              onChange={(e) =>
                onChange({ ...settings, keepDownloadedAudio: e.target.checked })
              }
            />
            <span>{t("keep_audio")}</span>
          </label>
          <label className="field checkbox">
            <input
              type="checkbox"
              checked={settings.keepMediaInfo}
              onChange={(e) =>
                onChange({ ...settings, keepMediaInfo: e.target.checked })
              }
            />
            <span>{t("keep_media_info")}</span>
          </label>
          <p className="hint">{t("keep_media_info_hint")}</p>
          {settings.keepDownloadedAudio ? (
            <label className="field">
              <span>{t("audio_format.label")}</span>
              <select
                value={settings.downloadedAudioFormat}
                onChange={(e) =>
                  onChange({
                    ...settings,
                    downloadedAudioFormat: e.target
                      .value as AppSettings["downloadedAudioFormat"],
                  })
                }
              >
                <option value="original">{t("audio_format.original")}</option>
                <option value="m4a">{t("audio_format.m4a")}</option>
                <option value="mp3">{t("audio_format.mp3")}</option>
              </select>
            </label>
          ) : null}
          <label className="field checkbox">
            <input
              type="checkbox"
              checked={settings.deleteAudioAfter}
              onChange={(e) =>
                onChange({ ...settings, deleteAudioAfter: e.target.checked })
              }
            />
            <span>{t("delete_audio_after")}</span>
          </label>

          <p className="settings-section-title">{t("section.transcription")}</p>
          <div
            className="settings-highlight"
            data-testid="transcription-mode-card"
            role="group"
            aria-label={t("transcription.transcription_aria")}
          >
            <div className="field mb-sm">
              <span>{t("transcription.mode_label")}</span>
              <div
                className="transcription-choice-list"
                role="radiogroup"
                aria-label={t("transcription.mode_aria")}
              >
                {(
                  [
                    [
                      "httpApi",
                      t("transcription.choice.online_title"),
                      t("transcription.choice.online_body"),
                    ],
                    [
                      "localWhisper",
                      t("transcription.choice.computer_title"),
                      t("transcription.choice.computer_body"),
                    ],
                    [
                      "browserWhisper",
                      t("transcription.choice.app_title"),
                      t("transcription.choice.app_body"),
                    ],
                  ] as ReadonlyArray<[TranscriptionMode, string, string]>
                ).map(([value, title, body]) => (
                  <label
                    className={
                      settings.transcriptionMode === value
                        ? "transcription-choice transcription-choice--selected"
                        : "transcription-choice"
                    }
                    key={value}
                  >
                    <input
                      type="radio"
                      name="transcription-mode"
                      value={value}
                      checked={settings.transcriptionMode === value}
                      onChange={() => {
                        if (value === "browserWhisper") {
                          onChange({
                            ...settings,
                            transcriptionMode: value,
                            whisperModel: clampBrowserWhisperModel(
                              settings.whisperModel,
                            ),
                          });
                          return;
                        }
                        onChange({ ...settings, transcriptionMode: value });
                      }}
                    />
                    <span>
                      <strong>{title}</strong>
                      <small>{body}</small>
                    </span>
                  </label>
                ))}
              </div>
            </div>
            <p className="hint settings-mode-summary">
              {useLocal
                ? t("transcription.mode_summary.local")
                : useBrowser
                  ? t("transcription.mode_summary.browser")
                  : t("transcription.mode_summary.cloud")}
            </p>
            {useBrowser ? (
              <p className="hint hint--warn" role="note">
                {t("transcription.browser_warn")}
              </p>
            ) : null}
            <p className="hint">{t("transcription.engine_depth_hint")}</p>
          </div>

          <label className="field">
            <span>
              {t("language_iso.label", { defaultValue: "Default video language" })}
            </span>
            <select
              value={settings.language ?? ""}
              onChange={(e) => {
                const language = e.target.value || null;
                onChange({
                  ...settings,
                  language,
                  // tinydiarize is English-only — drop the toggle when leaving en
                  labelSpeakers: speakersAllowedForLanguage(language)
                    ? settings.labelSpeakers
                    : false,
                });
              }}
            >
              {SPEECH_LANGUAGE_OPTIONS.map(({ value, key, defaultLabel }) => (
                <option key={value || "auto"} value={value}>
                  {t(`language_iso.options.${key}`, {
                    defaultValue: defaultLabel,
                  })}
                </option>
              ))}
            </select>
            <p className="hint">
              {t("language_iso.default_hint", {
                defaultValue:
                  "Used for new batches. You can change it while adding media or per queue item.",
              })}
            </p>
          </label>

          <p className="settings-section-title">{t("section.subtitles_fast_path")}</p>
          <p className="hint">
            <Trans i18nKey="subtitles.intro" t={t} components={{ strong: <strong /> }} />
          </p>
          <label className="field checkbox">
            <input
              type="checkbox"
              data-testid="use-subtitles-toggle"
              checked={settings.useSubtitlesWhenAvailable}
              onChange={(e) =>
                onChange({
                  ...settings,
                  useSubtitlesWhenAvailable: e.target.checked,
                })
              }
            />
            <span>{t("subtitles.toggle")}</span>
          </label>
          {settings.useSubtitlesWhenAvailable ? (
            <>
              <label className="field">
                <span>{t("subtitles.priority_label")}</span>
                <input
                  type="text"
                  data-testid="subtitle-priority-langs"
                  value={settings.subtitlePriorityLangs.join(", ")}
                  onChange={(e) =>
                    onChange({
                      ...settings,
                      subtitlePriorityLangs: e.target.value
                        .split(",")
                        .map((s) => s.trim())
                        .filter((s) => s.length > 0),
                    })
                  }
                  placeholder={t("subtitles.priority_placeholder")}
                />
                <p className="hint">
                  <Trans
                    i18nKey="subtitles.priority_hint"
                    t={t}
                    components={{ code: <code /> }}
                  />
                </p>
              </label>
              <label className="field checkbox">
                <input
                  type="checkbox"
                  checked={settings.keepSrt}
                  onChange={(e) =>
                    onChange({ ...settings, keepSrt: e.target.checked })
                  }
                />
                <span>{t("subtitles.keep_srt")}</span>
              </label>
            </>
          ) : null}

          <p className="settings-section-title">{t("appearance.title")}</p>
          <label className="field">
            <span>{t("appearance.theme")}</span>
            <select
              data-testid="settings-theme"
              value={settings.uiTheme}
              onChange={(e) => onChange({ ...settings, uiTheme: e.target.value as UiTheme })}
            >
              <option value="system">{t("appearance.theme_system")}</option>
              <option value="light">{t("appearance.theme_light")}</option>
              <option value="dark">{t("appearance.theme_dark")}</option>
            </select>
          </label>
          <label className="field">
            <span>{t("appearance.skin")}</span>
            <select
              data-testid="settings-skin"
              value={settings.uiSkin}
              onChange={(e) => onChange({ ...settings, uiSkin: e.target.value as UiSkin })}
            >
              <option value="auto">{t("appearance.skin_auto")}</option>
              <option value="paper">{t("appearance.skin_paper")}</option>
              <option value="studio">{t("appearance.skin_studio")}</option>
            </select>
          </label>
          <p className="hint">{t("appearance.hint")}</p>
        </>
      ) : null}

      {showEngine ? (
        <div
          className="settings-highlight"
          data-testid="transcription-engine-card"
          role="group"
          aria-label={t("transcription.engine_aria")}
        >
          <p className="settings-section-title">{t("section.engine")}</p>
          <p className="hint settings-mode-summary">
            {useLocal
              ? t("transcription.mode_summary.local")
              : useBrowser
                ? t("transcription.mode_summary.browser")
                : t("transcription.mode_summary.cloud")}
          </p>

        {useLocal ? (
          <div className="local-whisper-block" data-testid="local-whisper-block">
            <div className="settings-step-card">
              <p className="settings-step-title">
                {t("local_whisper.friendly_setup_title")}
              </p>
              <p className="hint settings-step-body">
                {t("local_whisper.friendly_setup_hint")}
              </p>
              {isLinux ? (
                <div
                  className="onboarding-info-callout settings-linux-whisper-hint"
                  data-testid="linux-whisper-instructions"
                >
                  <p className="hint settings-step-body">
                    <Trans
                      i18nKey="local_whisper.linux_intro"
                      t={t}
                      components={{ strong: <strong /> }}
                    />
                  </p>
                  <ul className="hint settings-step-body">
                    <li>
                      <Trans
                        i18nKey="local_whisper.linux_li_ubuntu"
                        t={t}
                        components={{
                          strong: <strong />,
                          code: <code />,
                          a: (
                            <a
                              href="https://github.com/ggml-org/whisper.cpp"
                              target="_blank"
                              rel="noopener noreferrer"
                            />
                          ),
                        }}
                      />
                    </li>
                    <li>
                      <Trans
                        i18nKey="local_whisper.linux_li_fedora"
                        t={t}
                        components={{ strong: <strong />, code: <code /> }}
                      />
                    </li>
                    <li>
                      <Trans
                        i18nKey="local_whisper.linux_li_arch"
                        t={t}
                        components={{ strong: <strong />, code: <code /> }}
                      />
                    </li>
                  </ul>
                </div>
              ) : null}
              <div className="row-gap mb-sm">
                {showManagedToolDownloads ? (
                  <button
                    type="button"
                    disabled={whisperCliDlBusy || saving}
                    onClick={() => void onDownloadWhisperCliSetup()}
                  >
                    {whisperCliDlBusy
                      ? t("local_whisper.btn_working")
                      : isWin
                        ? t("local_whisper.btn_download_win")
                        : t("local_whisper.btn_find_mac")}
                  </button>
                ) : null}
              </div>
              {whisperCliDlProgress &&
              whisperCliDlProgress.total != null &&
              whisperCliDlProgress.total > 0 ? (
                <div className="download-progress-wrap">
                  <progress
                    value={whisperCliDlProgress.received}
                    max={whisperCliDlProgress.total}
                  />
                </div>
              ) : null}
              {whisperCliDlMsg && whisperCliDlBusy ? (
                <p className="hint mt-xs">{whisperCliDlMsg}</p>
              ) : null}
              {whisperCliInstallSuccess ? (
                <div className="onboarding-success-callout mt-sm" role="status">
                  <span className="onboarding-check-circle" aria-hidden>
                    ✓
                  </span>
                  <div className="onboarding-success-callout-text">
                    <Trans
                      i18nKey="local_whisper.install_success"
                      t={t}
                      components={{ strong: <strong /> }}
                    />
                  </div>
                </div>
              ) : null}
              {whisperCliDlError ? (
                <div className="onboarding-error-callout mt-sm" role="alert">
                  <span className="onboarding-error-icon" aria-hidden>
                    !
                  </span>
                  <div>{whisperCliDlError}</div>
                </div>
              ) : null}
              <details className="technical-details">
                <summary>{t("local_whisper.custom_location_summary")}</summary>
                <div className="technical-details-body">
                  <p className="hint">
                    {t("local_whisper.custom_location_hint")}
                  </p>
                  <button
                    type="button"
                    onClick={() => void pickWhisperCliExecutable()}
                  >
                    {t("local_whisper.btn_pick_file")}
                  </button>
                  <label className="field">
                    <span>{t("local_whisper.path_field_label")}</span>
                    <input
                      type="text"
                      value={settings.whisperCliPath ?? ""}
                      onChange={(e) =>
                        onChange({
                          ...settings,
                          whisperCliPath: e.target.value.trim() || null,
                        })
                      }
                      placeholder={t("local_whisper.path_placeholder")}
                    />
                  </label>
                </div>
              </details>
            </div>

            {isWin ? (
              <div className="settings-step-card" data-testid="whisper-acceleration-card">
                <p className="settings-step-title">{t("local_whisper.step15_title")}</p>
                <p className="hint settings-step-body">
                  <Trans
                    i18nKey="local_whisper.step15_hint"
                    t={t}
                    components={{ strong: <strong /> }}
                  />
                </p>
                {gpuInfo ? (
                  <p className="hint settings-step-body" data-testid="gpu-detect-hint">
                    {t("local_whisper.gpu_detected_prefix")}
                    {gpuInfo.kind === "none"
                      ? t("local_whisper.gpu_none")
                      : `${gpuInfo.kind.toUpperCase()} (${gpuInfo.names.join(", ") || t("local_whisper.gpu_unknown_adapter")})`}
                    {gpuInfo.kind === "nvidia"
                      ? t("local_whisper.gpu_auto_nvidia")
                      : gpuInfo.kind === "none"
                        ? t("local_whisper.gpu_auto_none")
                        : t("local_whisper.gpu_auto_other")}
                  </p>
                ) : null}
                <div
                  className="onboarding-radio-group"
                  role="radiogroup"
                  aria-label={t("local_whisper.accel_aria")}
                >
                  {(
                    [
                      ["auto", t("local_whisper.accel.auto")],
                      ["cuda", t("local_whisper.accel.cuda")],
                      ["vulkan", t("local_whisper.accel.vulkan")],
                      ["cpu", t("local_whisper.accel.cpu")],
                    ] as ReadonlyArray<[WhisperAcceleration, string]>
                  ).map(([val, label]) => (
                    <label className="onboarding-radio" key={val}>
                      <input
                        type="radio"
                        name="whisper-acceleration"
                        checked={settings.whisperAcceleration === val}
                        onChange={() => onChange({ ...settings, whisperAcceleration: val })}
                      />
                      <span>{label}</span>
                    </label>
                  ))}
                </div>
                <div className="row-gap mt-xs">
                  <button
                    type="button"
                    disabled={whisperCliDlBusy || saving}
                    onClick={() => void onDownloadWhisperCliSetup()}
                  >
                    {whisperCliDlBusy ? t("local_whisper.btn_working") : t("local_whisper.btn_redownload")}
                  </button>
                </div>
              </div>
            ) : null}

            <div
              className="settings-step-card"
              data-prefs-focus="whisper-model"
              id="prefs-focus-whisper-model"
            >
              <p className="settings-step-title">{t("local_whisper.step2_title")}</p>
              <p className="hint settings-step-body">{t("local_whisper.step2_hint")}</p>
              <label className="field">
                <span>{t("local_whisper.models_dir_label")}</span>
                <div className="row-gap">
                  <input
                    type="text"
                    readOnly
                    value={settings.whisperModelsDir ?? ""}
                    placeholder={defaultModelsPath ?? t("local_whisper.models_dir_placeholder_default")}
                  />
                  <button type="button" onClick={() => void pickWhisperModelsDir()}>
                    {t("output.browse")}
                  </button>
                </div>
              </label>

              <label className="field">
                <span>{t("local_whisper.model_label")}</span>
                <select
                  aria-label={t("local_whisper.model_aria")}
                  value={settings.whisperModel}
                  onChange={(e) =>
                    onChange({ ...settings, whisperModel: e.target.value })
                  }
                >
                  {whisperModels.map((m) => (
                    <option key={m.id} value={m.id}>
                      {friendlyModelLabel(m)}
                    </option>
                  ))}
                </select>
              </label>

              <div className="row-gap mt-xs">
                <button
                  type="button"
                  disabled={modelDlBusy}
                  onClick={() => void onDownloadModel()}
                >
                  {modelDlBusy ? t("local_whisper.btn_downloading") : t("local_whisper.btn_download_model")}
                </button>
              </div>

              {modelDlProgress && modelDlProgress.total != null && modelDlProgress.total > 0 ? (
                <div className="download-progress-wrap">
                  <progress
                    value={modelDlProgress.received}
                    max={modelDlProgress.total}
                  />
                </div>
              ) : null}
              {modelDlMsg ? (
                <p className="hint" data-testid="model-download-msg">
                  {modelDlMsg}
                </p>
              ) : null}
            </div>
          </div>
        ) : useBrowser ? (
          <div className="browser-whisper-block" data-testid="browser-whisper-block">
            <div className="settings-step-card">
              <p className="settings-step-title">{t("browser_whisper.model_size_title")}</p>
              <p className="hint settings-step-body">
                <Trans
                  i18nKey="browser_whisper.model_size_hint"
                  t={t}
                  components={{ code: <code /> }}
                />
              </p>
              {!isBrowserWhisperModelSafe(settings.whisperModel) ? (
                <p className="hint help-details-warning" role="status">
                  {t("browser_whisper.large_model_clamped")}
                </p>
              ) : null}
              <label className="field">
                <span>{t("browser_whisper.model_label")}</span>
                <select
                  aria-label={t("browser_whisper.model_aria")}
                  value={clampBrowserWhisperModel(settings.whisperModel)}
                  onChange={(e) =>
                    onChange({ ...settings, whisperModel: e.target.value })
                  }
                >
                  {whisperModels
                    .filter((m) => isBrowserWhisperModelSafe(m.id))
                    .map((m) => (
                    <option key={m.id} value={m.id}>
                      {friendlyModelLabel(m)}
                    </option>
                  ))}
                </select>
              </label>
            </div>
          </div>
        ) : (
          <>
            <label
              className="field"
              data-prefs-focus="api-credentials"
              id="prefs-focus-api-credentials"
            >
              <span>{t("cloud.api_key_label")}</span>
              <input
                type="password"
                autoComplete="off"
                value={settings.apiKey}
                onChange={(e) => onChange({ ...settings, apiKey: e.target.value })}
              />
            </label>
            <details className="technical-details">
              <summary>{t("cloud.provider_details_summary")}</summary>
              <div className="technical-details-body">
                <label className="field">
                  <span>{t("cloud.api_url_label")}</span>
                  <input
                    type="url"
                    value={settings.apiBaseUrl}
                    onChange={(e) =>
                      onChange({ ...settings, apiBaseUrl: e.target.value })
                    }
                  />
                </label>
                <label className="field">
                  <span>{t("cloud.api_model_label")}</span>
                  <input
                    type="text"
                    value={settings.apiModel}
                    onChange={(e) =>
                      onChange({ ...settings, apiModel: e.target.value })
                    }
                  />
                </label>
              </div>
            </details>
            <details className="help-details">
              <summary>{t("cloud.where_key_summary")}</summary>
              <div className="help-details-body">
                <p>
                  <Trans
                    i18nKey="cloud.where_key_body_provider"
                    t={t}
                    components={{ code: <code /> }}
                  />
                </p>
                <p>
                  <Trans
                    i18nKey="cloud.where_key_body_openai"
                    t={t}
                    components={{
                      strong: <strong />,
                      code: <code />,
                      a: (
                        <a
                          href="https://platform.openai.com/api-keys"
                          target="_blank"
                          rel="noopener noreferrer"
                        />
                      ),
                    }}
                  />
                </p>
                <p className="hint help-details-warning">{t("cloud.where_key_warning")}</p>
              </div>
            </details>
            <p className="hint" data-testid="cloud-credential-store-hint">
              {t("cloud.credential_store_hint")}
            </p>
          </>
        )}
        </div>
      ) : null}

      {showAdvanced ? (
        <>
      {showPowerAdvanced ? (
        <>
      {/* Vision / OCR section */}
      <p className="settings-section-title" aria-label={t("vision.section")}>
        {t("vision.section")}
      </p>

      <label className="field">
        <span>{t("vision.mode_label")}</span>
        <div className="onboarding-radio-group" role="radiogroup">
          {(["disabled", "gemini"] as VisionMode[]).map((mode) => (
            <label className="onboarding-radio" key={mode}>
              <input
                type="radio"
                name="visionMode"
                value={mode}
                checked={settings.visionMode === mode}
                onChange={() => onChange({ ...settings, visionMode: mode })}
              />
              <span>
                {mode === "disabled" ? t("vision.mode_disabled") : t("vision.mode_gemini")}
              </span>
            </label>
          ))}
        </div>
      </label>

      {settings.visionMode === "disabled" && (
        <p className="hint">{t("vision.disabled_hint")}</p>
      )}

      {settings.visionMode === "gemini" && (
        <>
          <label className="field">
            <span>{t("vision.api_key_label")}</span>
            <input
              type="password"
              value={settings.geminiApiKey}
              placeholder={t("vision.api_key_placeholder")}
              onChange={(e) => onChange({ ...settings, geminiApiKey: e.target.value })}
              autoComplete="off"
            />
          </label>

          <label className="field">
            <span>{t("vision.model_label")}</span>
            <select
              value={settings.geminiModel}
              onChange={(e) => onChange({ ...settings, geminiModel: e.target.value })}
            >
              <option value="gemini-2.5-flash">
                {t("vision.model_flash")} — {t("vision.cost_per_image_flash")}
              </option>
              <option value="gemini-2.5-flash-lite">
                {t("vision.model_flash_lite")} — {t("vision.cost_per_image_lite")}
              </option>
            </select>
          </label>

          <label className="field checkbox">
            <input
              type="checkbox"
              checked={settings.geminiFreeTier}
              onChange={(e) => onChange({ ...settings, geminiFreeTier: e.target.checked })}
            />
            <span>{t("vision.free_tier_label")}</span>
          </label>
          {settings.geminiFreeTier && (
            <p className="hint">
              {t("vision.free_tier_hint")}{" "}
              <a href={t("vision.pricing_url")} target="_blank" rel="noopener noreferrer">
                {t("vision.pricing_link")}
              </a>
            </p>
          )}
        </>
      )}
        </>
      ) : null}

      <p className="settings-section-title">{t("section.media_tools")}</p>
      <div data-prefs-focus="ffmpeg" id="prefs-focus-ffmpeg" />
      <div data-prefs-focus="yt-dlp" id="prefs-focus-yt-dlp" />

      {ytDlpVer ? (
        <p className="hint">
          {t("media_tools.ytdlp_version_line", { version: ytDlpVer })}
        </p>
      ) : null}
      {showManagedToolDownloads && ytDlpOutdated ? (
        <p className="hint hint--warn" role="note">
          <Trans
            i18nKey="media_tools.ytdlp_outdated_hint"
            t={t}
            components={{
              a: (
                <a href="#download-media-tools-btn" />
              ),
            }}
          />
        </p>
      ) : null}

      {showManagedToolDownloads ? (
        <>
          {isWin ? (
            <p className="hint">
              <Trans
                i18nKey="media_tools.win_hint"
                t={t}
                components={{
                  strong: <strong />,
                  code: <code />,
                  a: (
                    <a
                      href="https://github.com/BtbN/FFmpeg-Builds"
                      target="_blank"
                      rel="noopener noreferrer"
                    />
                  ),
                }}
              />
            </p>
          ) : null}
          {isMac ? (
            <p className="hint">
              <Trans
                i18nKey="media_tools.mac_hint"
                t={t}
                components={{
                  strong: <strong />,
                  code: <code />,
                  a: (
                    <a
                      href="https://github.com/eugeneware/ffmpeg-static"
                      target="_blank"
                      rel="noopener noreferrer"
                    />
                  ),
                }}
              />
            </p>
          ) : null}
          <div className="row-gap mb-sm">
            <button
              type="button"
              disabled={toolDlBusy}
              id="download-media-tools-btn"
              onClick={() => void onDownloadMediaTools()}
            >
              {toolDlBusy ? t("media_tools.btn_downloading") : t("media_tools.btn_download")}
            </button>
          </div>
          {toolDlProgress && toolDlProgress.total != null && toolDlProgress.total > 0 ? (
            <div className="download-progress-wrap">
              <progress
                value={toolDlProgress.received}
                max={toolDlProgress.total}
              />
            </div>
          ) : null}
          {toolDlMsg ? <p className="hint">{toolDlMsg}</p> : null}
        </>
      ) : (
        <p className="hint">
          <Trans
            i18nKey="media_tools.linux_hint"
            t={t}
            components={{ strong: <strong />, code: <code /> }}
          />
        </p>
      )}

      <details className="help-details">
        <summary>{t("media_tools.self_install_summary")}</summary>
        <div className="help-details-body">
          <p>
            <Trans
              i18nKey="media_tools.self_install_intro"
              t={t}
              components={{ strong: <strong />, code: <code /> }}
            />
          </p>
          <label className="field">
            <span>{t("media_tools.ffmpeg_path_label")}</span>
            <input
              type="text"
              value={settings.ffmpegPath ?? ""}
              onChange={(e) =>
                onChange({
                  ...settings,
                  ffmpegPath: e.target.value.trim() || null,
                })
              }
              placeholder={t("media_tools.auto_detect_placeholder")}
            />
          </label>
          <label className="field">
            <span>{t("media_tools.ytdlp_path_label")}</span>
            <input
              type="text"
              value={settings.ytDlpPath ?? ""}
              onChange={(e) =>
                onChange({
                  ...settings,
                  ytDlpPath: e.target.value.trim() || null,
                })
              }
              placeholder={t("media_tools.auto_detect_placeholder")}
            />
          </label>
          <label className="field">
            <span>{t("media_tools.js_runtimes_label")}</span>
            <input
              type="text"
              value={settings.ytDlpJsRuntimes ?? ""}
              onChange={(e) =>
                onChange({
                  ...settings,
                  ytDlpJsRuntimes: e.target.value.trim() || null,
                })
              }
              placeholder={t("media_tools.js_runtimes_placeholder")}
              aria-label={t("media_tools.js_runtimes_aria")}
            />
            <div
              className="field-lang-examples"
              role="group"
              aria-label={t("media_tools.js_runtimes_aria")}
            >
              <span className="field-lang-examples-label">{t("media_tools.common_label")}</span>
              <button
                type="button"
                className="lang-code-chip"
                onClick={() => onChange({ ...settings, ytDlpJsRuntimes: "deno" })}
              >
                deno
              </button>
              <button
                type="button"
                className="lang-code-chip"
                onClick={() => onChange({ ...settings, ytDlpJsRuntimes: "node" })}
              >
                nodejs
              </button>
              <button
                type="button"
                className="lang-code-chip"
                onClick={() => onChange({ ...settings, ytDlpJsRuntimes: "node" })}
              >
                node
              </button>
            </div>
          </label>
          <p className="hint">
            <Trans
              i18nKey="media_tools.js_runtimes_hint"
              t={t}
              components={{ code: <code /> }}
            />
          </p>
          {showManagedToolDownloads ? (
            <div className="onboarding-block">
              <button
                type="button"
                className="primary"
                disabled={denoDlBusy}
                onClick={() => void onInstallDeno()}
              >
                {denoDlBusy ? t("media_tools.btn_install_deno_busy") : t("media_tools.btn_install_deno")}
              </button>
              {denoDlProgress && denoDlProgress.total != null && denoDlProgress.total > 0 ? (
                <div className="download-progress-wrap">
                  <progress value={denoDlProgress.received} max={denoDlProgress.total} />
                </div>
              ) : null}
              {denoDlMsg && denoDlBusy ? <p className="hint">{denoDlMsg}</p> : null}
              {denoInstallSuccess ? (
                <p className="hint" style={{ color: "var(--ok)" }}>
                  <Trans
                    i18nKey="media_tools.deno_success"
                    t={t}
                    components={{ strong: <strong />, code: <code /> }}
                  />
                </p>
              ) : null}
              {denoDlError ? <p className="hint" style={{ color: "var(--bad)" }}>{denoDlError}</p> : null}
            </div>
          ) : null}
          <label className="field">
            <span>{t("media_tools.cookies_label")}</span>
            <select
              aria-label={t("media_tools.cookies_aria")}
              value={settings.cookiesFromBrowser}
              onChange={(e) =>
                // A profile belongs to the browser it was chosen for.
                onChange({
                  ...settings,
                  cookiesFromBrowser: e.target.value as CookiesFromBrowser,
                  cookiesProfile: null,
                })
              }
            >
              <option value="chrome">{t("media_tools.cookies_options.chrome")}</option>
              <option value="brave">{t("media_tools.cookies_options.brave")}</option>
              <option value="edge">{t("media_tools.cookies_options.edge")}</option>
              <option value="firefox">{t("media_tools.cookies_options.firefox")}</option>
              <option value="none">{t("media_tools.cookies_options.none")}</option>
            </select>
          </label>
          <p className="hint">
            <Trans
              i18nKey="media_tools.cookies_hint"
              t={t}
              components={{
                strong: <strong />,
                code: <code />,
                a: (
                  <a
                    href="https://github.com/yt-dlp/yt-dlp/issues/10927"
                    target="_blank"
                    rel="noopener noreferrer"
                  />
                ),
              }}
            />
          </p>
          <label className="field checkbox">
            <input
              type="checkbox"
              checked={settings.ytDlpIgnoreConfig}
              aria-describedby="ytdlp-ignore-config-hint"
              onChange={(e) =>
                onChange({ ...settings, ytDlpIgnoreConfig: e.target.checked })
              }
            />
            <span>{t("media_tools.ytdlp_ignore_config_label")}</span>
          </label>
          <p className="hint" id="ytdlp-ignore-config-hint">
            {t("media_tools.ytdlp_ignore_config_hint")}
          </p>
          <label className="field" data-prefs-focus="download-interval">
            <span>{t("media_tools.download_interval_label")}</span>
            <input
              type="number"
              min={1}
              max={300}
              step={1}
              aria-label={t("media_tools.download_interval_aria")}
              value={Math.max(1, Math.round(settings.downloadMinIntervalMs / 1000))}
              onChange={(e) => {
                const secs = Number(e.target.value);
                if (!Number.isFinite(secs)) return;
                const clamped = Math.min(300, Math.max(1, Math.round(secs)));
                onChange({
                  ...settings,
                  downloadMinIntervalMs: clamped * 1000,
                });
              }}
            />
          </label>
          <p className="hint">
            <Trans
              i18nKey="media_tools.download_interval_hint"
              t={t}
              components={{ strong: <strong /> }}
            />
          </p>
          <label className="field">
            <span>{t("media_tools.download_jitter_label")}</span>
            <input
              type="number"
              min={0}
              max={120}
              step={1}
              aria-label={t("media_tools.download_jitter_aria")}
              value={Math.max(0, Math.round(settings.downloadJitterMs / 1000))}
              onChange={(e) => {
                const secs = Number(e.target.value);
                if (!Number.isFinite(secs)) return;
                const clamped = Math.min(120, Math.max(0, Math.round(secs)));
                onChange({
                  ...settings,
                  downloadJitterMs: clamped * 1000,
                });
              }}
            />
          </label>
          <p className="hint">{t("media_tools.download_jitter_hint")}</p>
        </div>
      </details>

      {showPowerAdvanced ? (
        <>
      <p className="settings-section-title">{t("section.speakers")}</p>
      <label
        className="field checkbox"
        style={
          settings.exportWebVtt && speakersAllowedForLanguage(settings.language)
            ? undefined
            : { opacity: 0.55 }
        }
      >
        <input
          type="checkbox"
          checked={settings.labelSpeakers}
          disabled={
            !settings.exportWebVtt || !speakersAllowedForLanguage(settings.language)
          }
          aria-describedby="label-speakers-hint"
          onChange={(e) =>
            onChange({ ...settings, labelSpeakers: e.target.checked })
          }
        />
        <span>{t("output.label_speakers_label")}</span>
      </label>
      <p className="hint" id="label-speakers-hint">
        {t("output.label_speakers_hint")}
      </p>
      {!settings.exportWebVtt ? (
        <p className="hint">{t("output.label_speakers_needs_vtt")}</p>
      ) : null}
      {settings.exportWebVtt && !speakersAllowedForLanguage(settings.language) ? (
        <p className="hint hint--warn">{t("output.label_speakers_needs_en")}</p>
      ) : null}

      <p className="settings-section-title">{t("section.diarize")}</p>
      <p className="hint">{t("output.diarize_intro")}</p>
      <label
        className="field checkbox"
        style={diarizeBlock(settings) ? { opacity: 0.55 } : undefined}
      >
        <input
          type="checkbox"
          checked={settings.diarizeSpeakers}
          disabled={diarizeBlock(settings) !== null}
          aria-describedby="diarize-speakers-hint"
          onChange={(e) =>
            onChange({ ...settings, diarizeSpeakers: e.target.checked })
          }
        />
        <span>{t("output.diarize_speakers_label")}</span>
      </label>
      <p className="hint" id="diarize-speakers-hint">
        {t("output.diarize_speakers_hint")}
      </p>
      {!settings.exportWebVtt ? (
        <p className="hint">{t("output.diarize_needs_vtt")}</p>
      ) : null}
      {!settings.hfToken.trim() ? (
        <p className="hint hint--warn">{t("output.diarize_needs_token")}</p>
      ) : null}
      {!settings.diarizePythonPath?.trim() ? (
        <p className="hint hint--warn">{t("output.diarize_needs_python")}</p>
      ) : null}

      <label className="field">
        <span>{t("output.hf_token_label")}</span>
        <input
          type="password"
          autoComplete="off"
          value={settings.hfToken}
          placeholder="hf_…"
          onChange={(e) => {
            const hfToken = e.target.value;
            onChange({
              ...settings,
              hfToken,
              diarizeSpeakers:
                settings.diarizeSpeakers &&
                Boolean(hfToken.trim()) &&
                Boolean(settings.diarizePythonPath?.trim()),
            });
          }}
        />
      </label>
      <p className="hint">
        <Trans
          i18nKey="output.hf_token_hint"
          t={t}
          components={{
            a1: (
              <a
                href="https://huggingface.co/settings/tokens"
                target="_blank"
                rel="noopener noreferrer"
              />
            ),
            a2: (
              <a
                href="https://huggingface.co/pyannote/speaker-diarization-3.1"
                target="_blank"
                rel="noopener noreferrer"
              />
            ),
          }}
        />
      </p>

      <label className="field">
        <span>{t("output.diarize_python_label")}</span>
        <input
          type="text"
          value={settings.diarizePythonPath ?? ""}
          placeholder={t("output.diarize_python_placeholder")}
          onChange={(e) => {
            const diarizePythonPath = e.target.value.trim() ? e.target.value : null;
            onChange({
              ...settings,
              diarizePythonPath,
              diarizeSpeakers:
                settings.diarizeSpeakers &&
                Boolean(settings.hfToken.trim()) &&
                Boolean(diarizePythonPath?.trim()),
            });
          }}
        />
      </label>
      <label className="field">
        <span>{t("output.diarize_script_label")}</span>
        <input
          type="text"
          value={settings.diarizeScriptPath ?? ""}
          placeholder={t("output.diarize_script_placeholder")}
          onChange={(e) =>
            onChange({
              ...settings,
              diarizeScriptPath: e.target.value.trim() ? e.target.value : null,
            })
          }
        />
      </label>
      <label className="field">
        <span>{t("output.diarize_fail_policy_label")}</span>
        <select
          value={settings.diarizeFailPolicy}
          onChange={(e) =>
            onChange({
              ...settings,
              diarizeFailPolicy: e.target.value as "keepTranscript" | "failJob",
            })
          }
        >
          <option value="keepTranscript">
            {t("output.diarize_fail_keep")}
          </option>
          <option value="failJob">{t("output.diarize_fail_job")}</option>
        </select>
      </label>

      <p className="settings-section-title">{t("section.brief")}</p>
      <p className="hint">{t("brief.intro")}</p>
      <label className="field">
        <span>{t("brief.provider_label")}</span>
        <select
          data-testid="brief-provider"
          value={settings.briefProvider}
          onChange={(e) =>
            onChange({ ...settings, briefProvider: e.target.value as BriefProviderKind })
          }
        >
          <option value="none">{t("brief.provider_none")}</option>
          <option value="gemini">{t("brief.provider_gemini")}</option>
          <option value="openaiCompatible">{t("brief.provider_openai")}</option>
        </select>
      </label>
      {settings.briefProvider === "openaiCompatible" ? (
        <BriefServiceFields settings={settings} onChange={onChange} />
      ) : null}
      <label className="field">
        <span>{t("brief.mode_label")}</span>
        <select
          value={settings.briefDocMode}
          onChange={(e) =>
            onChange({
              ...settings,
              briefDocMode: e.target.value as "fdd" | "brief",
            })
          }
        >
          <option value="brief">{t("brief.mode_brief")}</option>
          <option value="fdd">{t("brief.mode_fdd")}</option>
        </select>
        <p className="hint">{t("brief.mode_hint")}</p>
      </label>
      {settings.briefProvider === "gemini" ? (
      <>
      <label className="field">
        <span>{t("brief.profile_label")}</span>
        <select
          value={settings.briefModelProfile}
          onChange={(e) =>
            onChange({
              ...settings,
              briefModelProfile: e.target.value as "fast" | "accurate",
            })
          }
        >
          <option value="fast">{t("brief.profile_fast")}</option>
          <option value="accurate">{t("brief.profile_accurate")}</option>
        </select>
        {settings.briefModelProfile === "accurate" && settings.briefDocMode === "fdd" && (
          <p className="hint">{t("brief.profile_accurate_hint")}</p>
        )}
      </label>
      <label className="field">
        <span>{t("brief.model_label")}</span>
        <input
          type="text"
          value={settings.briefModel}
          placeholder="gemini-3.1-flash-lite"
          onChange={(e) => onChange({ ...settings, briefModel: e.target.value })}
        />
        <p className="hint">{t("brief.model_hint")}</p>
      </label>
      {settings.briefModelProfile === "accurate" && (
        <label className="field">
          <span>{t("brief.model_accurate_label")}</span>
          <input
            type="text"
            value={settings.briefModelAccurate}
            placeholder="gemini-3.1-flash"
            onChange={(e) => onChange({ ...settings, briefModelAccurate: e.target.value })}
          />
          <p className="hint">{t("brief.model_accurate_hint")}</p>
        </label>
      )}
      </>
      ) : null}
      <label className="field checkbox">
        <input
          type="checkbox"
          data-testid="brief-crop-participant-panel"
          checked={settings.briefCropParticipantPanel}
          onChange={(e) =>
            onChange({ ...settings, briefCropParticipantPanel: e.target.checked })
          }
        />
        <span>{t("brief.crop_panel_label")}</span>
      </label>
      <label className="field">
        <span>{t("brief.fail_policy_label")}</span>
        <select
          value={settings.briefFailPolicy}
          onChange={(e) =>
            onChange({
              ...settings,
              briefFailPolicy: e.target.value as "keepTranscript" | "failJob",
            })
          }
        >
          <option value="keepTranscript">{t("brief.fail_keep")}</option>
          <option value="failJob">{t("brief.fail_job")}</option>
        </select>
      </label>
      {settings.briefProvider === "gemini" ? (
        <>
          <p className="hint">{t("brief.cost_hint")}</p>
          <p className="hint">{t("brief.privacy_note")}</p>
        </>
      ) : null}

      <p className="settings-section-title">{t("section.other")}</p>
      <label className="field checkbox">
        <input
          type="checkbox"
          checked={settings.recursiveFolderScan}
          onChange={(e) =>
            onChange({ ...settings, recursiveFolderScan: e.target.checked })
          }
        />
        <span>{t("recursive_scan")}</span>
      </label>

      {/* REST API server. Developer-facing (tokens/ports/Swagger) — kept in
          English deliberately; localizing it adds little for the audience. */}
      <div data-prefs-focus="api-server" id="prefs-focus-api-server">
      <p className="settings-section-title">REST API</p>
      <p className="hint">
        Local HTTP server on 127.0.0.1 for submitting jobs from another service.
        Off by default. Full reference: <code>docs/API.md</code>.
      </p>
      <label className="field checkbox">
        <input
          type="checkbox"
          data-testid="api-server-toggle"
          checked={settings.apiServer.enabled}
          onChange={(e) =>
            onChange({
              ...settings,
              apiServer: { ...settings.apiServer, enabled: e.target.checked },
            })
          }
        />
        <span>Enable REST API server</span>
      </label>
      {settings.apiServer.enabled ? (
        <div className="api-server-block">
          {apiInfo ? (
            <p className="api-server-status" data-testid="api-server-status-line">
              <span
                className={
                  apiInfo.running
                    ? "api-server-pip api-server-pip--on"
                    : "api-server-pip"
                }
                aria-hidden
              />
              <span
                className={
                  apiInfo.running ? "api-server-status--on" : "api-server-status--off"
                }
              >
                {apiInfo.running ? `Running on ${apiInfo.baseUrl}` : "Stopped"}
              </span>
              {apiInfo.running ? (
                <a
                  className="api-server-docs-link"
                  href={`${apiInfo.baseUrl}/v1/docs`}
                  target="_blank"
                  rel="noreferrer"
                >
                  Swagger UI ↗
                </a>
              ) : null}
            </p>
          ) : null}

          <label className="field">
            <span>Port</span>
            <input
              type="text"
              inputMode="numeric"
              data-testid="api-server-port"
              value={String(settings.apiServer.port)}
              onChange={(e) => {
                const n = parseInt(e.target.value.replace(/\D/g, ""), 10);
                onChange({
                  ...settings,
                  apiServer: {
                    ...settings.apiServer,
                    port: Number.isFinite(n) ? Math.min(n, 65535) : 0,
                  },
                });
              }}
              placeholder="8788"
            />
          </label>

          <label className="field">
            <span>{t("rest.webhook_hosts_label")}</span>
            <textarea
              className="mono"
              rows={3}
              spellCheck={false}
              data-testid="api-server-webhook-hosts"
              aria-describedby="api-server-webhook-hosts-hint"
              value={(settings.apiServer.webhookAllowedHosts ?? []).join("\n")}
              onChange={(e) =>
                onChange({
                  ...settings,
                  apiServer: {
                    ...settings.apiServer,
                    webhookAllowedHosts: e.target.value.split("\n"),
                  },
                })
              }
              placeholder="hooks.example.com"
            />
          </label>
          <p className="hint" id="api-server-webhook-hosts-hint">
            {t("rest.webhook_hosts_hint")}
          </p>

          <label className="field">
            <span>{t("rest.allowed_folders_label")}</span>
            <textarea
              className="mono"
              rows={3}
              spellCheck={false}
              data-testid="api-server-allowed-folders"
              aria-describedby="api-server-allowed-folders-hint"
              value={(settings.apiServer.allowedFolders ?? []).join("\n")}
              onChange={(e) =>
                onChange({
                  ...settings,
                  apiServer: {
                    ...settings.apiServer,
                    allowedFolders: e.target.value.split("\n"),
                  },
                })
              }
              placeholder="D:\Recordings"
            />
          </label>
          <p className="hint" id="api-server-allowed-folders-hint">
            {t("rest.allowed_folders_hint")}
          </p>

          {settings.apiServer.bearerToken ? (
            <label className="field">
              <span>Bearer token</span>
              <div className="row-gap">
                <input
                  className="mono"
                  type={tokenShown ? "text" : "password"}
                  readOnly
                  data-testid="api-server-token"
                  value={settings.apiServer.bearerToken}
                  onFocus={(e) => e.currentTarget.select()}
                />
                <button type="button" onClick={() => setTokenShown((v) => !v)}>
                  {tokenShown ? "Hide" : "Show"}
                </button>
                <button type="button" onClick={() => void handleCopyToken()}>
                  {tokenCopied ? "Copied ✓" : "Copy"}
                </button>
              </div>
              <p className="hint">
                Send as <code>Authorization: Bearer &lt;token&gt;</code>.
              </p>
            </label>
          ) : (
            <p className="hint">Token is generated when you first apply the server.</p>
          )}

          <div className="queue-toolbar">
            <button
              type="button"
              className="primary"
              data-testid="api-server-apply"
              disabled={apiBusy}
              onClick={() => void handleApiApply()}
            >
              {apiBusy ? "Applying…" : "Apply / restart server"}
            </button>
            <button
              type="button"
              disabled={apiBusy}
              onClick={() => void handleApiRegenerate()}
            >
              Regenerate token
            </button>
          </div>

          {apiMsg ? <p className="hint">{apiMsg}</p> : null}
          {apiErr ? <p className="hint hint--warn">{apiErr}</p> : null}
        </div>
      ) : null}
      </div>
        </>
      ) : null}
        </>
      ) : null}

      {!embeddedInSheet ? (
        <button type="button" className="primary" disabled={saving} onClick={onSave}>
          {saving ? t("btn_saving") : t("btn_save")}
        </button>
      ) : null}
    </section>
  );
}
