import i18next from "i18next";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { OnboardingWizard } from "./components/OnboardingWizard";
import { HelpSheet } from "./components/HelpSheet";
import { PreferencesSheet } from "./components/PreferencesSheet";
import { QueuePanel } from "./components/QueuePanel";
import { SettingsScreen, type SettingFocus } from "./components/shell/SettingsScreen";
import type { Blocker, FixTarget } from "./lib/addInput";
import { useFieldSaves, type SettingsChange } from "./lib/fieldSaves";
import { useComponents } from "./lib/useComponents";
import { ReadinessPanel } from "./components/ReadinessPanel";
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
import type { PrefsDepth, PrefsFocus, PrefsTarget } from "./types/preferences";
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
  const [prefsDraft, setPrefsDraft] = useState<AppSettings>(defaultAppSettings);
  const [deps, setDeps] = useState<DependencyReport | null>(null);
  const [settingsHydrated, setSettingsHydrated] = useState(false);
  const [prefsOpen, setPrefsOpen] = useState(false);
  const [prefsDepth, setPrefsDepth] = useState<PrefsDepth>("essentials");
  const [prefsFocus, setPrefsFocus] = useState<PrefsFocus>(null);
  const [wizardOpen, setWizardOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [saving, setSaving] = useState(false);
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
        setPrefsDraft((draft) => withApiToken(draft, info.bearerToken));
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
        setPrefsDraft((draft) =>
          forgetUnreadMarks(withApiToken(draft, snapshot.apiServer.bearerToken), snapshot),
        );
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
        // Unsaved edits of the old window stay; the changed fields follow.
        setPrefsDraft((draft) =>
          forgetUnreadMarks(
            withApiToken({ ...draft, ...patch }, next.apiServer.bearerToken),
            next,
          ),
        );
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

  /** A Preferences Save is being written; the draft is not confirmed yet. */
  const [savingDraft, setSavingDraft] = useState(false);
  const prefsDirty = useMemo(
    () => savingDraft || JSON.stringify(prefsDraft) !== JSON.stringify(settings),
    [savingDraft, prefsDraft, settings],
  );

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
    setPrefsDraft(next);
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
          const change = (fresh: AppSettings) => ({ ...fresh, geminiModel: newModel });
          // Preferences may have been opened while the check ran.
          setPrefsDraft(change);
          const updated = change(settingsRef.current);
          applySettings(updated);
          void writeSettings(updated);
          setToast(
            `Gemini model "${oldModel}" is deprecated → switched to "${newModel}". Check Settings → Vision.`,
          );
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
    if (target === "setup") return openPreferences({ depth: "essentials" });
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
    openPreferences(target);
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

  async function handleSave(): Promise<boolean> {
    const previous = settingsRef.current;
    setSaving(true);
    setSavingDraft(true);
    setToast(null);
    // Commit before the write: whatever changes settings while it runs must
    // build on what is being saved, or it would overwrite it.
    const draft = applySettings(prefsDraft);
    const revision = settingsRevision.current;
    const ok = await writeSettings(draft);
    // Roll back unless something newer was built on the draft meanwhile.
    if (!ok && settingsRevision.current === revision) applySettings(previous);
    setSaving(false);
    setSavingDraft(false);
    setToast(saveToast(ok));
    if (ok) {
      await refreshDeps(settingsRef.current);
      // Preferences Save must also start/stop the REST server — otherwise
      // enabling the checkbox and pressing Save leaves the API off until
      // the separate "Apply / restart server" button is used.
      await reconcileApiServer();
    }
    return ok;
  }

  async function saveAndRefresh(next: AppSettings) {
    const updated = applySettings(next);
    setSaving(true);
    setToast(null);
    const ok = await writeSettings(updated);
    setSaving(false);
    setToast(saveToast(ok));
    if (ok) await refreshDeps(updated);
    return ok;
  }

  async function persistSettings(next: AppSettings) {
    if (await saveAndRefresh(next)) await reconcileApiServer();
  }

  /** The notice about browser cookies is saved as read, so it does not return. */
  async function acknowledgeCookiesNotice() {
    const read = (fresh: AppSettings) => ({ ...fresh, cookiesAutoNotice: false });
    setPrefsDraft(read);
    await saveAndRefresh(read(settingsRef.current));
  }

  /** Saves the server settings only; other edits stay in the draft. */
  async function applyApiSettings(draft: AppSettings) {
    const token = settingsRef.current.apiServer.bearerToken;
    setPrefsDraft((current) => withApiToken(current, token));
    const own = withApiToken({ ...settingsRef.current, apiServer: draft.apiServer }, token);
    if (!(await saveAndRefresh(own))) throw new Error(saveToast(false));
    return runApiOperation(apiServerApply);
  }

  async function regenerateApiToken() {
    if (!canSaveRef.current) throw new Error(saveToast(false));
    await runApiOperation(apiServerRegenerateToken);
  }

  /** Operations that wait (downloads, system calls) say what they change instead
   * of handing over a snapshot: they end long after the render that started them.
   * The change also goes into the Preferences draft, keeping the user's unsaved
   * edits there. */
  async function persistChange(change: (fresh: AppSettings) => AppSettings) {
    setPrefsDraft(change);
    await persistSettings(change(settingsRef.current));
  }

  async function finishOnboarding() {
    const next = { ...settingsRef.current, onboardingCompleted: true };
    applySettings(next);
    setSaving(true);
    setToast(null);
    const ok = await writeSettings(next);
    setSaving(false);
    setToast(saveToast(ok));
    if (ok) await refreshDeps(next);
    setWizardOpen(false);
  }

  const openPreferences = useCallback((target?: PrefsTarget) => {
    setPrefsDraft(settingsRef.current);
    setPrefsDepth(target?.depth ?? "essentials");
    setPrefsFocus(target?.focus ?? null);
    setPrefsOpen(true);
    setWizardOpen(false);
    setHelpOpen(false);
  }, []);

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
    setPrefsOpen(false);
    setWizardOpen(false);
    setHelpOpen(false);
  }

  /** Open the settings on one field: shown, highlighted and focused. */
  function focusSetting(key: SettingFocus["key"]) {
    openSettings();
    focusTurn.current += 1;
    setSettingFocus({ key, turn: focusTurn.current });
  }

  const openHelp = useCallback(() => {
    setHelpOpen(true);
    setPrefsOpen(false);
    setWizardOpen(false);
  }, []);

  const closePreferences = useCallback(() => {
    setPrefsOpen(false);
    setPrefsFocus(null);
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

      {/* QueuePanel stays mounted under the Preferences sheet so jobs, log,
          and Tauri listeners survive opening Preferences. */}
      <main className="main-workspace" data-view={view}>
        {/* Not under the old window: two sets of the same fields would be one too many. */}
        {view === "settings" && !prefsOpen ? (
          <SettingsScreen
            settings={settings}
            saves={fieldSaves}
            focus={settingFocus}
            documentsPath={documentsPath}
            onBack={() => {
              backFromSettings.current = true;
              setView("queue");
            }}
            onOpenOld={() => openPreferences()}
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
          onOpenEngineSettings={() => openPreferences({ depth: "engine" })}
          onPersistSettings={(next) => {
            setPrefsDraft(withApiToken(next, settingsRef.current.apiServer.bearerToken));
            return persistSettings(next);
          }}
        />
      </main>

      <PreferencesSheet
        open={prefsOpen}
        depth={prefsDepth}
        focus={prefsFocus}
        onDepthChange={(d) => {
          setPrefsDepth(d);
          setPrefsFocus(null);
        }}
        onClose={closePreferences}
        onDiscard={() => setPrefsDraft(settings)}
        dirty={prefsDirty}
        settings={prefsDraft}
        onChange={setPrefsDraft}
        onSave={handleSave}
        apiInfo={apiInfo}
        onApplyApiSettings={applyApiSettings}
        onRegenerateApiToken={regenerateApiToken}
        onPersistChange={persistChange}
        onRefreshReadiness={() => void refreshDeps(prefsDraft)}
        onLanguageChange={(lang) =>
          setPrefsDraft((current) => ({ ...current, uiLanguage: lang }))
        }
        saving={saving}
      />

      <HelpSheet
        open={helpOpen}
        onClose={() => setHelpOpen(false)}
        onOpenPreferences={openSettings}
        onOpenSetting={focusSetting}
        onOpenSetup={() => {
          setHelpOpen(false);
          setWizardOpen(true);
        }}
      />

      <OnboardingWizard
        open={wizardOpen}
        settings={settings}
        documentsPath={documentsPath}
        patchSettings={(partial) => applySettings({ ...settingsRef.current, ...partial })}
        persistSettings={persistChange}
        refreshReadiness={() => void refreshDeps(settingsRef.current)}
        onOpenSettings={() => openPreferences()}
        onFinish={() => void finishOnboarding()}
        onClose={() => setWizardOpen(false)}
      />
    </div>
  );
}
