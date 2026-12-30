import { type ComponentProps, useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { errorReason, isImageOrDocument } from "../../lib/addInput";
import { isActiveApiItem } from "../../lib/apiJobs";
import {
  classifyError,
  type Component,
  type ErrorAction,
  errorEntry,
  redactSecrets,
} from "../../lib/errorCatalog";
import { entryPhase, summaryStateOf } from "../../lib/entryPhase";
import { loadSummary } from "../../lib/briefResult";
import { briefServiceReady } from "../../lib/briefService";
import { openTab, rememberTab, type RecordTab, summaryTabShown } from "../../lib/recordTabs";
import { RecordTabs } from "./RecordTabs";
import { SpeakersAuto } from "./SpeakersAuto";
import { componentFix } from "../../lib/componentFix";
import { isProbablyWindows } from "../../lib/platform";
import { plainPath } from "../../lib/plainPath";
import type { ComponentsStore } from "../../lib/useComponents";
import { ComponentFix, FixSource, useFixWords } from "./ComponentFix";
import { DetectedLanguage } from "./DetectedLanguage";
import { serviceLabel } from "../../lib/addInput";
import { recordTitle } from "../../lib/queueLifecycle/queue";
import type { RecordDoc } from "../../lib/record/record";
import { fieldForError, type SettingKey } from "../../lib/settingsFocus";
import { SPEECH_LANGUAGE_OPTIONS } from "../../lib/speechLanguages";
import { itemStatus, type JobProgressSnapshot, type QueueItem } from "../../types/queue";
import type { AppSettings } from "../../types/settings";
import { SubtaskList } from "../SubtaskList";
import { type SignInFields, SignInTrouble } from "../YouTubeSignIn";
import { ErrorBlock } from "./ErrorBlock";
import { keepsWork, partKey, processingOf, waitsForConsent } from "./processing";
import { ProcessingPanel } from "./ProcessingPanel";
import { WorkSteps } from "./WorkSteps";
import { DeleteRecord } from "./DeleteRecord";
import { type Jump, ResultText } from "./ResultText";
import { StatusMark } from "./StatusMark";
import { LazyBoundary, SummaryView } from "../../lazyScreens";
import type { SummaryKept } from "./SummaryView";

/** Which button of the screen is the main one; the others are secondary. */
export type RecordPrimary = "continue" | "retry" | "open" | null;

function LanguageSelect({
  item,
  title,
  onChange,
}: {
  item: QueueItem;
  title: string;
  onChange: (itemId: string, language: string | null) => void;
}) {
  const { t } = useTranslation("queue");
  // The language is chosen before the start (Prepared, Queued); once work began it is fixed.
  const before = itemStatus(item);
  // "Waiting" with the download done is a started record that waits for recognition.
  const fixed = (before !== "pending" && before !== "waiting") || item.acquire.status === "done";
  return (
    <select
      className="queue-language-select"
      aria-label={t("language.item_aria", { title })}
      value={item.language ?? ""}
      disabled={fixed}
      onChange={(event) => onChange(item.id, event.target.value || null)}
    >
      {SPEECH_LANGUAGE_OPTIONS.map(({ value, key, defaultLabel }) => (
        <option key={value || "auto"} value={value}>
          {t(`language.options.${key}`, { defaultValue: defaultLabel })}
        </option>
      ))}
    </select>
  );
}

type Props = {
  item: QueueItem;
  progress: JobProgressSnapshot | undefined;
  primary: RecordPrimary;
  retryDisabled: boolean;
  /** Continue starts a run; not while one is going or the app is not ready. */
  continueDisabled: boolean;
  briefRunning: boolean;
  showBrief: boolean;
  /** The run in progress holds this record, so it can be stopped. */
  inRun: boolean;
  /** The saved YouTube sign-in choice. */
  signIn: SignInFields;
  /** Who recognises the speech and who writes summaries, for a finished record. */
  settings: AppSettings;
  onSwitchLocal?: () => void;
  /** Moves online recognition to Groq; the key is then asked for (card 162). */
  onSwitchToGroq?: () => void;
  /** Opens the settings on the field that solves a failure. */
  onOpenSetting?: (key: SettingKey | "components") => void;
  /** The components and their downloads; a failure of one is solved here (card 116). */
  components?: ComponentsStore;
  onStop: () => void;
  onUseFirefox: (fields: SignInFields) => void;
  onContinue: () => void;
  onRetry: () => void;
  onRedo: () => void;
  onRemove: () => void;
  onOpenFile: (path: string) => void;
  onReveal: (path: string) => void;
  onBrief: () => void;
  onCancelBrief: () => void;
  /** Opens the settings of the summary service. */
  onSetUpSummary?: () => void;
  onLanguageChange: (itemId: string, language: string | null) => void;
  /** Gives the language of this record to all that wait, where they differ (card 138). */
  languageForAll?: { count: number; apply: () => void };
  /** Makes a finished record again in another language (card 135). */
  onRedoInLanguage?: (language: string) => void;
  onOpenSubtaskLink: (url: string) => void;
  /** The graphics card was given up on while this record was worked on. */
  gpuFallback?: boolean;
  /** Opens the place where a part of the program is installed. */
  onFix?: (target: Component) => void;
  /** Opens the choice of the summary service. */
  onSetUpService?: () => void;
  onChooseFolder?: () => void;
  /** Goes to the add screen. */
  onAddAgain?: () => void;
  /** The text of the record turned out to have no words. */
  onNoSpeech?: () => void;
};

export function RecordView({
  item,
  progress,
  primary,
  retryDisabled,
  continueDisabled,
  briefRunning,
  showBrief,
  inRun,
  signIn,
  settings,
  onSwitchLocal,
  onSwitchToGroq,
  onOpenSetting,
  components,
  onStop,
  onUseFirefox,
  onContinue,
  onRetry,
  onRedo,
  onRemove,
  onOpenFile,
  onReveal,
  onBrief,
  onCancelBrief,
  onSetUpSummary,
  onLanguageChange,
  languageForAll,
  onRedoInLanguage,
  onOpenSubtaskLink,
  gpuFallback,
  onFix,
  onSetUpService,
  onChooseFolder,
  onAddAgain,
  onNoSpeech,
}: Props) {
  const { t, i18n } = useTranslation("shell");
  const { t: tQueue } = useTranslation("queue");
  const status = itemStatus(item);
  const subtasks = item.subtasks ?? [];
  const title = recordTitle(item);
  // A link's row is named by the link; its stored record may know the title.
  const [named, setNamed] = useState<{ of: string; title: string; doc: RecordDoc }>();
  const onRecord = useCallback(
    (doc: RecordDoc) => setNamed({ of: item.id, title: doc.title, doc }),
    [item.id],
  );
  // The stored record of this row, once the text has found it (card 211).
  const stored = named?.of === item.id && named.doc.id ? named.doc : undefined;
  const heading =
    subtasks.length > 0
      ? tQueue("table.playlist_header", { title, count: subtasks.length })
      : item.kind === "url" && named?.of === item.id
        ? named.title
        : title;

  const { acquire, transcribe } = item;
  const failedOrStopped = [acquire.status, transcribe.status].some(
    (s) => s === "error" || s === "cancelled",
  );
  // Card 220: a job of the API is not started, continued or repeated from the window.
  const api = item.api === true;
  const canRetry = !api && failedOrStopped && acquire.status !== "unsupported";
  const stopped = status === "cancelled";
  const result =
    acquire.status === "done" && transcribe.status !== "pending" && transcribe.status !== "running"
      ? item.transcriptPath?.trim()
      : undefined;
  // A finished run that heard no words is not a success.
  const silent = entryPhase(item, "none").phase === "no_speech";
  // The text is ready: it is what the screen shows.
  const ready = transcribe.status === "done" && !silent ? result : undefined;
  const failed = acquire.status === "error" ? acquire : transcribe;
  const error = failed.detail;
  const reason = errorReason(failed);
  // A stopped or failed record has no stage, whatever is left of its progress.
  const processing =
    status === "cancelled" || status === "error"
      ? null
      : processingOf(item, progress, briefRunning);
  const working =acquire.status === "running" || transcribe.status === "running" || briefRunning;
  const youtube = item.kind === "url" && /(^|\/\/|\.)(youtube\.com|youtu\.be)(\/|$)/i.test(item.source);
  // Only a download that was turned away: the transcription service has no browser.
  const turned =
    status === "error" && failed === acquire && item.kind === "url"
      ? classifyError({
          detail: error,
          stage: "acquire",
          kind: item.kind,
          failureKind: acquire.failureKind,
        }).code
      : null;
  const refusal = !turned
    ? null
    : reason === "botCheck"
      ? "botCheck"
      : reason === "rateLimited" || turned === "rateLimited"
        ? "rateLimited"
        : turned === "signInRequired" && youtube
          ? "signInRequired"
          : null;
  // What a stop leaves, by what is stored on the record.
  const after = keepsWork(item) ? "keeps" : item.kind === "url" ? "restarts" : "restarts_file";
  // While only the sound for the player is coming, a stop loses nothing else.
  const stopNote = processing?.stage === "recordAudio" ? "text_saved" : after;
  // A finished "summary" record shows the summary, with the text under it.
  const summaryScreen = Boolean(ready) && item.scenario === "summary";
  // What the disk has of the summary, once the summary screen has asked.
  const [found, setFound] = useState<{ of: string; kept: SummaryKept }>();
  const onKept = useCallback(
    (kept: SummaryKept) => setFound({ of: `${item.id}\n${ready}`, kept }),
    [item.id, ready],
  );
  const kept = found?.of === `${item.id}\n${ready}` ? found.kept : undefined;
  // A text record may have got a summary later: its tab is then kept, service or none.
  const [madeLater, setMadeLater] = useState<string>();
  useEffect(() => {
    if (!ready || summaryScreen || briefServiceReady(settings)) return;
    let current = true;
    void loadSummary(ready).then((saved) => {
      if (current) setMadeLater(saved ? `${item.id}\n${ready}` : undefined);
    });
    return () => {
      current = false;
    };
  }, [ready, summaryScreen, settings, item.id, briefRunning]);
  const hasSummary = kept === "whole" || kept === "incomplete" || madeLater === `${item.id}\n${ready}`;
  const tabsShown =
    Boolean(ready) &&
    summaryTabShown({
      scenario: item.scenario,
      hasSummary,
      serviceReady: !api && briefServiceReady(settings),
    });
  // Memory of the session: a choice is kept per record; a re-render asks it again.
  const [, bump] = useState(0);
  const tab: RecordTab = openTab(item, tabsShown);
  const pick = (next: RecordTab) => {
    rememberTab(item.id, next);
    bump((n) => n + 1);
  };
  // A time mark of the summary: the Text tab opens at that place (card 213).
  const [leadTo, setLeadTo] = useState<{ of: string; jump: Jump }>();
  const leadJump = leadTo?.of === `${item.id}\n${ready}` ? leadTo.jump : undefined;
  const showInText = (jump: Jump) => {
    setLeadTo({ of: `${item.id}\n${ready}`, jump });
    pick("text");
  };
  // "Done" only when there is a summary to show (card 201: the one phase of a record).
  const told = entryPhase(
    item,
    summaryStateOf(
      item,
      summaryScreen && status === "done" ? { running: briefRunning, kept } : {},
    ),
  ).shown;
  // An error or a stop is one phase: Needs attention (card 201, 209).
  const attention = entryPhase(item, "none").phase === "attention";
  // What the screen reader hears: a new state or stage, and each quarter.
  const quarter = Math.floor((processing?.percent ?? 0) / 25) * 25;
  const announcement = processing
    ? [
        t(`processing.stage.${processing.stage}`),
        processing.part ? t(partKey(processing.stage), processing.part) : "",
        quarter > 0 ? `${quarter}%` : "",
      ]
        .filter(Boolean)
        .join(", ")
    : t(`status.${told}`, { defaultValue: t("status.pending") });
  // Only what concerns this record: no summary for who asked for the text, no
  // word about images where there are none.
  const reasons = (item.reasons ?? []).filter(
    ({ field, reasonCode }) =>
      !(field === "generateBrief" && item.scenario === "text") &&
      !(reasonCode === "visionInput" && !isImageOrDocument(item.source)),
  );
  const notApplied = [
    ...new Set(
      reasons.map(({ field, reasonCode }) =>
        // Nothing is left out here: the result comes, only later.
        reasonCode === "accelerationFailed"
          ? t("processing.acceleration_failed")
          : reasonCode === "audioShorterThanHeader"
            ? t("processing.audio_short")
            : t("processing.not_applied.line", {
              what: t(`processing.not_applied.field.${field}`, {
                defaultValue: t("processing.not_applied.field.other"),
              }),
              why: t(`processing.not_applied.why.${reasonCode}`, {
                defaultValue: t("processing.not_applied.why.other"),
              }),
            }),
      ),
    ),
  ];
  // The one thing to do after a refusal; waiting helps only against "slow down".
  const refusedNext =
    signIn.cookiesFromBrowser === "firefox"
      ? refusal === "rateLimited"
        ? "wait"
        : "signInFirefox"
      : refusal === "rateLimited"
        ? "waitOrFirefox"
        : "firefox";
  const button = (name: RecordPrimary) => (primary === name ? "primary" : undefined);
  const retryButton = (describedBy?: string, className?: string, held = false) =>
    canRetry ? (
      <button
        type="button"
        className={className}
        title={tQueue("subtask.retry_title")}
        aria-label={tQueue("subtask.retry_aria")}
        aria-describedby={describedBy}
        disabled={retryDisabled || held}
        onClick={onRetry}
      >
        ↻ {tQueue("load_error.retry")}
      </button>
    ) : null;
  const retry = retryButton(undefined, button("retry"));
  const failure =
    status === "error" && !refusal
      ? classifyError({
          detail: error,
          stage: failed === acquire ? "acquire" : "transcribe",
          kind: item.kind,
          failureKind: failed.failureKind,
        })
      : null;
  const saved = item.transcriptPath?.trim()
    ? "text"
    : keepsWork(item)
      ? "work"
      : item.kind === "url"
        ? "link"
        : "file";
  // The one thing to do about the failure, when it is not to repeat.
  const part = failure?.part;
  // The summary is made after the text, so its failures say so first.
  const ofSummary =
    failure?.code === "summaryNotSetUp" || /^Brief generation failed/.test(error ?? "");
  const field = failure && fieldForError(failure.code, ofSummary, settings, error);
  const way: Partial<Record<ErrorAction, () => void>> = {
    settings:
      field && onOpenSetting
        ? () => onOpenSetting(field)
        : (ofSummary && onSetUpService) || onSwitchLocal,
    install: onFix && part ? () => onFix(part) : undefined,
    chooseFolder: onChooseFolder,
    addAgain: onAddAgain,
    openLink: item.kind === "url" ? () => onOpenSubtaskLink(item.source) : undefined,
    anotherLanguage: onRedo,
  };
  // A failure the program names a component for has the buttons of that component.
  const component = components && !api ? failure?.component : undefined;
  const refresh = components?.refresh;
  useEffect(() => {
    if (component) void refresh?.();
  }, [component, refresh]);
  const fixWords = useFixWords();
  const fix =
    component && components && failure
      ? {
          component,
          store: components,
          way: componentFix(component, failure, failed.failedAt, settings, components, isProbablyWindows()),
        }
      : null;
  const fixSays = fix ? fixWords(fix.component, fix.way) : null;
  // A download goes on: a retry now would run on the old program.
  const downloading = fix?.way.kind === "running";
  const instead = api || fix || !failure ? undefined : way[errorEntry(failure.code).action];
  const retryBeside = Boolean(failure && instead && errorEntry(failure.code).retryBeside);
  // "Retry" is then in the block of the failure, or out of the way under "More".
  const retryShown = fix?.way.kind === "fixed" || fix?.way.kind === "present";
  const service = ofSummary
    ? settings.briefProvider === "openaiCompatible"
      ? serviceLabel(settings.briefBaseUrl).name
      : "Gemini"
    : /Gemini error/.test(error ?? "")
      ? "Gemini"
      : serviceLabel(settings.apiBaseUrl).name;
  const drive = /^[A-Za-z]:/.exec(settings.outputDir ?? "")?.[0];
  const errorValues: Record<string, string> = {
    service,
    place: drive
      ? t("errors.diskFull.drive", { letter: drive })
      : t("errors.diskFull.folder", { path: plainPath(settings.outputDir ?? "") }),
    // "Retry" goes on from what is kept only where there is something kept.
    ...(failure?.code === "diskFull" && keepsWork(item) && { context: "keeps" }),
    ...(failure?.code === "downloaderOutdated" && youtube && { context: "youtube" }),
  };
  const summaryAction = briefRunning ? (
    <button type="button" onClick={onCancelBrief}>
      {tQueue("btn.stop_brief")}
    </button>
  ) : !api && showBrief && ready ? (
    <button type="button" aria-describedby="result-summary-note" onClick={onBrief}>
      {t("result.summary")}
    </button>
  ) : null;
  const text =(more: Partial<ComponentProps<typeof ResultText>> = {}) => (
    <ResultText
      components={components}
      item={item}
      path={ready!}
      settings={settings}
      main={primary === "open"}
      summary={summaryAction}
      summaryRunning={briefRunning}
      redoDisabled={retryDisabled}
      onRedo={onRedo}
      onOpenFile={onOpenFile}
      onReveal={onReveal}
      onSwitchLocal={onSwitchLocal}
      onSwitchToGroq={onSwitchToGroq}
      onNoSpeech={onNoSpeech}
      onRecord={onRecord}
      {...more}
    />
  );
  // A finished record says where it is saved next to its text. An empty file
  // is not offered.
  const savedAs = result && !ready && !silent ? (
    <p className="record-note">
      {t("record.saved_as")} <span className="record-path">{plainPath(result)}</span>
    </p>
  ) : null;

  const added = item.createdAt
    ? t("record.added", { date: new Date(item.createdAt).toLocaleDateString(i18n.language) })
    : "";
  const sourceTip = [
    `${t(`kind.${item.kind}`)}: ${item.kind === "url" ? item.source : plainPath(item.source)}`,
    added,
  ]
    .filter(Boolean)
    .join(" · ");
  // "Done · Russian · 24 min": only what is known.
  const spoken = item.language ?? item.detectedLanguage;
  const minutes = stored?.durationMs ? Math.max(1, Math.round(stored.durationMs / 60_000)) : 0;
  const metaMore = [
    spoken ? tQueue(`language.options.${spoken}`, { defaultValue: spoken }) : "",
    minutes ? t("record.minutes", { count: minutes }) : "",
  ].filter(Boolean);
  const labels = {
    speakerLabel: t("transcript.speaker", { n: "{n}" }),
    lostLabel: t("transcript.lost", { from: "{from}", to: "{to}" }),
  };

  return (
    <article className="record">
      <header className="record-head">
        <p className="sr-only" role="status" aria-live="polite" data-testid="record-announce">
          {announcement}
        </p>
        {/* One line (card 211): the name, then a short state. The source is in the tooltip. */}
        <h2 data-testid="record-title" title={heading}>{heading}</h2>
        <p className="record-meta" data-testid="record-meta" title={sourceTip}>
          <span className={`state-label state-badge state--${told}`}>
            <StatusMark status={told} />
            <span>{t(attention ? "status.attention" : `status.${told}`)}</span>
          </span>
          {attention ? <span> · {t(`status.${told}`)}</span> : null}
          {metaMore.map((part) => (
            <span key={part}> · {part}</span>
          ))}
        </p>
        {/* The same words for a screen reader: a tooltip is not read. */}
        <p className="sr-only" data-testid="record-source">
          {t(`kind.${item.kind}`)} ·{" "}
          {item.kind === "url" ? (
            item.source
          ) : (
            <span title={plainPath(item.source)}>{item.source.split(/[\\/]/).pop() || item.source}</span>
          )}
          {added ? <> · {added}</> : null}
        </p>
      </header>

      <div className="record-card">
        {/* On a finished or stopped record there is nothing left to choose (card 216). */}
        {ready || silent || stopped || api ? null : (
          <div className="record-language-row">
            <label className="record-language">
              <span>{t("record.language")}</span>
              <LanguageSelect item={item} title={heading} onChange={onLanguageChange} />
            </label>
            {languageForAll ? (
              <button type="button" onClick={languageForAll.apply}>
                {t("batch.language_all", { count: languageForAll.count })}
              </button>
            ) : null}
          </div>
        )}

        {processing ? (
          <>
            <WorkSteps
              processing={processing}
              withSummary={item.scenario === "summary" || briefRunning}
            />
            <ProcessingPanel processing={processing} />
          </>
        ) : null}
        {/* A summary alone has its own "Stop Brief" below. */}
        {inRun && !briefRunning && ["pending", "waiting", "running"].includes(status) ? (
          <div className="record-stop">
            <button type="button" onClick={onStop}>
              {t("processing.stop")}
            </button>
            {/* Nothing starts over for a record that has not started yet. */}
            {!api && (working || after === "keeps") ? <span>{t(`processing.stop_${stopNote}`)}</span> : null}
          </div>
        ) : null}

        {refusal ? (
          <div className="record-refused">
            <p className="refused-next" data-testid="refused-next">
              {t(`processing.refused_next.${refusedNext}`)}
            </p>
            {/* Right under the words that name it, above the fold at 800×600. */}
            {retry}
            <SignInTrouble
              todo={false}
              reason={refusal}
              settings={signIn}
              onUseFirefox={onUseFirefox}
              details={error && redactSecrets(error)}
            />
          </div>
        ) : failure ? (
          <ErrorBlock
            code={failure.code}
            kept={saved}
            testId="record-problem"
            details={error}
            values={errorValues}
            // Card 220: the window has no "Retry" for a job of the API.
            hint={api ? t("api.failed_hint") : fixSays?.hint}
            title={fixSays?.title}
            done={fixSays?.done}
            state={fix?.way.kind}
            more={fix ? <FixSource fix={fix.way} /> : undefined}
            button={(label, describedBy) =>
              fix ? (
                <ComponentFix
                  component={fix.component}
                  fix={fix.way}
                  store={fix.store}
                  blocked={retryDisabled}
                  primary={primary === "retry"}
                  describedBy={describedBy}
                  retry={retryButton}
                  onOpenSetting={onOpenSetting}
                  onAddFile={onAddAgain}
                />
              ) : instead ? (
                <>
                  <button
                    type="button"
                    className={button("retry")}
                    aria-describedby={describedBy}
                    onClick={instead}
                  >
                    {label}
                  </button>
                  {retryBeside ? retryButton(describedBy) : null}
                </>
              ) : (
                retryButton(describedBy, button("retry"))
              )
            }
          />
        ) : null}
        {silent ? (
          <ErrorBlock
            code="noSpeech"
            kept="text"
            testId="record-nospeech"
            details={transcribe.detail}
            button={(label, describedBy) => (
              <button
                type="button"
                className={button("open")}
                aria-describedby={describedBy}
                disabled={retryDisabled}
                onClick={onRedo}
              >
                {label}
              </button>
            )}
          />
        ) : null}
        {gpuFallback && status !== "error" ? (
          <ErrorBlock
            code="gpuFallback"
            kept="work"
            testId="record-gpu"
            button={(label, describedBy) => (
              <button
                type="button"
                aria-describedby={describedBy}
                disabled={!onSwitchLocal}
                onClick={onSwitchLocal}
              >
                {label}
              </button>
            )}
          />
        ) : null}
        {stopped && !api ? (
          <p className="record-note">
            {t(`processing.stopped_${after}`)}
            {subtasks.some((s) => s.status === "done") ? ` ${t("processing.saved_stay")}` : ""}
          </p>
        ) : null}
        {/* Above the text too: on a long one nobody sees what is under it. */}
        {item.reused && transcribe.status === "done" ? (
          <div className="record-reused">
            <p>
              {t("record.reused")} {t("record.redo_hint")}
            </p>
            <button type="button" disabled={retryDisabled} onClick={onRedo}>
              {t("record.redo")}
            </button>
          </div>
        ) : null}
        {/* Above the text: a wrong language spoils all of it (card 135). */}
        {ready && onRedoInLanguage ? (
          <DetectedLanguage item={item} disabled={retryDisabled} onRedoIn={onRedoInLanguage} />
        ) : null}
        {/* What worked comes first, then what was not made. */}
        {item.summaryIssue === "summaryFailed" && !briefRunning && !summaryScreen && !silent ? (
          <p className="record-note record-partial" role="status">
            {t(waitsForConsent(item) ? "processing.summary_waits" : "processing.summary_failed")}
          </p>
        ) : null}
        {/* Summary mode: the speakers are told apart by themselves (card 214). */}
        {summaryScreen && ready && status === "done" ? (
          <SpeakersAuto itemId={item.id} path={ready} components={components} />
        ) : null}
        {tabsShown ? (
          <RecordTabs
            active={tab}
            onPick={pick}
            summary={
              // A summary record keeps its screen mounted: the head asks it what is kept.
              tab === "summary" || summaryScreen ? (
                <LazyBoundary>
                  <SummaryView
                    // Another transcript is another summary.
                    key={ready}
                    item={item}
                    path={ready!}
                    settings={settings}
                    main={primary === "open" && tab === "summary"}
                    running={briefRunning}
                    onStop={onCancelBrief}
                    onRepeat={onBrief}
                    onSetUp={onSetUpSummary}
                    onOpenFile={onOpenFile}
                    onReveal={onReveal}
                    showText={summaryScreen}
                    onShowInText={showInText}
                    transcript={(slot) =>
                      tab === "summary" ? text({ ...slot, summary: null, summaryRunning: false }) : null
                    }
                    onKept={onKept}
                  />
                </LazyBoundary>
              ) : null
            }
            text={
              tab === "text" ? (
                <>
                  {item.summaryIssue === "summaryNotConfigured" ? (
                    <p className="record-note" role="status">
                      {tQueue("msg.summary_not_configured", { label: heading })}
                    </p>
                  ) : null}
                  {text({
                    ...(summaryScreen ? { summary: null, summaryRunning: false } : {}),
                    jump: leadJump,
                  })}
                </>
              ) : null
            }
          />
        ) : ready ? (
          <>
            {item.summaryIssue === "summaryNotConfigured" ? (
              <p className="record-note" role="status">
                {tQueue("msg.summary_not_configured", { label: heading })}
              </p>
            ) : null}
            {text()}
          </>
        ) : null}
        {savedAs}
        {notApplied.length > 0 ? (
          <ul className="record-note record-not-applied" data-testid="record-not-applied">
            {notApplied.map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
        ) : null}

        {subtasks.length > 0 ? (
          <div data-testid="queue-subtasks-row">
            <SubtaskList
              subtasks={subtasks}
              activeIndex={working ? progress?.subtaskIndex : undefined}
              stopped={stopped}
              canRetry={!retryDisabled && !downloading}
              onOpen={onOpenSubtaskLink}
              onRetry={onRetry}
            />
          </div>
        ) : null}

        <div className="record-actions" hidden={ready !== undefined && !canRetry}>
          {stopped && !api ? (
            <button
              type="button"
              className={button("continue")}
              disabled={continueDisabled}
              onClick={onContinue}
            >
              {t("record.continue")}
            </button>
          ) : null}
          {stopped || refusal || failure ? null : retry}
          {result && !ready && !silent ? (
            <>
              <button
                type="button"
                className={button("open")}
                onClick={() => onOpenFile(result)}
              >
                {tQueue("actions.open_file")}
              </button>
              <button type="button" onClick={() => onReveal(result)}>
                {tQueue("actions.show_in_folder")}
              </button>
            </>
          ) : null}
          {ready || silent ? null : summaryAction}
          {/* Under a fix it stays in sight: "Details" is the one thing to unfold. */}
          {fix && !retryShown && !stopped
            ? retryButton(downloading ? "error-hint-record-problem" : undefined, undefined, downloading)
            : null}
          {/* With another way on, starting the step over is out of the way. */}
          {(stopped || instead) && !retryBeside && retry ? (
            <details className="record-more">
              <summary>{t("record.more")}</summary>
              {retry}
            </details>
          ) : null}
        </div>
      </div>

      <div className="record-remove">
        <DeleteRecord
          key={item.id}
          record={stored}
          stops={isActiveApiItem(item)}
          stamps={settings.copyWithTimestamps}
          {...labels}
          onRemove={onRemove}
        />
      </div>
    </article>
  );
}
