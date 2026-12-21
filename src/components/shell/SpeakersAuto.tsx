/**
 * Card 214: in the summary mode the speakers are told apart without a click. This stands above the
 * tabs, so it works whichever tab is open and whether the text is folded or not. It says something
 * only while it works, when the component must be installed, and once when it is done.
 */
import { useEffect, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { SPEAKERS } from "../../lib/componentsView";
import { findRecord, fileSize, type RecordDoc } from "../../lib/record/record";
import { autoTried, separateSpeakers, speakerRuns, stopSeparation } from "../../lib/record/speakers";
import { type ComponentsStore, keyOf } from "../../lib/useComponents";

export function SpeakersAuto({
  itemId,
  path,
  components,
}: {
  itemId: string;
  path: string;
  components?: ComponentsStore;
}) {
  const { t, i18n } = useTranslation("shell");
  const [doc, setDoc] = useState<RecordDoc | null>(null);
  useEffect(() => {
    let current = true;
    setDoc(null);
    void findRecord(itemId, path).then((found) => {
      if (current) setDoc(found.doc);
    });
    return () => {
      current = false;
    };
  }, [itemId, path]);

  const run = useSyncExternalStore(speakerRuns.subscribe, () => (doc ? speakerRuns.get(doc.id) : undefined));
  const status = components?.components.find((c) => c.name === SPEAKERS);
  const loaded = components?.loaded;
  const refresh = components?.refresh;
  useEffect(() => {
    if (loaded === false) void refresh?.();
  }, [loaded, refresh]);

  // Only a record with times, its own sound and nobody told apart yet; and only once.
  const wanted = Boolean(doc?.hasTimes && doc.hasAudioCopy && doc.speakers.length === 0);
  const fresh = wanted && doc !== null && !autoTried.has(doc.id);
  const missing = status ? status.source === null : false;
  const known = components ? loaded === true && status !== undefined : true;
  useEffect(() => {
    if (!fresh || !doc || !known || missing || run) return;
    autoTried.add(doc.id);
    void separateSpeakers(doc, null);
  }, [fresh, doc, known, missing, run]);

  const downloading = components?.running[keyOf("component", SPEAKERS)] === "download";
  const problem = components?.problems[keyOf("component", SPEAKERS)];
  const running = run?.phase === "running" || run?.phase === "applying";
  const percent = run?.phase === "running" && run.percent > 0 ? run.percent : undefined;

  if (!doc) return null;
  const offer = fresh && known && missing;
  if (running && run) {
    return (
      <div className="record-note speakers-auto" data-testid="speakers-auto">
        <p role="status">
          {percent === undefined ? t("speakers.preparing") : t("speakers.running", { percent })}
        </p>
        <progress aria-label={t("speakers.title")} max={100} value={percent} />
        {run.phase === "running" ? (
          <button type="button" onClick={() => void stopSeparation(doc.id)}>
            {t("speakers.stop")}
          </button>
        ) : null}
      </div>
    );
  }
  if (offer) {
    return (
      <div className="record-note speakers-auto" data-testid="speakers-auto">
        <p>{t("speakers.need", { size: fileSize(status?.sizeBytes ?? 0, i18n.language) })}</p>
        {downloading ? (
          <p role="status">
            {t("speakers.installing")}{" "}
            <button type="button" onClick={() => void components?.cancel("component", SPEAKERS)}>
              {t("speakers.stop")}
            </button>
          </p>
        ) : (
          <button type="button" onClick={() => void components?.update(SPEAKERS)}>
            {t("speakers.install")}
          </button>
        )}
        {problem && !downloading ? <p role="alert">{t("speakers.install_failed")}</p> : null}
      </div>
    );
  }
  if (run?.phase === "failed" && autoTried.has(doc.id)) {
    const code = run.code;
    const key =
      code === "speakers-no-speech"
        ? "speakers.no_speech"
        : code === "speakers-no-audio"
          ? "speakers.no_audio"
          : code === "speakers-busy"
            ? "speakers.busy"
            : "speakers.failed";
    return (
      <p className="record-note speakers-auto" role="alert" data-testid="speakers-auto">
        {t(key)}
      </p>
    );
  }
  if (run?.phase === "done") {
    return (
      <p className="record-note speakers-auto" role="status" data-testid="speakers-auto">
        {t("speakers.done", { count: run.count })} {t("speakers.auto_note")}
      </p>
    );
  }
  return null;
}
