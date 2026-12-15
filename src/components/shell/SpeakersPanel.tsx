/** Card 156: the button that tells speakers apart, beside the text of a record. */
import { type FormEvent, useEffect, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { SPEAKERS } from "../../lib/componentsView";
import { fileSize, type RecordDoc } from "../../lib/record/record";
import { separateSpeakers, speakerRuns, stopSeparation } from "../../lib/record/speakers";
import { type ComponentsStore, keyOf } from "../../lib/useComponents";

/** More people than this is a mistake of typing. */
const MOST = 32;

export function SpeakersPanel({
  doc,
  components,
}: {
  doc: RecordDoc;
  components?: ComponentsStore;
}) {
  const { t, i18n } = useTranslation("shell");
  const run = useSyncExternalStore(speakerRuns.subscribe, () => speakerRuns.get(doc.id));
  const [count, setCount] = useState("");
  const [noAudio, setNoAudio] = useState(false);
  const [asked, setAsked] = useState(false);
  const has = doc.speakers.length > 0;
  const [open, setOpen] = useState(false);
  const running = run?.phase === "running" || run?.phase === "applying";
  // No figure: nothing came yet, or the result is being put into the text.
  const percent = run?.phase === "running" && run.percent > 0 ? run.percent : undefined;

  const status = components?.components.find((c) => c.name === SPEAKERS);
  const loaded = components?.loaded;
  const refresh = components?.refresh;
  useEffect(() => {
    if (loaded === false) void refresh?.();
  }, [loaded, refresh]);
  // What the run said belongs to this visit.
  useEffect(() => () => speakerRuns.forget(doc.id), [doc.id]);

  const code = run?.phase === "failed" ? run.code : null;
  const missing = status ? status.source === null : code === "speakers-not-installed";
  const offer = missing && (asked || code === "speakers-not-installed");
  const downloading = components?.running[keyOf("component", SPEAKERS)] === "download";
  const problem = components?.problems[keyOf("component", SPEAKERS)];

  function start(event: FormEvent) {
    event.preventDefault();
    setNoAudio(!doc.hasAudioCopy);
    if (!doc.hasAudioCopy) return;
    speakerRuns.forget(doc.id);
    setAsked(true);
    if (missing) return;
    const people = Math.trunc(Number(count));
    void separateSpeakers(doc, people >= 1 ? Math.min(people, MOST) : null);
  }

  const error = noAudio
    ? "speakers.no_audio"
    : code === null || code === "speakers-not-installed"
      ? null
      : code === "speakers-no-audio"
        ? "speakers.no_audio"
        : code === "speakers-busy"
          ? "speakers.busy"
          : code === "speakers-no-speech"
            ? "speakers.no_speech"
            : "speakers.failed";

  return (
    <aside className="rt-side rt-speakers" aria-label={t("speakers.title")}>
      {has && !open && !running ? (
        <button type="button" className="text-link" onClick={() => setOpen(true)}>
          {t("speakers.again")}
        </button>
      ) : (
        <>
          <h3>{t("speakers.title")}</h3>
          {running ? (
            <>
              {/* The program gives figures only for its last stage: no "0%" before it. */}
              <p role="status">
                {percent === undefined ? t("speakers.preparing") : t("speakers.running", { percent })}
              </p>
              <progress aria-label={t("speakers.title")} max={100} value={percent} />
              <p className="rt-speakers-note">{t("speakers.meanwhile")}</p>
              {run.phase === "running" ? (
                <button type="button" onClick={() => void stopSeparation(doc.id)}>
                  {t("speakers.stop")}
                </button>
              ) : null}
            </>
          ) : (
            <form onSubmit={start} noValidate>
              <label className="rt-speakers-count">
                <span>{t("speakers.count")}</span>
                <input
                  type="number"
                  min={1}
                  max={MOST}
                  inputMode="numeric"
                  value={count}
                  onChange={(event) => setCount(event.target.value)}
                />
              </label>
              <button type="submit" disabled={downloading}>
                {t("speakers.start")}
              </button>
              <p className="rt-speakers-note">
                {t("speakers.hint")}
                {has ? ` ${t("speakers.keeps")}` : ""}
              </p>
            </form>
          )}
        </>
      )}
      {offer && !running ? (
        <div className="rt-speakers-need">
          <p>{t("speakers.need", { size: fileSize(status?.sizeBytes ?? 0, i18n.language) })}</p>
          {downloading ? (
            <p role="status">
              {t("speakers.installing")}{" "}
              <button type="button" onClick={() => void components?.cancel("component", SPEAKERS)}>
                {t("speakers.stop")}
              </button>
            </p>
          ) : components ? (
            <button type="button" onClick={() => void components.update(SPEAKERS)}>
              {t("speakers.install")}
            </button>
          ) : null}
          {problem && !downloading ? <p role="alert">{t("speakers.install_failed")}</p> : null}
        </div>
      ) : null}
      {error ? <p role="alert">{t(error)}</p> : null}
      {run?.phase === "done" ? <p role="status">{t("speakers.done", { count: run.count })}</p> : null}
    </aside>
  );
}
