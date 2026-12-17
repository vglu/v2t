/**
 * What the records keep on disk (card 165, design §5): the size on view, and the only
 * two mass cleanings — all saved audio, and the records whose row is not in the list.
 * Neither touches the files of the result folder. There is no cleaning by age.
 */
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  countUnlistedRecords,
  deleteAllRecordAudio,
  deleteUnlistedRecords,
  recordsSizes,
  type RecordsSizes,
  storedSize,
} from "../../lib/record/record";
import { Dialog } from "../Modal";

type Ask = { kind: "audio" } | { kind: "unlisted"; count: number };
type Said = { text: string; alert: boolean };

export function RecordsSection() {
  const { t, i18n } = useTranslation("settings");
  const [sizes, setSizes] = useState<RecordsSizes | "unavailable" | null>(null);
  const [ask, setAsk] = useState<Ask>();
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState<Said>();
  const bodyId = useId();
  const alive = useRef(true);

  const load = useCallback(async () => {
    try {
      const found = await recordsSizes();
      // A transport without the command (nothing to say) shows nothing.
      if (alive.current) setSizes(found ?? null);
    } catch {
      if (alive.current) setSizes("unavailable");
    }
  }, []);

  useEffect(() => {
    alive.current = true;
    void load();
    return () => {
      alive.current = false;
    };
  }, [load]);

  if (sizes === null) return null;

  const failure = (error: unknown): Said => {
    const message = error instanceof Error ? error.message : String(error);
    return {
      text: t(message.startsWith("records-queue-unreadable") ? "records.queue_unreadable" : "records.failed"),
      alert: true,
    };
  };

  async function askUnlisted() {
    setSaid(undefined);
    setBusy(true);
    try {
      const count = Number(await countUnlistedRecords()) || 0;
      if (count === 0) setSaid({ text: t("records.unlisted_none"), alert: false });
      else setAsk({ kind: "unlisted", count });
    } catch (error) {
      setSaid(failure(error));
    } finally {
      setBusy(false);
    }
  }

  async function confirm() {
    if (!ask) return;
    setBusy(true);
    try {
      if (ask.kind === "audio") {
        await deleteAllRecordAudio();
        setSaid({ text: t("records.audio_done"), alert: false });
      } else {
        const count = Number(await deleteUnlistedRecords()) || 0;
        setSaid({ text: t("records.unlisted_done", { count }), alert: false });
      }
      setAsk(undefined);
      await load();
    } catch (error) {
      setAsk(undefined);
      setSaid(failure(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section
      className="settings-group"
      data-testid="settings-records"
      aria-label={t("records.title")}
    >
      <h3>{t("records.title")}</h3>
      {sizes === "unavailable" ? (
        <p className="setting-path">{t("records.unavailable")}</p>
      ) : (
        <>
          <p className="setting-path" data-testid="records-size">
            {t("records.size", { size: storedSize(sizes.bytes, i18n.language) })}
          </p>
          <p className="hint">{t("records.hint")}</p>
          <div className="setting-row">
            <button
              type="button"
              disabled={busy}
              onClick={() => {
                setSaid(undefined);
                setAsk({ kind: "audio" });
              }}
            >
              {t("records.delete_audio")}
            </button>
            <button type="button" disabled={busy} onClick={() => void askUnlisted()}>
              {t("records.delete_unlisted")}
            </button>
          </div>
        </>
      )}
      <p
        className={said?.alert ? "setting-error" : "hint"}
        role={said?.alert ? "alert" : "status"}
      >
        {said?.text ?? ""}
      </p>
      {ask ? (
        <Dialog
          title={t(ask.kind === "audio" ? "records.audio_title" : "records.unlisted_title")}
          onClose={() => !busy && setAsk(undefined)}
          describedBy={bodyId}
        >
          <p id={bodyId}>
            {ask.kind === "audio"
              ? t("records.audio_body")
              : t("records.unlisted_body", { count: ask.count })}
          </p>
          <div className="modal-actions">
            <button type="button" disabled={busy} onClick={() => setAsk(undefined)}>
              {t("records.cancel")}
            </button>
            <button type="button" className="primary" disabled={busy} onClick={() => void confirm()}>
              {t(ask.kind === "audio" ? "records.audio_confirm" : "records.unlisted_confirm")}
            </button>
          </div>
        </Dialog>
      ) : null}
    </section>
  );
}
