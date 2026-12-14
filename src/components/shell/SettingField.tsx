/** One control of the settings screen, drawn from its catalogue record (card 102). */
import { useId, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { FieldSaves, FieldStatus, SettingsChange } from "../../lib/fieldSaves";
import type { CatalogText, SettingControl } from "../../lib/settingsCatalog";

export type Option = { value: string; label: string };

/** How a control shows and takes its value. Text-like controls work on strings. */
export type Control = {
  id: string;
  kind: SettingControl;
  label: string;
  hint: string;
  /** The stored value: a boolean for a switch, else the text of it. */
  stored: string | boolean;
  /** The fields to write for what was entered. */
  change: (entered: string | boolean) => SettingsChange;
  options?: Option[];
  /** One entry per line. */
  lines?: boolean;
  /** "Choose…" for a path. */
  pick?: () => Promise<string | null>;
  /** A secret that is saved; it is never put on the screen. */
  hasSecret?: boolean;
  placeholder?: string;
  /** What was saved does not work: the field is marked. */
  invalid?: boolean;
  /** Why it cannot work, what it costs: said under the control. */
  notes?: Array<{ text: string; warn?: boolean; go?: () => void }>;
  /** A long explanation, behind "More". */
  more?: string;
};

export const catalogWords = (
  t: (key: NonNullable<CatalogText["labelKey" | "hintKey"]>) => string,
  entry: CatalogText,
) => ({ label: t(entry.labelKey!), hint: t(entry.hintKey!) });

/** The words for a failed write, by the code of `save_settings`. */
const failureKey = (reason: string) =>
  reason.includes("[diskFull]")
    ? "screen.save_failed_disk_full"
    : reason.includes("[noAccess]")
      ? "screen.save_failed_no_access"
      : "screen.save_failed";

/** The quiet word under a field: nothing, "Saved", or why it is not saved. */
export function SaveState({
  name,
  status,
  unsaved,
  onRetry,
}: {
  /** The label of the field, named in the error. */
  name: string;
  status: FieldStatus | undefined;
  unsaved: boolean;
  onRetry: () => void;
}) {
  const { t } = useTranslation("settings");
  const failed = status?.state === "failed";
  return (
    <div className={failed ? "setting-state setting-state--failed" : "setting-state"}>
      <p role="status" aria-live="polite">
        {status?.state === "saved"
          ? t("screen.saved")
          : status?.state === "saving"
            ? t("screen.saving")
            : !failed && unsaved
              ? t("screen.not_saved")
              : ""}
      </p>
      {failed ? (
        <>
          <p role="alert">{t(failureKey(status.reason), { name })}</p>
          <button type="button" onClick={onRetry}>
            {t("screen.retry")}
          </button>
          <details>
            <summary>{t("screen.save_details")}</summary>
            <pre>{status.reason}</pre>
          </details>
        </>
      ) : null}
    </div>
  );
}

/** The frame of a field: its key for `focusSetting`, and the highlight. */
export function SettingBox({
  name,
  found,
  children,
}: {
  name?: string;
  found?: boolean;
  children: ReactNode;
}) {
  return (
    <div className={found ? "setting setting--found" : "setting"} data-setting={name}>
      {children}
    </div>
  );
}

export function SettingControlView({ control, saves }: { control: Control; saves: FieldSaves }) {
  const { t } = useTranslation("settings");
  // Words the readiness line says too.
  const { t: tReady } = useTranslation("readiness");
  const inputId = useId();
  const hintId = useId();
  const noteId = useId();
  const { id, kind, stored, change, notes = [] } = control;
  const describedBy = notes.length > 0 ? `${noteId} ${hintId}` : hintId;
  const draft = saves.drafts[id] as string | boolean | undefined;
  const shown = draft ?? (kind === "secret" ? "" : stored);
  const status = saves.status[id];
  const save = (value: string | boolean) => void saves.save(id, value, change(value));

  /** A typed field is written when it is left or Enter is pressed. */
  const commit = () => {
    if (typeof draft !== "string") return;
    if (kind === "secret" ? draft === "" : draft === stored) saves.forget(id);
    else save(draft);
  };
  const typed = {
    id: inputId,
    "aria-describedby": describedBy,
    value: String(shown),
    placeholder: control.placeholder,
    onChange: (e: { target: { value: string } }) => saves.edit(id, e.target.value),
    onBlur: commit,
    onKeyDown: (e: { key: string }) => {
      if (e.key === "Enter" && !control.lines) commit();
    },
  };

  return (
    <>
      {kind === "toggle" ? (
        <label className="field checkbox">
          <input
            type="checkbox"
            aria-describedby={describedBy}
            checked={Boolean(shown)}
            onChange={(e) => save(e.target.checked)}
          />
          <span>{control.label}</span>
        </label>
      ) : (
        <label className="setting-label" htmlFor={inputId}>
          {control.label}
        </label>
      )}
      {kind === "select" ? (
        <select
          id={inputId}
          aria-describedby={describedBy}
          value={String(shown)}
          onChange={(e) => save(e.target.value)}
        >
          {control.options?.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
      ) : kind === "toggle" ? null : control.lines ? (
        <textarea rows={3} {...typed} />
      ) : (
        <div className="setting-row">
          <input
            {...typed}
            type={kind === "secret" ? "password" : kind === "number" ? "number" : "text"}
            min={kind === "number" ? 0 : undefined}
            aria-invalid={control.invalid || undefined}
            autoComplete="off"
            placeholder={control.hasSecret ? t("screen.key_saved") : control.placeholder}
          />
          {control.pick ? (
            <button
              type="button"
              aria-label={`${t("screen.choose")} ${control.label}`}
              onClick={() => void control.pick!().then((path) => path && save(path))}
            >
              {t("screen.choose")}
            </button>
          ) : null}
          {control.hasSecret ? (
            <button type="button" onClick={() => save("")}>
              {t("screen.key_delete")}
            </button>
          ) : null}
        </div>
      )}
      {notes.length > 0 ? (
        <div id={noteId} className="setting-notes">
          {notes.map((note) => (
            <div key={note.text} className="setting-note-row">
              <p className={note.warn ? "setting-note setting-note--warn" : "setting-note"}>
                {note.text}
              </p>
              {note.go ? (
                <button type="button" className="link-button" onClick={note.go}>
                  {tReady("go_to_field")}
                </button>
              ) : null}
            </div>
          ))}
        </div>
      ) : null}
      <SaveState
        name={control.label}
        status={status}
        unsaved={draft !== undefined}
        onRetry={() => draft !== undefined && save(draft)}
      />
      <p className="hint" id={hintId}>
        {control.hint}
      </p>
      {control.more ? (
        <details className="setting-more">
          <summary>{t("screen.more")}</summary>
          <p className="hint">{control.more}</p>
        </details>
      ) : null}
    </>
  );
}
