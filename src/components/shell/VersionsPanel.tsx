/**
 * Card 159: the versions of a record. "Original" (what the program heard), the
 * snapshots, "Now"; any two are compared, and only the phrases that differ are
 * listed, with the words that differ in them. "Restore" is a change of the text
 * like any other: a new revision, taken back by one undo.
 */
import { useEffect, useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Editor } from "../../lib/record/edits";
import { clock } from "../../lib/record/layout";
import type { RecordDoc } from "../../lib/record/record";
import {
  type Comparison,
  compareBodies,
  type TextChange,
  type VersionInfo,
  type VersionRef,
  versionKey,
  versionPorts,
  wordDiff,
} from "../../lib/record/versions";

/** Rows drawn at a time; the count above them is of all. */
export const PAGE = 100;

type Props = {
  doc: RecordDoc;
  editor: Editor;
  /** Brings the phrase into view in the text. */
  onShow: (phraseId: number) => void;
  /** Plays from the start of a phrase; absent where there is nothing to play. */
  onPlay?: (phraseId: number, startMs: number) => void;
  onClose: () => void;
  ports?: typeof versionPorts;
};

function Words({ change }: { change: TextChange }) {
  const parts = useMemo(() => wordDiff(change.before, change.after), [change]);
  return (
    <span className="rt-versions-words">
      {parts.map((part, i) =>
        part.kind === "removed" ? (
          <del key={i}>{part.text}</del>
        ) : part.kind === "added" ? (
          <ins key={i}>{part.text}</ins>
        ) : (
          <span key={i}>{part.text}</span>
        ),
      )}
    </span>
  );
}

export function VersionsPanel({ doc, editor, onShow, onPlay, onClose, ports = versionPorts }: Props) {
  const { t, i18n } = useTranslation("shell");
  const ids = { was: useId(), is: useId(), name: useId() };
  const [list, setList] = useState<VersionInfo[] | null>(null);
  const [chosen, setChosen] = useState<{ was?: VersionRef; is: VersionRef }>({ is: { kind: "now" } });
  const [label, setLabel] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<"read" | "save" | "restore" | null>(null);
  const [saved, setSaved] = useState(false);
  const [result, setResult] = useState<{ key: string; comparison: Comparison } | null>(null);
  const [rows, setRows] = useState({ texts: PAGE, speakers: PAGE });
  const revision = doc.revision ?? 0;

  useEffect(() => {
    let current = true;
    ports
      .list(doc.id)
      .then((found) => current && (setList(found), setProblem(null)))
      .catch(() => current && setProblem("read"));
    return () => {
      current = false;
    };
  }, [doc.id, revision, ports]);

  const has = (ref: VersionRef | undefined) =>
    ref !== undefined && (list ?? []).some((info) => versionKey(info.version) === versionKey(ref));
  // The newest snapshot is what the text was a moment ago; without one, the original.
  const newest = [...(list ?? [])].reverse().find((info) => info.version.kind === "saved");
  const fallback: VersionRef = newest?.version ?? { kind: "original" };
  const was = has(chosen.was) ? chosen.was! : fallback;
  const is = has(chosen.is) ? chosen.is : ({ kind: "now" } as VersionRef);
  const pair = list ? `${versionKey(was)}|${versionKey(is)}|${revision}` : null;

  useEffect(() => {
    if (!pair) return;
    let current = true;
    setRows({ texts: PAGE, speakers: PAGE });
    Promise.all([ports.body(doc.id, was), ports.body(doc.id, is)])
      .then(([before, after]) => {
        if (!current) return;
        const comparison = compareBodies(before, after, (n) => t("transcript.speaker", { n }));
        setResult({ key: pair, comparison });
        setProblem(null);
      })
      .catch(() => current && setProblem("read"));
    return () => {
      current = false;
    };
    // `was` and `is` are of `pair`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pair, doc.id, ports, t]);

  const name = (info: VersionInfo) => {
    const { kind } = info.version;
    if (kind === "original") return t("versions.original");
    if (kind === "now") return t("versions.now");
    const reason = t(`versions.reason.${info.reason}`, { defaultValue: info.reason ?? "" });
    return info.label ? `${reason}: ${info.label}` : reason;
  };
  const when = (info: VersionInfo) =>
    info.createdAt ? new Date(info.createdAt).toLocaleString(i18n.language) : "";
  const optionName = (info: VersionInfo) => [name(info), when(info)].filter(Boolean).join(" · ");

  async function run(work: () => Promise<boolean>, failure: "save" | "restore") {
    setBusy(true);
    setProblem(null);
    setSaved(false);
    try {
      if (!(await work())) setProblem(failure);
    } catch {
      setProblem(failure);
    } finally {
      setBusy(false);
    }
  }

  const save = () =>
    run(async () => {
      // What is typed is stored first, so that the version holds it.
      if (!(await editor.flush())) return false;
      await ports.save(doc.id, "manual", label.trim() || undefined);
      setLabel("");
      setSaved(true);
      setList(await ports.list(doc.id));
      return true;
    }, "save");

  const restore = (version: VersionRef) => run(() => editor.restoreVersion(version), "restore");

  const out = result && result.key === pair ? result.comparison : null;
  const go = (anchor: number | null, startMs: number | null, play: boolean) => {
    if (anchor !== null) onShow(anchor);
    if (play && anchor !== null && startMs !== null) onPlay?.(anchor, startMs);
  };
  const row = (anchor: number | null, startMs: number | null) => {
    if (startMs === null) return <span className="rt-replace-time">—</span>;
    const time = clock(startMs);
    return (
      <span className="rt-versions-at">
        <button
          type="button"
          className="rt-replace-time"
          disabled={anchor === null}
          aria-label={t("versions.go", { time })}
          onClick={() => go(anchor, startMs, false)}
        >
          {time}
        </button>
        {onPlay ? (
          <button
            type="button"
            disabled={anchor === null}
            aria-label={t("versions.play", { time })}
            onClick={() => go(anchor, startMs, true)}
          >
            <span aria-hidden="true">▶</span>
          </button>
        ) : null}
      </span>
    );
  };
  const speakerName = (value: string | null) => value ?? t("versions.no_speaker");

  return (
    <section className="rt-replace rt-versions" aria-label={t("versions.title")}>
      <div className="rt-replace-head">
        <h3>{t("versions.title")}</h3>
        <button type="button" onClick={onClose}>
          {t("versions.close")}
        </button>
      </div>

      <div className="rt-replace-fields">
        <label htmlFor={ids.name}>{t("versions.save_label")}</label>
        <input
          id={ids.name}
          type="text"
          value={label}
          maxLength={100}
          autoComplete="off"
          onChange={(event) => setLabel(event.target.value)}
        />
      </div>
      <div className="rt-replace-buttons">
        <button type="button" disabled={busy} onClick={() => void save()}>
          {t("versions.save")}
        </button>
        {saved ? (
          <span role="status" className="rt-count">
            {t("versions.saved")}
          </span>
        ) : null}
      </div>

      {list ? (
        <ul className="rt-versions-list" aria-label={t("versions.list")}>
          {list.map((info) => (
            <li key={versionKey(info.version)}>
              <span className="rt-versions-name">{name(info)}</span>
              <span className="rt-replace-time">{when(info)}</span>
              {info.version.kind !== "now" ? (
                <button
                  type="button"
                  disabled={busy}
                  aria-label={t("versions.restore_aria", { name: name(info) })}
                  onClick={() => void restore(info.version)}
                >
                  {t("versions.restore")}
                </button>
              ) : null}
            </li>
          ))}
        </ul>
      ) : problem ? null : (
        <p className="rt-count" role="status">
          {t("versions.loading")}
        </p>
      )}

      {list ? (
        <div className="rt-replace-fields">
          <label htmlFor={ids.was}>{t("versions.was")}</label>
          <select
            id={ids.was}
            value={versionKey(was)}
            onChange={(event) =>
              setChosen({ ...chosen, was: list.find((i) => versionKey(i.version) === event.target.value)?.version })
            }
          >
            {list.map((info) => (
              <option key={versionKey(info.version)} value={versionKey(info.version)}>
                {optionName(info)}
              </option>
            ))}
          </select>
          <label htmlFor={ids.is}>{t("versions.is")}</label>
          <select
            id={ids.is}
            value={versionKey(is)}
            onChange={(event) =>
              setChosen({
                ...chosen,
                is: list.find((i) => versionKey(i.version) === event.target.value)?.version ?? is,
              })
            }
          >
            {list.map((info) => (
              <option key={versionKey(info.version)} value={versionKey(info.version)}>
                {optionName(info)}
              </option>
            ))}
          </select>
        </div>
      ) : null}

      {problem ? (
        <p className="record-note record-partial" role="alert">
          {t(`versions.failed_${problem}`)}
        </p>
      ) : null}

      {out ? (
        <>
          <p className="rt-count" role="status" data-testid="versions-count">
            {out.texts.length || out.speakers.length
              ? t("versions.counts", { texts: out.texts.length, speakers: out.speakers.length })
              : t("versions.same")}
          </p>
          {out.first && out.first.anchor !== null ? (
            <div className="rt-replace-buttons">
              <button
                type="button"
                onClick={() => go(out.first!.anchor, out.first!.startMs, Boolean(onPlay))}
              >
                {t("versions.first")}
              </button>
            </div>
          ) : null}

          {out.texts.length ? (
            <>
              <h4>{t("versions.texts")}</h4>
              <ul className="rt-replace-list" aria-label={t("versions.texts")}>
                {out.texts.slice(0, rows.texts).map((change, i) => (
                  <li key={i} className="rt-versions-row">
                    {row(change.anchor, change.startMs)}
                    <Words change={change} />
                  </li>
                ))}
              </ul>
              {out.texts.length > rows.texts ? (
                <button type="button" onClick={() => setRows({ ...rows, texts: rows.texts + PAGE })}>
                  {t("versions.more", { n: out.texts.length - rows.texts })}
                </button>
              ) : null}
            </>
          ) : null}

          {out.speakers.length ? (
            <>
              <h4>{t("versions.speakers")}</h4>
              <ul className="rt-versions-tally" aria-label={t("versions.tally")}>
                {out.speakerTally.map((tally) => (
                  <li key={`${tally.from}\u0000${tally.to}`}>
                    {t("versions.arrow", { from: speakerName(tally.from), to: speakerName(tally.to) })}
                    {": "}
                    {tally.count}
                  </li>
                ))}
              </ul>
              <ul className="rt-replace-list" aria-label={t("versions.speakers")}>
                {out.speakers.slice(0, rows.speakers).map((change, i) => (
                  <li key={i} className="rt-versions-row">
                    {row(change.anchor, change.startMs)}
                    <span>{t("versions.arrow", { from: speakerName(change.from), to: speakerName(change.to) })}</span>
                  </li>
                ))}
              </ul>
              {out.speakers.length > rows.speakers ? (
                <button
                  type="button"
                  onClick={() => setRows({ ...rows, speakers: rows.speakers + PAGE })}
                >
                  {t("versions.more", { n: out.speakers.length - rows.speakers })}
                </button>
              ) : null}
            </>
          ) : null}
        </>
      ) : null}
    </section>
  );
}
