/** A failure as the dictionary tells it (card 101). */
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import {
  errorEntry,
  type ErrorCode,
  errorTextKeys,
  type KeptFact,
  redactSecrets,
} from "../../lib/errorCatalog";
import { plainPath } from "../../lib/plainPath";

/** The words of a code. The keys are built at run time. */
export function useErrorWords() {
  const { t } = useTranslation(["shell", "common", "queue"]);
  return (code: ErrorCode, kept: KeptFact = "link", values: Record<string, string> = {}) => {
    const keys = errorTextKeys(code, kept);
    const say = (key: string) => String(t(key as "shell:record.details", values as never));
    return {
      what: say(keys.what),
      kept: say(keys.kept),
      button: say(keys.button),
      hint: say(keys.hint),
    };
  };
}

/** What happened, what is kept, one button with its words under it. */
export function ErrorBlock({
  code,
  kept,
  button,
  details,
  more,
  testId,
  values,
  hint,
  title,
  done,
  state,
}: {
  code: ErrorCode;
  kept: KeptFact;
  /** The one button; the id of its words is to be given to it. */
  button: (label: string, describedBy: string) => ReactNode;
  /** The words of the program; keys are taken out of them here. */
  details?: string;
  /** Other buttons that must not compete with the one. */
  more?: ReactNode;
  testId: string;
  /** What the words of the code name: the service, the disk. */
  values?: Record<string, string>;
  /** Words under the button that change as the way out goes on: they are read out. */
  hint?: string;
  /** Said instead of the title of the code, where that is no longer true. */
  title?: string;
  /** What failed is put right: the block is calm. */
  done?: boolean;
  /** Where the way out stands, for the pictures of the screens to wait for. */
  state?: string;
}) {
  const { t } = useTranslation("shell");
  const words = useErrorWords()(code, kept, values);
  const tone = errorEntry(code).tone;
  const hintId = `error-hint-${testId}`;
  const look = done ? "done" : tone ? "warn" : null;
  return (
    <div
      className={look ? `record-problem record-problem--${look}` : "record-problem"}
      data-testid={testId}
      data-fix={state}
    >
      <strong>{title ?? words.what}</strong>
      {/* A note about work that goes on has nothing to say about what is kept. */}
      {tone === "notice" ? null : <p>{words.kept}</p>}
      <div className="record-problem-action">{button(words.button, hintId)}</div>
      <p
        className="record-problem-hint"
        id={hintId}
        {...(hint === undefined ? {} : { role: "status", "aria-live": "polite" as const })}
      >
        {hint ?? words.hint}
      </p>
      {more}
      {details ? (
        <details>
          <summary>{t("record.details")}</summary>
          <p>{plainPath(redactSecrets(details))}</p>
        </details>
      ) : null}
    </div>
  );
}
