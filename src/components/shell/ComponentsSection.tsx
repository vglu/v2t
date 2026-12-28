/** The body of the screen of components (cards 115, 215). */
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { Blocker } from "../../lib/addInput";
import {
  componentState,
  failureKey,
  isRequiredComponent,
  isRequiredModel,
  memoryMb,
  neededDownloads,
  purposeKey,
  RECOMMENDED_MODEL,
  SPEAKERS,
  toMb,
  VAD_ID,
  WHISPER_CLI,
  WHISPER_VULKAN,
  type ComponentState,
} from "../../lib/componentsView";
import { isProbablyWindows } from "../../lib/platform";
import type { SettingKey } from "../../lib/settingsFocus";
import { keyOf, type ComponentsStore } from "../../lib/useComponents";
import type { ComponentStatus } from "../../types/components";
import type { MemoryAdvice, ModelStatus } from "../../types/models";
import type { AppSettings, DependencyReport } from "../../types/settings";

export type ComponentsProps = {
  store: ComponentsStore;
  deps: DependencyReport | null;
  /** A record is being worked on: nothing in use is replaced meanwhile. */
  jobRunning: boolean;
  /** Everything asked for was downloaded: on to the text, or else what is still missing. */
  onGetText: () => Promise<Blocker | null>;
};

type Props = ComponentsProps & {
  settings: AppSettings;
  onGo: (key: SettingKey) => void;
  onChooseModel: (id: string) => void;
};

/** The technical names, as a note under the plain words. */
const TECHNICAL = {
  "yt-dlp": "yt-dlp",
  deno: "Deno",
  ffmpeg: "ffmpeg, ffprobe",
  "whisper-cli": "whisper-cli",
  [WHISPER_VULKAN]: "whisper-cli (Vulkan)",
  [VAD_ID]: "Silero VAD",
  [SPEAKERS]: "sherpa-onnx, pyannote, WeSpeaker",
} as const;
type Named =
  | "yt-dlp"
  | "deno"
  | "ffmpeg"
  | "whisper-cli"
  | "whisper-cli-vulkan"
  | "silero-vad"
  | "speakers";
const PATH_FIELD: Partial<Record<string, "ytDlpPath" | "ffmpegPath" | "whisperCliPath">> = {
  "yt-dlp": "ytDlpPath",
  ffmpeg: "ffmpegPath",
  [WHISPER_CLI]: "whisperCliPath",
};
/** ADR 0006: the builds of whisper-cli in the manifest, shown in the group of speech. */
const SPEECH = [WHISPER_CLI, WHISPER_VULKAN];
/** The order of the rows: the way of a record, from the link to the text. */
const ORDER = ["yt-dlp", "deno", "ffmpeg", ...SPEECH, SPEAKERS];
type Action =
  | "download"
  | "update"
  | "check"
  | "rollback"
  | "confirm_rollback"
  | "redownload"
  | "cancel"
  | "retry"
  | "close"
  | "keep"
  | "change_path"
  | "own_path"
  | "open_folder"
  | "remove"
  | "confirm_remove";

const OK_STATES: ReadonlySet<ComponentState> = new Set(["ready", "manual"]);

function Row({
  id,
  required,
  rowKey,
  state,
  stateText,
  head,
  facts,
  children,
}: {
  id: string;
  required: boolean;
  rowKey: string;
  state: string;
  stateText: string;
  head: ReactNode;
  facts: string;
  children?: ReactNode;
}) {
  const { t } = useTranslation("settings");
  const badge = required ? "required" : "optional";
  // What nothing waits for is not a warning when it is not there.
  const tone = !required && state === "attention" ? "plain" : state;
  return (
    <li className="component-row" data-testid={`component-${id}`} data-key={rowKey}>
      <div className="component-head">
        {head}
        <span className="component-marks">
          <span className={`component-badge component-badge--${badge}`}>
            {t(`components.badge.${badge}`)}
          </span>
          <span className={`component-state component-state--${tone}`}>{stateText}</span>
        </span>
      </div>
      {facts ? <p className="component-facts">{facts}</p> : null}
      {children}
    </li>
  );
}

export function ComponentsSection({
  store,
  deps,
  jobRunning,
  onGetText,
  settings,
  onGo,
  onChooseModel,
}: Props) {
  const { t, i18n } = useTranslation("settings");
  const { t: tQueue } = useTranslation("queue");
  // The names are also said by the readiness line, so they live with it.
  const { t: tReady } = useTranslation("readiness");
  const taskNoteId = useId();
  const runNoteId = useId();
  const radioName = useId();
  const windows = isProbablyWindows();
  const { components, models, running, problems, checked, cancelFailed, refresh } = store;
  const [advice, setAdvice] = useState<MemoryAdvice | null>(null);
  const [hint, setHint] = useState<string | null>(null);
  const [lack, setLack] = useState<Blocker | null>(null);
  const [openError, setOpenError] = useState<string | null>(null);
  /** The question that waits for a yes: `rollback:<name>` or `remove:<id>`. */
  const [asking, setAsking] = useState<string | null>(null);
  const root = useRef<HTMLElement>(null);
  const [extraOpen, setExtraOpen] = useState(false);
  /** A model chosen by its radio: its row moves up, and the focus goes with it. */
  const picked = useRef<string | null>(null);
  /** The press the focus follows: to "Cancel" at the start, back to the row at the end. */
  const follow = useRef<{ key: string | null; started: boolean } | null>(null);

  useEffect(() => {
    void refresh();
  }, [refresh, settings.whisperModelsDir, settings.ffmpegPath, settings.ytDlpPath, settings.whisperCliPath]);

  useEffect(() => {
    const press = follow.current;
    if (!press || !root.current) return;
    const key = press.key ?? Object.keys(running)[0] ?? null;
    if (key === null) return;
    const row = root.current.querySelector<HTMLElement>(`[data-key="${key}"]`);
    // Never taken from a place outside the section the person has gone to.
    const free =
      document.activeElement === document.body || root.current.contains(document.activeElement);
    if (running[key] && !press.started) {
      follow.current = { key, started: true };
      if (free) row?.querySelector<HTMLElement>("[data-cancel]")?.focus();
    } else if (!running[key] && press.started) {
      follow.current = null;
      if (free) row?.querySelector<HTMLElement>(".component-actions button, summary")?.focus();
    }
  });

  useEffect(() => {
    const id = picked.current;
    if (id === null || settings.whisperModel !== id) return;
    picked.current = null;
    root.current?.querySelector<HTMLElement>(`input[type="radio"][value="${id}"]`)?.focus();
  }, [settings.whisperModel]);

  useEffect(() => {
    const available = memoryMb();
    setAdvice(null);
    if (available === null) return;
    let live = true;
    void invoke<MemoryAdvice | null>("models_memory_advice", {
      id: settings.whisperModel,
      availableMb: available,
    }).then(
      (a) => live && setAdvice(a),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [settings.whisperModel]);

  useEffect(() => {
    let live = true;
    void invoke<string | null>("models_language_hint", {
      uiLocale: i18n.language,
      language: settings.language,
    }).then(
      (key) => live && setHint(key),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [i18n.language, settings.language]);

  const mb = (bytes: number) => t("components.mb", { size: toMb(bytes) });
  const joined = (facts: Array<string | null>) =>
    facts.filter((f): f is string => f !== null).join(t("components.separator"));

  const needed = neededDownloads(components, models, settings, windows, jobRunning);
  const neededModel = needed.find((n) => n.kind === "model");
  const downloadRuns = Object.values(running).includes("download");
  const anyRuns = Object.keys(running).length > 0;
  const updatable = components.filter((c) => componentState(c, windows) === "update");
  const blocked = jobRunning ? { disabled: true, "aria-describedby": taskNoteId } : {};
  const held = (runs: boolean) =>
    jobRunning
      ? { disabled: true, "aria-describedby": taskNoteId }
      : runs
        ? { disabled: true, "aria-describedby": runNoteId }
        : {};

  const action = (
    key: Action,
    name: string,
    run: () => void,
    more: Record<string, unknown> = {},
    label: string = t(`components.action.${key}`),
  ) => (
    <button
      type="button"
      key={key}
      aria-label={t("components.action_for", { action: label, name })}
      onClick={run}
      {...more}
    >
      {label}
    </button>
  );

  /** A press that starts a download: the focus goes with it. */
  const download = (key: string, run: () => Promise<unknown>) => () => {
    follow.current = { key, started: false };
    void run();
  };

  async function openFolder(path: string) {
    setOpenError(null);
    try {
      const { revealItemInDir } = await import("@tauri-apps/plugin-opener");
      await revealItemInDir(path);
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setOpenError(tQueue("error.open_folder", { message }));
    }
  }

  /** Where it lies, a path of one's own, and where a download comes from. */
  const where = (
    name: string,
    path: string | null | undefined,
    field: SettingKey | null,
    manual: boolean,
    host: string | null | undefined,
  ) => (
    <div className="component-where">
      {path ? <p className="component-path">{path}</p> : null}
      {path || field ? (
        <div className="component-links">
          {path ? action("open_folder", name, () => void openFolder(path)) : null}
          {field
            ? action(manual ? "change_path" : "own_path", name, () => onGo(field))
            : null}
        </div>
      ) : null}
      {host ? <p className="component-source">{t("components.source", { host })}</p> : null}
    </div>
  );

  const question = (
    text: string,
    yes: "confirm_rollback" | "confirm_remove",
    name: string,
    run: () => void,
  ) => (
    <div className="component-problem" role="group" aria-label={text}>
      <p>{text}</p>
      <div className="component-actions">
        {action(yes, name, () => {
          setAsking(null);
          run();
        }, blocked)}
        {action("keep", name, () => setAsking(null), { autoFocus: true })}
      </div>
    </div>
  );

  const problem = (kind: "component" | "model", key: string, name: string) => {
    const p = problems[key];
    if (!p) return null;
    const words = t(failureKey(kind, p.code), {
      needed: p.neededMb ?? "?",
      free: p.freeMb ?? "?",
      place: p.place ?? t("components.error.this_disk"),
    });
    const full = p.code === "no_space";
    return (
      <div className="component-problem" role="alert">
        <p>{words}</p>
        {p.previousWorks ? (
          <p>{t(full ? "components.error.nothing_to_do" : "components.error.previous_works")}</p>
        ) : null}
        {full
          ? action("close", name, () => store.dismiss(key))
          : action("retry", name, download(key, async () => p.retry()), blocked)}
      </div>
    );
  };

  const notes = (key: string) => (
    <>
      {cancelFailed[key] ? (
        <p className="component-note component-note--warn" role="alert">
          {t("components.cancel_failed")}
        </p>
      ) : null}
      {checked[key] ? (
        <p className="component-note">
          {checked[key].absent
            ? t("components.checked_absent")
            : joined([
                t("components.checked"),
                t("components.last_check", {
                  time: new Date(checked[key].at).toLocaleTimeString(i18n.language, {
                    hour: "2-digit",
                    minute: "2-digit",
                  }),
                }),
              ])}
        </p>
      ) : null}
    </>
  );

  const progress = (name: string, percent: number | null, cancel: () => void) => (
    <div className="component-progress">
      <progress
        aria-label={t("components.progress", { name })}
        max={100}
        {...(percent === null ? {} : { value: percent })}
      />
      {percent === null ? null : <span>{t("components.percent", { value: percent })}</span>}
      {action("cancel", name, cancel, { "data-cancel": true })}
    </div>
  );

  const plainHead = (id: Named) => (
    <div className="component-name">
      <span>{tReady(`component_name.${id}`)}</span>
      <small>{TECHNICAL[id]}</small>
      {id === "deno" ? <small>{t("components.only_youtube")}</small> : null}
    </div>
  );

  /** What is not looked at every day: one press away. */
  const fold = (name: string, body: ReactNode) => (
    <details className="component-details">
      <summary aria-label={t("components.action_for", { action: t("components.details"), name })}>
        {t("components.details")}
      </summary>
      {body}
    </details>
  );

  const componentRow = (c: ComponentStatus) => {
    const key = keyOf("component", c.name);
    const id = c.name as Named;
    const name = tReady(`component_name.${id}`);
    const operation = running[key];
    const downloading = operation === "download";
    const state = componentState(c, windows);
    const version = c.activeVersion ?? c.installed;
    const field = PATH_FIELD[c.name] ?? null;
    const manual = state === "manual";
    const facts = joined([
      version ? t("components.version", { version }) : null,
      state === "update"
        ? t("components.version_new_size", { version: c.available, size: mb(c.sizeBytes) })
        : null,
      state === "missing" ? t("components.version_new", { version: c.available }) : null,
      state === "missing" || state === "damaged"
        ? t("components.size", { size: mb(c.sizeBytes) })
        : null,
      c.diskBytes > 0 && !downloading
        ? t("components.on_disk", { size: mb(c.diskBytes) })
        : null,
    ]);
    const cancel = () => void store.cancel("component", c.name);
    const previous = c.previous;
    return (
      <Row
        key={c.name}
        id={c.name}
        required={isRequiredComponent(c.name, settings)}
        rowKey={key}
        state={downloading ? "running" : OK_STATES.has(state) ? "ok" : "attention"}
        stateText={t(`components.state.${downloading ? "downloading" : state}`)}
        head={plainHead(id)}
        facts={facts}
      >
        {downloading ? (
          progress(name, null, cancel)
        ) : asking === `rollback:${c.name}` && previous ? (
          question(
            t("components.rollback_question", { version: previous }),
            "confirm_rollback",
            name,
            () => void store.rollback(c.name),
          )
        ) : asking === `remove:${c.name}` ? (
          question(
            t("components.remove_component_question", { name }),
            "confirm_remove",
            name,
            () => void store.removeComponent(c.name),
          )
        ) : (
          <div className="component-actions">
            {state === "missing"
              ? action("download", name, download(key, () => store.update(c.name)))
              : null}
            {state === "update"
              ? action("update", name, download(key, () => store.update(c.name)), blocked)
              : null}
            {state === "damaged"
              ? action("redownload", name, download(key, () => store.update(c.name)), blocked)
              : null}
            {state === "busy" ? action("cancel", name, cancel) : null}
            {c.optional && c.diskBytes > 0 && state !== "busy" && !manual
              ? action("remove", name, () => setAsking(`remove:${c.name}`), blocked)
              : null}
          </div>
        )}
        {notes(key)}
        {problem("component", key, name)}
        {fold(
          name,
          <>
            <div className="component-actions">
              {state === "ready" || state === "update" || state === "incompatible"
                ? action("check", name, () => void store.check(c.name), {
                    title: t("components.check_hint"),
                  })
                : null}
              {previous && state !== "busy" && !manual && !downloading
                ? action(
                    "rollback",
                    name,
                    () => setAsking(`rollback:${c.name}`),
                    blocked,
                    t("components.rollback_to", { version: previous }),
                  )
                : null}
            </div>
            {where(
              name,
              manual ? (field ? settings[field] : null) : c.path,
              field,
              manual,
              manual ? null : c.sourceHost,
            )}
          </>,
        )}
      </Row>
    );
  };

  /** whisper-cli of the manifest; without it (a platform with no build) the row below says why. */
  const speechBuilds = SPEECH.flatMap((name) => components.filter((c) => c.name === name));
  const cliState = !deps?.whisperCliFound ? "unavailable" : settings.whisperCliPath ? "manual" : "ready";
  const cliName = tReady("component_name.whisper-cli");

  const modelName = (m: ModelStatus) => {
    if (m.id === VAD_ID) return tReady("component_name.silero-vad");
    const purpose = purposeKey(m.purposeKey);
    return purpose ? t(purpose) : m.fileName;
  };
  const percentOf = (m: ModelStatus) =>
    m.state === "partial" && m.sizeBytes > 0
      ? Math.min(99, Math.floor((m.bytesOnDisk / m.sizeBytes) * 100))
      : null;

  const modelStateText = (m: ModelStatus) => {
    if (running[keyOf("model", m.id)] === "download") return t("components.state.downloading");
    // Silero VAD is not a model to a reader: it takes the words of a component.
    if (m.id === VAD_ID) {
      return m.state === "partial" ? t("models.state.partial") : t(`components.state.${m.state}`);
    }
    return t(`models.state.${m.legacy2x && m.state === "ready" ? "from_2x" : m.state}`);
  };

  const modelRow = (m: ModelStatus) => {
    const key = keyOf("model", m.id);
    const vad = m.id === VAD_ID;
    const name = vad
      ? modelName(m)
      : t("components.model.named", { purpose: modelName(m), file: m.fileName });
    const downloading = running[key] === "download";
    const arriving = downloading || m.state === "partial";
    const facts = joined([
      arriving
        ? t("components.downloaded_of", { done: toMb(m.bytesOnDisk), total: toMb(m.sizeBytes) })
        : null,
      !arriving && m.state === "missing" && m.sizeBytes > 0
        ? t("components.size", { size: mb(m.sizeBytes) })
        : null,
      vad ? null : t("components.model.memory", { size: m.minMemoryMb }),
      !arriving && m.bytesOnDisk > 0
        ? t("components.on_disk", { size: mb(m.bytesOnDisk) })
        : null,
    ]);
    const chosen = settings.whisperModel === m.id;
    return (
      <Row
        key={m.id}
        id={m.id}
        required={isRequiredModel(m.id, settings)}
        rowKey={key}
        state={downloading ? "running" : m.state === "ready" ? "ok" : "attention"}
        stateText={modelStateText(m)}
        head={
          vad ? (
            plainHead(VAD_ID)
          ) : (
            <label className="component-name component-choice">
              <input
                type="radio"
                name={radioName}
                value={m.id}
                checked={chosen}
                onChange={() => {
                  picked.current = m.id;
                  onChooseModel(m.id);
                }}
              />
              <span>
                <span>{modelName(m)}</span>
                <small>
                  {joined([
                    m.fileName,
                    m.id === RECOMMENDED_MODEL ? t("components.model.recommended") : null,
                  ])}
                </small>
                {!chosen && m.downloadable && m.state !== "ready" ? (
                  <small>{t("components.model.choose_hint")}</small>
                ) : null}
              </span>
            </label>
          )
        }
        facts={facts}
      >
        {downloading ? (
          progress(name, percentOf(m), () => void store.cancel("model", m.id))
        ) : asking === `remove:${m.id}` ? (
          question(
            t("components.remove_question", { name }),
            "confirm_remove",
            name,
            () => void store.remove(m.id),
          )
        ) : (
          <div className="component-actions">
            {m.downloadable && m.state !== "ready"
              ? m.state === "damaged"
                ? action("redownload", name, download(key, () => store.install(m.id, true)), blocked)
                : action("download", name, download(key, () => store.install(m.id)))
              : null}
            {m.state !== "missing"
              ? action("remove", name, () => setAsking(`remove:${m.id}`), blocked)
              : null}
          </div>
        )}
        {!m.downloadable && m.state !== "ready" ? (
          <div className="component-problem">
            <p>{t("components.model.cannot_download")}</p>
            <button type="button" onClick={() => onChooseModel(RECOMMENDED_MODEL)}>
              {t("components.model.use_recommended")}
            </button>
          </div>
        ) : null}
        {notes(key)}
        {problem("model", key, name)}
        {fold(name, where(name, m.path, null, false, m.downloadable ? m.sourceHost : null))}
      </Row>
    );
  };

  // A model that only the old version offered is listed where it is here or chosen.
  const speechModels = models.filter(
    (m) => m.id !== VAD_ID && (m.downloadable || m.state === "ready" || m.id === settings.whisperModel),
  );
  const vad = models.find((m) => m.id === VAD_ID);
  const fileOf = (id: string) => models.find((m) => m.id === id)?.fileName ?? id;

  const nameOfKey = (key: string) => {
    const [kind, id] = key.split(":");
    if (kind === "component") return tReady(`component_name.${id as Named}`);
    const model = models.find((m) => m.id === id);
    return model ? modelName(model) : id;
  };
  const live = [
    ...Object.keys(running)
      .filter((key) => running[key] === "download")
      .map((key) => {
        const model = models.find((m) => keyOf("model", m.id) === key);
        const percent = model ? percentOf(model) : null;
        const words = t("components.progress", { name: nameOfKey(key) });
        // In tens, so a screen reader is not spoken to at every look at the disk.
        return percent === null
          ? words
          : `${words} ${t("components.percent", { value: Math.floor(percent / 10) * 10 })}`;
      }),
    ...(store.done ? [t("components.done", { name: nameOfKey(store.done) })] : []),
  ].join(". ");

  const rows = ORDER.flatMap((name) => components.filter((c) => c.name === name));
  const builtCli = speechBuilds.length > 0;
  const cliRequired = isRequiredComponent(WHISPER_CLI, settings);
  const cliRow = builtCli ? null : (
    <Row
      key="whisper-cli"
      id="whisper-cli"
      required={cliRequired}
      rowKey="component:whisper-cli"
      state={cliState === "unavailable" ? "attention" : "ok"}
      stateText={t(`components.state.${cliState}`)}
      head={plainHead("whisper-cli")}
      facts=""
    >
      {cliState === "unavailable" ? (
        <p className="component-note">{t("components.whisper_unavailable")}</p>
      ) : null}
      {where(
        cliName,
        deps?.whisperCliFound ? deps.whisperCliPath : null,
        "whisperCliPath",
        cliState === "manual",
        null,
      )}
    </Row>
  );

  const allModels = [...speechModels, ...(vad ? [vad] : [])];
  const must = {
    components: rows.filter((c) => isRequiredComponent(c.name, settings)),
    models: allModels.filter((m) => isRequiredModel(m.id, settings)),
  };
  const may = {
    components: rows.filter((c) => !isRequiredComponent(c.name, settings)),
    models: allModels.filter((m) => !isRequiredModel(m.id, settings)),
  };
  const allSet =
    store.loaded &&
    !store.loadFailed &&
    must.components.every((c) => ["ready", "manual", "update", "busy"].includes(componentState(c, windows))) &&
    must.models.every((m) => m.state === "ready") &&
    (builtCli || !cliRequired || cliState !== "unavailable");
  /** Something in the fold wants to be seen: it is not left closed. */
  const insists = [
    ...may.components.map((c) => keyOf("component", c.name)),
    ...may.models.map((m) => keyOf("model", m.id)),
  ].some((key) => running[key] || problems[key]);
  const hasExtra = may.components.length + may.models.length > 0 || (!builtCli && !cliRequired);

  const local = settings.transcriptionMode === "localWhisper";
  const warnings = (
    <>
      {hint ? (
        <div className="component-problem" data-testid="components-language-warning">
          <p>{t("models.warn.uk_set_language")}</p>
          <button type="button" onClick={() => onGo("language")}>
            {t("components.model.set_language")}
          </button>
        </div>
      ) : null}
      {advice && !advice.fits && advice.suggested ? (
        <div className="component-problem">
          <p>{t("models.suggest_smaller", { name: fileOf(advice.suggested.id) })}</p>
          <button type="button" onClick={() => onChooseModel(advice.suggested!.id)}>
            {t("components.action_for", {
              action: t("components.action.choose"),
              name: fileOf(advice.suggested.id),
            })}
          </button>
        </div>
      ) : null}
    </>
  );

  return (
    <section
      ref={root}
      className="settings-group components"
      data-testid="settings-components"
      aria-label={t("components.title")}
    >
      <p className="hint">{t("components.intro")}</p>
      {!store.loaded ? <p className="component-note">{t("components.loading")}</p> : null}
      {store.loadFailed ? (
        <div className="component-problem" role="alert">
          <p>
            {t(
              store.loadFailed === "settings"
                ? "components.load_failed_settings"
                : "components.load_failed",
            )}
          </p>
          <button type="button" onClick={() => void refresh()}>
            {t("components.load_retry")}
          </button>
        </div>
      ) : null}
      {needed.length > 0 ? (
        <>
          <button
            type="button"
            className="primary components-needed"
            {...held(downloadRuns)}
            onClick={() => {
              follow.current = { key: null, started: false };
              setLack(null);
              void store.downloadAll(needed).then(async (ok) => {
                if (ok) setLack(await onGetText());
              });
            }}
          >
            {t("components.download_needed", {
              size: toMb(needed.reduce((sum, n) => sum + n.bytes, 0)),
            })}
          </button>
          {neededModel && needed.length > 1 ? (
            <p className="component-note">
              {t("components.breakdown", { size: toMb(neededModel.bytes) })}
            </p>
          ) : null}
        </>
      ) : null}
      {lack ? (
        <p className="component-note component-note--warn" role="alert">
          {t("components.still_missing", { what: t(`components.lack.${lack}`) })}
        </p>
      ) : null}
      {updatable.length > 0 ? (
        <button
          type="button"
          onClick={() =>
            void store.downloadAll(
              updatable.map((c) => ({ kind: "component", id: c.name, bytes: 0, redownload: false })),
            )
          }
          {...held(anyRuns)}
        >
          {t("components.action.update_all")}
        </button>
      ) : null}
      {jobRunning ? (
        <p className="component-note component-note--warn" id={taskNoteId}>
          {t("components.task_running")}
        </p>
      ) : null}
      {!jobRunning && (downloadRuns || (anyRuns && updatable.length > 0)) ? (
        <p className="component-note" id={runNoteId}>
          {t("components.needed_running")}
        </p>
      ) : null}
      {openError ? (
        <p className="component-note component-note--warn" role="alert">
          {openError}
        </p>
      ) : null}
      <p className="sr-only" aria-live="polite" data-testid="components-live">
        {live}
      </p>

      <div className="component-group" role="group" aria-label={t("components.required_title")}>
        <h3>{t("components.required_title")}</h3>
        {allSet ? <p className="component-allset">{t("components.all_set")}</p> : null}
        <ul>
          {must.components.map(componentRow)}
          {cliRequired ? cliRow : null}
          {models.length > 0 && local ? <li className="component-lead">{warnings}</li> : null}
          {must.models.map(modelRow)}
        </ul>
      </div>

      {hasExtra ? (
        <details
          className="component-extra"
          open={extraOpen || insists}
          onToggle={(event) => setExtraOpen(event.currentTarget.open)}
        >
          <summary>{t("components.extra")}</summary>
          <div className="component-group" role="group" aria-label={t("components.extra")}>
            <ul>
              {may.components.map(componentRow)}
              {cliRequired ? null : cliRow}
              {may.models.length > 0 ? (
                <li className="component-lead">
                  <p className="hint">
                    {t(local ? "components.model.lead" : "components.model.lead_not_here")}
                  </p>
                  {local ? null : warnings}
                </li>
              ) : null}
              {may.models.map(modelRow)}
            </ul>
          </div>
        </details>
      ) : null}
    </section>
  );
}
