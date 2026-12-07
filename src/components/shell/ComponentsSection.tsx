/** The section of components on the settings screen (card 115). */
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useId, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  componentState,
  failureWords,
  memoryMb,
  neededDownloads,
  RECOMMENDED_MODEL,
  toMb,
  VAD_ID,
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
  /** Everything that was missing is there: on to the text. */
  onGetText: () => void;
};

type Props = ComponentsProps & {
  settings: AppSettings;
  onGo: (key: SettingKey) => void;
  onChooseModel: (id: string) => void;
};

/** The technical names, as a note under the plain words. */
const TECHNICAL: Record<string, string> = {
  "yt-dlp": "yt-dlp",
  deno: "Deno",
  ffmpeg: "ffmpeg, ffprobe",
  "whisper-cli": "whisper-cli",
  [VAD_ID]: "Silero VAD",
};
type Named = "yt-dlp" | "deno" | "ffmpeg" | "whisper-cli" | "silero-vad";
const PATH_FIELD: Partial<Record<string, SettingKey>> = {
  "yt-dlp": "ytDlpPath",
  ffmpeg: "ffmpegPath",
};
const GROUPS: Array<["download" | "sound", string[]]> = [
  ["download", ["yt-dlp", "deno"]],
  ["sound", ["ffmpeg"]],
];

const OK_STATES: ReadonlySet<ComponentState> = new Set(["ready", "manual"]);

function Row({
  id,
  state,
  stateText,
  head,
  facts,
  children,
}: {
  id: string;
  state: string;
  stateText: string;
  head: ReactNode;
  facts: string[];
  children?: ReactNode;
}) {
  return (
    <li className="component-row" data-testid={`component-${id}`}>
      <div className="component-head">
        {head}
        <span className={`component-state component-state--${state}`}>{stateText}</span>
      </div>
      {facts.length > 0 ? <p className="component-facts">{facts.join(" · ")}</p> : null}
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
  const titleId = useId();
  const taskNoteId = useId();
  const radioName = useId();
  const windows = isProbablyWindows();
  const { components, models, running, problems, checked, refresh } = store;
  const [advice, setAdvice] = useState<MemoryAdvice | null>(null);
  const [hint, setHint] = useState<string | null>(null);

  useEffect(() => {
    void refresh();
  }, [refresh, settings.whisperModelsDir, settings.ffmpegPath, settings.ytDlpPath]);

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

  const say = (key: string, values?: Record<string, unknown>) =>
    String(t(key as "title", values as never));
  const mb = (bytes: number) => say("components.mb", { size: toMb(bytes) });

  const needed = neededDownloads(components, models, settings, windows);
  const neededRuns = needed.some((n) => running[keyOf(n.kind, n.id)]);
  const updatable = components.filter((c) => componentState(c, windows) === "update");
  const blocked = jobRunning ? { disabled: true, "aria-describedby": taskNoteId } : {};

  const action = (
    key: "download" | "update" | "check" | "rollback" | "redownload" | "cancel" | "retry" | "change_path",
    name: string,
    run: () => void,
    more: Record<string, unknown> = {},
  ) => (
    <button
      type="button"
      key={key}
      aria-label={`${say(`components.action.${key}`)}: ${name}`}
      onClick={run}
      {...more}
    >
      {say(`components.action.${key}`)}
    </button>
  );

  const problem = (key: string, name: string) => {
    const p = problems[key];
    if (!p) return null;
    const words = say(`components.error.${failureWords(p.code)}`, {
      needed: p.neededMb ?? "?",
      free: p.freeMb ?? "?",
    });
    return (
      <div className="component-problem" role="alert">
        <p>{words}</p>
        {p.previousWorks ? <p>{say("components.error.previous_works")}</p> : null}
        {action("retry", name, p.retry)}
      </div>
    );
  };

  const progress = (name: string, percent: number | null, cancel: () => void) => (
    <div className="component-progress">
      <progress
        aria-label={say("components.progress", { name })}
        max={100}
        {...(percent === null ? {} : { value: percent })}
      />
      {percent === null ? null : <span>{percent}%</span>}
      {action("cancel", name, cancel)}
    </div>
  );

  const plainHead = (id: Named) => (
    <div className="component-name">
      <span>{say(`components.name.${id}`)}</span>
      <small>{TECHNICAL[id]}</small>
    </div>
  );

  const componentRow = (c: ComponentStatus) => {
    const key = keyOf("component", c.name);
    const id = c.name as Named;
    const name = say(`components.name.${id}`);
    const operation = running[key];
    const state = componentState(c, windows);
    const shown = operation === "download" ? "downloading" : state;
    const version = c.activeVersion ?? c.installed;
    const field = PATH_FIELD[c.name];
    const facts = [
      version ? say("components.version", { version }) : null,
      state === "update" || state === "missing"
        ? say("components.version_new", { version: c.available })
        : null,
      state === "manual" ? null : say("components.size", { size: mb(c.sizeBytes) }),
      c.diskBytes > 0 ? say("components.on_disk", { size: mb(c.diskBytes) }) : null,
    ].filter((f): f is string => f !== null);
    const cancel = () => void store.cancel("component", c.name);
    return (
      <Row
        key={c.name}
        id={c.name}
        state={operation === "download" ? "running" : OK_STATES.has(state) ? "ok" : "attention"}
        stateText={say(`components.state.${shown}`)}
        head={plainHead(id)}
        facts={facts}
      >
        {operation === "download" ? (
          progress(name, null, cancel)
        ) : (
          <div className="component-actions">
            {state === "missing" ? action("download", name, () => void store.update(c.name)) : null}
            {state === "update" ? action("update", name, () => void store.update(c.name), blocked) : null}
            {state === "damaged"
              ? action("redownload", name, () => void store.update(c.name), blocked)
              : null}
            {state === "busy" ? action("cancel", name, cancel) : null}
            {state === "manual" && field ? action("change_path", name, () => onGo(field)) : null}
            {state === "ready" || state === "update" || state === "incompatible"
              ? action("check", name, () => void store.check(c.name))
              : null}
            {c.previous && state !== "busy" && state !== "manual"
              ? action("rollback", name, () => void store.rollback(c.name), blocked)
              : null}
          </div>
        )}
        {checked[key] ? <p className="component-note">{say("components.checked")}</p> : null}
        {problem(key, name)}
      </Row>
    );
  };

  const cliState = !deps?.whisperCliFound ? "unavailable" : settings.whisperCliPath ? "manual" : "ready";

  const modelName = (m: ModelStatus) =>
    m.id === VAD_ID ? say("components.name.silero-vad") : say(m.purposeKey.replace(/^settings\./, ""));
  const percentOf = (m: ModelStatus) =>
    m.state === "partial" && m.sizeBytes > 0
      ? Math.min(99, Math.floor((m.bytesOnDisk / m.sizeBytes) * 100))
      : null;

  const modelRow = (m: ModelStatus) => {
    const key = keyOf("model", m.id);
    const vad = m.id === VAD_ID;
    const name = vad ? modelName(m) : `${modelName(m)} (${m.fileName})`;
    const operation = running[key];
    const stateText = operation
      ? say("components.state.downloading")
      : say(`models.state.${m.legacy2x && m.state === "ready" ? "from_2x" : m.state}`);
    const facts = [
      m.sizeBytes > 0 ? say("components.size", { size: mb(m.sizeBytes) }) : null,
      vad ? null : say("components.model.memory", { size: m.minMemoryMb }),
      m.bytesOnDisk > 0 ? say("components.on_disk", { size: mb(m.bytesOnDisk) }) : null,
    ].filter((f): f is string => f !== null);
    const chosen = settings.whisperModel === m.id;
    return (
      <Row
        key={m.id}
        id={m.id}
        state={operation ? "running" : m.state === "ready" ? "ok" : "attention"}
        stateText={stateText}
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
                onChange={() => onChooseModel(m.id)}
              />
              <span>
                <span>{modelName(m)}</span>
                <small>
                  {m.fileName}
                  {m.id === RECOMMENDED_MODEL ? ` · ${say("components.model.recommended")}` : ""}
                </small>
              </span>
            </label>
          )
        }
        facts={facts}
      >
        {operation ? (
          progress(name, percentOf(m), () => void store.cancel("model", m.id))
        ) : m.downloadable && m.state !== "ready" ? (
          <div className="component-actions">
            {m.state === "damaged"
              ? action("redownload", name, () => void store.install(m.id, true), blocked)
              : action("download", name, () => void store.install(m.id))}
          </div>
        ) : null}
        {!m.downloadable && m.state !== "ready" ? (
          <div className="component-problem">
            <p>{say("components.model.cannot_download")}</p>
            <button type="button" onClick={() => onChooseModel(RECOMMENDED_MODEL)}>
              {say("components.model.use_recommended")}
            </button>
          </div>
        ) : null}
        {problem(key, name)}
      </Row>
    );
  };

  // A model that only the old version offered is listed where it is here or chosen.
  const speechModels = models.filter(
    (m) => m.id !== VAD_ID && (m.downloadable || m.state === "ready" || m.id === settings.whisperModel),
  );
  const vad = models.find((m) => m.id === VAD_ID);
  const fileOf = (id: string) => models.find((m) => m.id === id)?.fileName ?? id;

  const live = [
    ...components
      .filter((c) => running[keyOf("component", c.name)] === "download")
      .map((c) => say("components.progress", { name: say(`components.name.${c.name as Named}`) })),
    ...models
      .filter((m) => running[keyOf("model", m.id)])
      .map((m) => {
        const percent = percentOf(m);
        // In tens, so a screen reader is not spoken to at every look at the disk.
        const tens = percent === null ? "" : ` ${Math.floor(percent / 10) * 10}%`;
        return say("components.progress", { name: modelName(m) }) + tens;
      }),
  ].join(". ");

  const group = (name: string, rows: ReactNode) => (
    <div className="component-group" role="group" aria-label={say(`components.group.${name}`)}>
      <h4>{say(`components.group.${name}`)}</h4>
      <ul>{rows}</ul>
    </div>
  );

  return (
    <section className="settings-group components" data-testid="settings-components" aria-labelledby={titleId}>
      <h3 id={titleId} tabIndex={-1}>
        {say("components.title")}
      </h3>
      <p className="hint">{say("components.intro")}</p>
      {store.loadFailed ? (
        <div className="component-problem" role="alert">
          <p>{say("components.load_failed")}</p>
          <button type="button" onClick={() => void refresh()}>
            {say("components.load_retry")}
          </button>
        </div>
      ) : null}
      {needed.length > 0 ? (
        <button
          type="button"
          className="primary components-needed"
          disabled={neededRuns}
          onClick={() => void store.downloadAll(needed).then((ok) => ok && onGetText())}
        >
          {say("components.download_needed", {
            size: toMb(needed.reduce((sum, n) => sum + n.bytes, 0)),
          })}
        </button>
      ) : null}
      {updatable.length > 0 ? (
        <button
          type="button"
          onClick={() =>
            void store.downloadAll(
              updatable.map((c) => ({ kind: "component", id: c.name, bytes: 0, redownload: false })),
            )
          }
          {...blocked}
        >
          {say("components.action.update_all")}
        </button>
      ) : null}
      {jobRunning ? (
        <p className="component-note component-note--warn" id={taskNoteId}>
          {say("components.task_running")}
        </p>
      ) : null}
      <p className="sr-only" aria-live="polite" data-testid="components-live">
        {live}
      </p>

      {GROUPS.map(([name, ids]) => {
        const own = components.filter((c) => ids.includes(c.name));
        return own.length > 0 ? <div key={name}>{group(name, own.map(componentRow))}</div> : null;
      })}

      {group(
        "speech",
        <Row
          id="whisper-cli"
          state={cliState === "unavailable" ? "attention" : "ok"}
          stateText={say(`components.state.${cliState}`)}
          head={plainHead("whisper-cli")}
          facts={[]}
        >
          {cliState === "unavailable" ? (
            <p className="component-note">{say("components.whisper_unavailable")}</p>
          ) : null}
          {cliState !== "ready" ? (
            <div className="component-actions">
              {action("change_path", say("components.name.whisper-cli"), () => onGo("whisperCliPath"))}
            </div>
          ) : null}
        </Row>,
      )}

      {models.length > 0
        ? group(
            "models",
            <>
              <li className="component-lead">
                <p className="hint">
                  {say(
                    settings.transcriptionMode === "localWhisper"
                      ? "components.model.lead"
                      : "components.model.lead_not_here",
                  )}
                </p>
                {hint ? (
                  <div className="component-problem" data-testid="components-language-warning">
                    <p>{say(hint.replace(/^settings\./, ""))}</p>
                    <button type="button" onClick={() => onGo("language")}>
                      {say("components.model.set_language")}
                    </button>
                  </div>
                ) : null}
                {advice && !advice.fits && advice.suggested ? (
                  <div className="component-problem">
                    <p>{say("models.suggest_smaller", { name: fileOf(advice.suggested.id) })}</p>
                    <button type="button" onClick={() => onChooseModel(advice.suggested!.id)}>
                      {say("components.action.choose")}: {fileOf(advice.suggested.id)}
                    </button>
                  </div>
                ) : null}
              </li>
              {speechModels.map(modelRow)}
              {vad ? modelRow(vad) : null}
            </>,
          )
        : null}
    </section>
  );
}
