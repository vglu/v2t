import i18next from "i18next";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { QueuePanel } from "./components/QueuePanel";
import type { SettingFocus } from "./components/shell/SettingsScreen";
import { HelpSheet, LazyBoundary, preloadScreens, SettingsScreen } from "./lazyScreens";
import type { Blocker, FixTarget } from "./lib/addInput";
import { CLOUD_FIELD, switchToGroq } from "./lib/cloudService";
import { useFieldSaves, type SettingsChange } from "./lib/fieldSaves";
import { useComponents } from "./lib/useComponents";
import { ReadinessPanel } from "./components/ReadinessPanel";
import { HeldCloseNotice } from "./components/HeldCloseNotice";
import { CookiesAutoNotice, SettingsLoadError, UnreadSecretsNotice } from "./components/SettingsNotices";
import { SUPPORTED_LANGUAGES, type SupportedLanguage } from "./i18n";
import {
  apiServerApply,
  apiServerRegenerateToken,
  checkDependencies,
  defaultDocumentsDir,
  getApiServerInfo,
  getAppVersion,
  loadSettings,
  saveSettings,
  validateGeminiModel,
  type ApiServerInfo,
} from "./lib/invokeSafe";
import { applyAppearance } from "./lib/appearance";
import type { PrefsTarget } from "./types/preferences";
import {
  defaultAppSettings,
  type AppSettings,
  type DependencyReport,
  type ModelValidationResult,
  type UiLanguage,
} from "./types/settings";
import "./App.css";

/** Resolve `uiLanguage = "auto"` to a concrete supported locale by reading
 * the OS / browser locale and stripping the region suffix (e.g. `uk-UA` →
 * `uk`). Falls back to English when the OS locale is not in our catalog. */
function resolveAutoLanguage(): SupportedLanguage {
  const raw =
    typeof navigator !== "undefined" && typeof navigator.language === "string"
      ? navigator.language
      : "en";
  const short = (raw.split("-")[0] ?? "en").toLowerCase();
  return (SUPPORTED_LANGUAGES as readonly string[]).includes(short)
    ? (short as SupportedLanguage)
    : "en";
}

/** A secret just saved with a value is known again: from then on an empty value
 * means "delete" for it. */
function forgetUnreadMarks(target: AppSettings, saved: AppSettings): AppSettings {
  const kept = target.unreadSecrets?.filter(
    (slot) => !(slot === "apiBearerToken" ? saved.apiServer.bearerToken : saved[slot]).trim(),
  );
  if (kept?.length === target.unreadSecrets?.length) return target;
  return { ...target, unreadSecrets: kept };
}

function withApiToken(settings: AppSettings, bearerToken: string): AppSettings {
  if (settings.apiServer.bearerToken === bearerToken) return settings;
  return { ...settings, apiServer: { ...settings.apiServer, bearerToken } };
}

/** Compact header switcher options. No flag emoji: Windows draws them as two small letters. */
const HEADER_LANG_OPTIONS: ReadonlyArray<{ value: UiLanguage; label: string }> = [
  { value: "auto", label: "Auto" },
  { value: "en", label: "EN" },
  { value: "uk", label: "UK" },
  { value: "ru", label: "RU" },
  { value: "de", label: "DE" },
  { value: "es", label: "ES" },
  { value: "fr", label: "FR" },
  { value: "pl", label: "PL" },
  { value: "pt", label: "PT" },
];

/** The first thing a run still lacks, or null. */
function lackOf(deps: DependencyReport | null, settings: AppSettings): Blocker | null {
  if (!deps) return "setup";
  if (!deps.ffmpegFound) return "ffmpeg";
  if (!settings.outputDir?.trim()) return "output";
  if (settings.transcriptionMode === "httpApi") return settings.apiKey?.trim() ? null : "apiKey";
  if (settings.transcriptionMode === "browserWhisper") return null;
  return deps.whisperCliFound && deps.whisperModelReady ? null : "whisper";
}

export default function App() {
  const { t } = useTranslation("common");
  const [settings, setSettings] = useState<AppSettings>(defaultAppSettings);
  const [deps, setDeps] = useState<DependencyReport | null>(null);
  const [settingsHydrated, setSettingsHydrated] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [toast, setToast] = useState<string | null>(null);
  const [documentsPath, setDocumentsPath] = useState<string | null>(null);
  const [appVersion, setAppVersion] = useState<string | null>(null);
  const [apiInfo, setApiInfo] = useState<ApiServerInfo | null>(null);
  /** Why the REST server did not start the last time. */
  const [apiError, setApiError] = useState<string | null>(null);
  const logLinesRef = useRef<string[]>([]);
  const prefsButton = useRef<HTMLButtonElement>(null);
  const backFromSettings = useRef(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [retryingLoad, setRetryingLoad] = useState(false);
  /** Latest settings, also for callbacks that outlive the render that made them.
   * Change settings only through `applySettings`, which keeps both in step. */
  const settingsRef = useRef(settings);
  const settingsRevision = useRef(0);
  const applySettings = useCallback(
    (next: AppSettings, token = settingsRef.current.apiServer.bearerToken) => {
      // Syncing just the token must not invalidate a pending Save's rollback.
      if (next !== settingsRef.current) settingsRevision.current += 1;
      const updated = withApiToken(next, token);
      settingsRef.current = updated;
      setSettings(updated);
      return updated;
    },
    [],
  );
  /** False until the stored settings are known. Until then the state holds
   * defaults, and saving them would overwrite the user's file and keys. */
  const canSaveRef = useRef(false);
  // Apply and Regenerate can write settings in Rust. Keep their replies and
  // token updates in the same queue as frontend writes.
  const settingsOperationTail = useRef(Promise.resolve());
  const runSettingsOperation = useCallback(<T,>(operation: () => Promise<T>): Promise<T> => {
    const result = settingsOperationTail.current.then(operation);
    settingsOperationTail.current = result.then(() => undefined, () => undefined);
    return result;
  }, []);
  function runApiOperation(operation: () => Promise<ApiServerInfo>) {
    function syncApiInfo(info: ApiServerInfo) {
      if (info.bearerToken) {
        applySettings(settingsRef.current, info.bearerToken);
      }
      setApiInfo(info);
    }
    return runSettingsOperation(async () => {
      try {
        const info = await operation();
        syncApiInfo(info);
        setApiError(null);
        return info;
      } catch (error) {
        setApiError(error instanceof Error ? error.message : String(error));
        // The token may already be persisted even if the server failed to bind.
        const info = await getApiServerInfo();
        if (info) syncApiInfo(info);
        throw error;
      }
    });
  }
  async function reconcileApiServer() {
    try {
      await runApiOperation(apiServerApply);
    } catch {
      // The settings write succeeded; an explicit Apply reports server errors.
    }
  }
  const writeSettings = useCallback(
    async (next: AppSettings) => {
      if (!canSaveRef.current) return false;
      return runSettingsOperation(async () => {
        const snapshot = withApiToken(next, settingsRef.current.apiServer.bearerToken);
        if (!(await saveSettings(snapshot))) return false;
        applySettings(forgetUnreadMarks(settingsRef.current, snapshot));
        return true;
      });
    },
    [applySettings, runSettingsOperation],
  );
  /** One change of the settings screen: the file is read now and only the named
   * fields are replaced in it (ADR 0002). Throws with the reason. */
  const saveChange = useCallback(
    async (change: SettingsChange) => {
      if (!canSaveRef.current) throw new Error(i18next.t("settings_load.save_blocked", { ns: "common" }));
      const written = await runSettingsOperation(async () => {
        const { invoke } = await import("@tauri-apps/api/core");
        const fresh: AppSettings = {
          ...defaultAppSettings,
          ...(await invoke<AppSettings>("load_settings")),
        };
        const patch = change(fresh);
        const next: AppSettings = {
          ...fresh,
          ...patch,
          // A secret named by the change is meant, even if it was not read.
          unreadSecrets: fresh.unreadSecrets?.filter((slot) => !(slot in patch)),
        };
        await invoke("save_settings", { settings: next });
        const current = settingsRef.current;
        const shown = forgetUnreadMarks({ ...current, ...patch }, next);
        applySettings(shown, next.apiServer.bearerToken);
        return { shown, patch };
      });
      void refreshDeps(written.shown);
      if (written.patch.apiServer) void reconcileApiServer();
    },
    // `reconcileApiServer` and the refs it uses stay the same between renders.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [applySettings, runSettingsOperation],
  );
  const fieldSaves = useFieldSaves(saveChange);

  const refreshDeps = useCallback(async (s: AppSettings) => {
    const r = await checkDependencies({
      ffmpegPath: s.ffmpegPath,
      ytDlpPath: s.ytDlpPath,
      whisperCliPath: s.whisperCliPath,
      transcriptionMode: s.transcriptionMode,
      whisperModel: s.whisperModel,
      whisperModelsDir: s.whisperModelsDir,
    });
    setDeps(r);
    return r;
  }, []);

  const componentsStore = useComponents(() => void refreshDeps(settingsRef.current));
  /** The section of components is on the screen. */
  const [componentsShown, setComponentsShown] = useState(false);
  const [jobRunning, setJobRunning] = useState(false);
  /** A number per "download and get the text": the queue starts once when it can. */
  const [startRequest, setStartRequest] = useState(0);

  /** Read the stored settings. Resolves to false when they could not be read. */
  const hydrate = useCallback(async (): Promise<boolean> => {
    const result = await loadSettings();
    const docDir = await defaultDocumentsDir();
    if (docDir?.trim()) setDocumentsPath(docDir);
    if (result.status === "failed") {
      if (!canSaveRef.current) {
        setLoadError(result.error);
        await refreshDeps(settingsRef.current);
      }
      return false;
    }
    const next: AppSettings = {
      ...defaultAppSettings,
      ...(result.status === "loaded" ? result.settings : {}),
    };
    if (
      next.profileId !== "simple" &&
      next.profileId !== "quality" &&
      next.profileId !== "power" &&
      next.profileId !== "custom"
    ) {
      next.profileId = "custom";
    }
    if (
      !next.outputDir?.trim() &&
      docDir?.trim() &&
      next.onboardingCompleted === false
    ) {
      next.outputDir = docDir;
    }
    canSaveRef.current = true;
    setLoadError(null);
    applySettings(next, next.apiServer.bearerToken);
    await refreshDeps(next);
    setSettingsHydrated(true);
    return true;
  }, [applySettings, refreshDeps]);

  useEffect(() => {
    void hydrate();
  }, [hydrate]);

  async function retryLoad() {
    setRetryingLoad(true);
    setToast(null);
    const ok = await hydrate();
    setRetryingLoad(false);
    if (!ok) return;
    // The REST server could not start at launch without settings.
    await reconcileApiServer();
  }

  // Gemini model validation at startup
  useEffect(() => {
    if (!settingsHydrated) return;
    if (settings.visionMode !== "gemini") return;
    if (!settings.geminiApiKey) return;

    validateGeminiModel(settings.geminiApiKey, settings.geminiModel).then(
      (result: ModelValidationResult | null) => {
        if (!result) return;
        if (!result.isValid && result.suggestedReplacement) {
          const oldModel = settings.geminiModel;
          const newModel = result.suggestedReplacement;
          const updated = { ...settingsRef.current, geminiModel: newModel };
          applySettings(updated);
          void writeSettings(updated);
          setToast(t("toast.gemini_model_replaced", { old: oldModel, new: newModel }));
        }
      },
    );
    // Run once after hydration; model key won't change during session
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [settingsHydrated]);

  // App version (from the bundle) and REST status, both for the settings.
  // Both are best-effort: outside the Tauri runtime they stay null/hidden.
  useEffect(() => {
    void getAppVersion().then(setAppVersion);
    void runSettingsOperation(async () => {
      setApiInfo(await getApiServerInfo());
    });
  }, [runSettingsOperation, settingsHydrated]);

  const blocker = useMemo(
    () => lackOf(deps, settings),
    [deps, settings.outputDir, settings.apiKey, settings.transcriptionMode],
  );
  const readinessComplete = blocker === null;

  /** "Download and get the text": asked of a fresh report, and dropped when it cannot be met. */
  async function getTextAfterDownload(): Promise<Blocker | null> {
    const report = await refreshDeps(settingsRef.current);
    const lack = lackOf(report, settingsRef.current);
    if (lack) return lack;
    setView("queue");
    setStartRequest((n) => n + 1);
    return null;
  }

  function fixLack(target: FixTarget) {
    if (target === "output") return focusSetting("outputDir");
    if (target === "apiKey") return focusSetting("apiKey");
    if (target === "summary") return focusSetting("briefProvider");
    if (target === "setup") return openSettings();
    focusSetting("components");
  }

  /** From a notice: the new screen where it has the field. */
  function openSettingsAt(target?: PrefsTarget) {
    if (!target) return openSettings();
    if (target.focus === "output-dir") return focusSetting("outputDir");
    if (target.focus === "api-credentials") return focusSetting("apiKey");
    if (["ffmpeg", "yt-dlp", "whisper-model"].includes(target.focus ?? "")) {
      return focusSetting("components");
    }
    openSettings();
  }

  // Bridge `settings.uiLanguage` → i18next. Runs after settings hydrate
  // (so the very first render already uses the persisted language) and on
  // any subsequent change from either switcher.
  useEffect(() => {
    if (!settingsHydrated && loadError === null) return;
    const lang = settings.uiLanguage;
    globalThis.__v2tUiLanguage = lang === "auto" ? undefined : lang;
    const target = lang === "auto" ? resolveAutoLanguage() : lang;
    if (i18next.language !== target) {
      void i18next.changeLanguage(target);
    }
  }, [settingsHydrated, loadError, settings.uiLanguage]);

  // Theme and skin of the stored settings. Until they are read, the look
  // remembered by the last launch (set by index.html) stays.
  useEffect(() => {
    if (!settingsHydrated) return;
    return applyAppearance(settings.uiTheme, settings.uiSkin);
  }, [settingsHydrated, settings.uiTheme, settings.uiSkin]);

  // Persist immediately when language changes — both switchers (header +
  // Settings) call this. Language is a meta-setting, sticky-on-click feels
  // right; user shouldn't have to press the Settings panel's Save button.
  const handleLanguageChange = useCallback(
    async (next: UiLanguage) => {
      await persistSettings({ ...settingsRef.current, uiLanguage: next });
    },
    [],
  );

  function saveToast(ok: boolean): string {
    if (ok) return t("toast.saved");
    return canSaveRef.current ? t("toast.save_failed") : t("settings_load.save_blocked");
  }

  async function saveAndRefresh(next: AppSettings) {
    const updated = applySettings(next);
    setToast(null);
    const ok = await writeSettings(updated);
    setToast(saveToast(ok));
    if (ok) await refreshDeps(updated);
    return ok;
  }

  async function persistSettings(next: AppSettings) {
    if (await saveAndRefresh(next)) await reconcileApiServer();
  }

  /** The notice about browser cookies is saved as read, so it does not return. */
  async function acknowledgeCookiesNotice() {
    await saveAndRefresh({ ...settingsRef.current, cookiesAutoNotice: false });
  }

  async function regenerateApiToken() {
    if (!canSaveRef.current) throw new Error(saveToast(false));
    await runApiOperation(apiServerRegenerateToken);
  }

  const [view, setView] = useState<"queue" | "settings">("queue");
  // The screen goes away with the focus on it: give the focus back to the button that opened it.
  useEffect(() => {
    if (view === "queue" && backFromSettings.current) {
      backFromSettings.current = false;
      prefsButton.current?.focus();
    }
  }, [view]);
  const [settingFocus, setSettingFocus] = useState<SettingFocus | null>(null);
  const focusTurn = useRef(0);

  /** The settings screen, with nothing in the way of it. */
  function openSettings() {
    setView("settings");
    setSettingFocus(null);
    setHelpOpen(false);
  }

  /** Open the settings on one field: shown, highlighted and focused. */
  function focusSetting(key: SettingFocus["key"]) {
    openSettings();
    focusTurn.current += 1;
    setSettingFocus({ key, turn: focusTurn.current });
  }

  /** Help stays mounted once opened, as it was before it loaded lazily (card 128). */
  const [helpUsed, setHelpUsed] = useState(false);
  const openHelp = useCallback(() => {
    setHelpUsed(true);
    setHelpOpen(true);
  }, []);

  // Settings and help are not needed for the first paint: fetch their chunks
  // right after it, so opening them does not wait (card 128).
  useEffect(() => {
    const timer = setTimeout(() => void preloadScreens().catch(() => undefined), 0);
    return () => clearTimeout(timer);
  }, []);

  return (
    <div className="app-root">
      <header className="app-header">
        <div className="app-brand">
          <span className="brand-wave" aria-hidden>
            <i /><i /><i /><i /><i />
          </span>
          <h1>Video to Text</h1>
        </div>
        <div className="app-header-actions">
          <select
            className="app-lang-select"
            data-testid="header-language-switcher"
            aria-label={t("header.lang_aria")}
            title={t("header.lang_aria")}
            value={settings.uiLanguage}
            onChange={(e) => void handleLanguageChange(e.target.value as UiLanguage)}
          >
            {HEADER_LANG_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
          <button
            type="button"
            className="ghost"
            ref={prefsButton}
            data-testid="open-preferences-header"
            aria-current={view === "settings" ? "page" : undefined}
            onClick={() => openSettings()}
          >
            {t("preferences.open")}
          </button>
          <button
            type="button"
            className="ghost"
            data-testid="open-help"
            onClick={() => openHelp()}
            title={t("header.help_title")}
            aria-label={t("header.help_aria")}
          >
            {t("header.help_label")}
          </button>
        </div>
      </header>

      {loadError !== null ? (
        <SettingsLoadError
          details={loadError}
          retrying={retryingLoad}
          onRetry={() => void retryLoad()}
        />
      ) : null}
      <UnreadSecretsNotice secrets={settings.unreadSecrets} />
      {settings.cookiesAutoNotice ? (
        <CookiesAutoNotice onDismiss={() => void acknowledgeCookiesNotice()} />
      ) : null}

      <ReadinessPanel
        report={deps}
        documentsPath={documentsPath}
        settings={{
          outputDir: settings.outputDir,
          apiKey: settings.apiKey,
          transcriptionMode: settings.transcriptionMode,
          whisperCliPath: settings.whisperCliPath,
        }}
        onOpenPreferences={openSettingsAt}
        onGoToField={view === "settings" ? focusSetting : undefined}
        hideWhenReady={view === "settings"}
        componentsShown={view === "settings" && componentsShown}
        downloads={componentsStore}
      />

      {toast ? (
        <div className="toast" role="status" aria-live="polite">
          {toast}
        </div>
      ) : null}

      {/* QueuePanel stays mounted under the settings screen so jobs, log,
          and Tauri listeners survive opening it. */}
      <main className="main-workspace" data-view={view}>
        {view === "settings" ? (
          <LazyBoundary>
          <SettingsScreen
            settings={settings}
            saves={fieldSaves}
            focus={settingFocus}
            documentsPath={documentsPath}
            onBack={() => {
              backFromSettings.current = true;
              setView("queue");
            }}
            onGo={focusSetting}
            rest={{
              info: apiInfo,
              error: apiError,
              appVersion,
              onRestart: () => runApiOperation(apiServerApply),
              onRegenerate: regenerateApiToken,
            }}
            logLines={() => logLinesRef.current}
            components={{
              store: componentsStore,
              deps,
              jobRunning,
              onGetText: getTextAfterDownload,
              onShown: setComponentsShown,
            }}
          />
          </LazyBoundary>
        ) : null}
        <QueuePanel
          logLinesRef={logLinesRef}
          settings={settings}
          readinessComplete={readinessComplete}
          settingsReady={settingsHydrated}
          startRequest={startRequest}
          onBusyChange={setJobRunning}
          ytDlpAvailable={deps?.ytDlpFound ?? false}
          blocker={blocker}
          onFix={fixLack}
          onOpenOutputSettings={() => focusSetting("outputDir")}
          onOpenSetting={focusSetting}
          components={componentsStore}
          onOpenEngineSettings={() => focusSetting("transcriptionMode")}
          onSwitchToGroq={() =>
            // The key is cleared in the same save; the field then asks for the new one.
            void fieldSaves
              .save(CLOUD_FIELD, "groq", switchToGroq)
              .then(() => focusSetting("apiKey"))
          }
          onPersistSettings={persistSettings}
        />
      </main>

      <HeldCloseNotice />

      {helpOpen || helpUsed ? (
        <LazyBoundary>
          <HelpSheet
            open={helpOpen}
            onClose={() => setHelpOpen(false)}
            onOpenPreferences={openSettings}
            onOpenSetting={focusSetting}
          />
        </LazyBoundary>
      ) : null}
    </div>
  );
}
