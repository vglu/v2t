/** Card 116: the buttons and the words of a failure that a component solves. */
import { type ReactNode, useEffect, useId, useRef } from "react";
import { useTranslation } from "react-i18next";
import { type DownloadLabel, type Fix, PATH_SETTING } from "../../lib/componentFix";
import type { ComponentName } from "../../lib/errorCatalog";
import type { SettingKey } from "../../lib/settingsFocus";
import { type ComponentsStore, keyOf } from "../../lib/useComponents";

type Props = {
  component: ComponentName;
  fix: Fix;
  store: ComponentsStore;
  /** A record is being worked on: nothing in use is replaced meanwhile. */
  blocked: boolean;
  primary: boolean;
  describedBy: string;
  /** "Retry" of the record, shown once there is a reason to press it. */
  retry: (describedBy: string, className?: string) => ReactNode;
  onOpenSetting?: (key: SettingKey | "components") => void;
  /** Goes to the add screen: a file saved by hand is a way around a downloader. */
  onAddFile?: () => void;
};

/** Failures of a download that have words of their own. */
const FAILED_WORDS = [
  "checksum",
  "probe_failed",
  "busy",
  "incompatible",
  "disk",
  "damaged",
] as const;

/**
 * The words of the block: `hint` is under the buttons and is read out when it changes, `title`
 * replaces the title of the error where that is no longer true.
 */
export function useFixWords() {
  const { t, i18n } = useTranslation("shell");
  return (component: ComponentName, fix: Fix): { hint: string; title?: string; done?: boolean } => {
    switch (fix.kind) {
      case "own":
        if (component === "deno") return { hint: t("fix.own_runtime", { path: fix.path }) };
        if (!fix.path) return { hint: t("fix.own_unnamed") };
        return { hint: t(fix.gone ? "fix.own_gone" : "fix.own", { path: fix.path }) };
      case "running": {
        const hint = t("fix.running");
        return { hint: fix.cancelFailed ? `${hint} ${t("fix.cancel_failed")}` : hint };
      }
      case "fixed":
        return { hint: t("fix.fixed"), title: t(`fix.done_title.${component}`), done: true };
      case "present":
        return { hint: t("fix.present"), title: t("fix.present_title"), done: true };
      case "none": {
        const time = fix.checkedAt
          ? new Date(fix.checkedAt).toLocaleTimeString(i18n.language, {
              hour: "2-digit",
              minute: "2-digit",
            })
          : "—";
        const checked = fix.version
          ? t("fix.none", { time, version: fix.version })
          : t("fix.none_no_version", { time });
        return {
          hint: PATH_SETTING[component] === "ytDlpPath" ? `${checked} ${t("fix.none_file")}` : checked,
        };
      }
      case "failed": {
        const { code, neededMb, freeMb } = fix.failure;
        if (code === "network") {
          return { hint: t(fix.label === "update" ? "fix.failed.network_update" : "fix.failed.network") };
        }
        if (code === "no_space") {
          return { hint: t("fix.failed.no_space", { needed: neededMb ?? "?", free: freeMb ?? "?" }) };
        }
        const known = FAILED_WORDS.find((w) => w === code);
        return { hint: t(`fix.failed.${known ?? "other"}`) };
      }
      case "download":
        return {
          hint: t(`fix.hint.${fix.label}`),
          ...(fix.label === "reinstall" && { title: t("fix.broken_runtime_title") }),
        };
      default:
        return { hint: t(`fix.${fix.kind}`) };
    }
  };
}

export function ComponentFix({
  component,
  fix,
  store,
  blocked,
  primary,
  describedBy,
  retry,
  onOpenSetting,
  onAddFile,
}: Props) {
  const { t } = useTranslation("shell");
  const noteId = useId();
  const main = primary ? "primary" : undefined;
  const path = PATH_SETTING[component];
  const operation = store.running[keyOf("component", component)];
  // A check or a rollback of the other screen: a press now would be dropped without a word.
  const elsewhere = operation !== undefined && operation !== "download";
  const note =
    fix.kind === "download" || fix.kind === "failed"
      ? blocked
        ? t("fix.task_running")
        : elsewhere
          ? t("fix.other_runs")
          : null
      : null;
  const held = note
    ? { disabled: true, "aria-describedby": `${describedBy} ${noteId}` }
    : { "aria-describedby": describedBy };

  const anchor = useRef<HTMLSpanElement>(null);
  /** The press the focus follows: to "Cancel" at the start, to the next step at the end. */
  const follow = useRef<"pressed" | "started" | null>(null);
  useEffect(() => {
    const at = anchor.current;
    if (!follow.current || !at) return;
    const running = fix.kind === "running";
    if (running !== (follow.current === "pressed")) return;
    follow.current = running ? "started" : null;
    // Never taken from a place outside the record the person has gone to.
    const free =
      document.activeElement === document.body ||
      at.closest(".record")?.contains(document.activeElement);
    if (free) at.parentElement?.querySelector<HTMLElement>("button:not(:disabled)")?.focus();
  });

  const programName = () => t(`fix.program.${component}`);
  const label = (kind: DownloadLabel) => {
    if (kind === "update") return t(`fix.button.update.${component}`);
    if (kind === "install") return t("fix.button.install", { name: programName() });
    return t("fix.button.redownload");
  };
  const download = (redownload: boolean) => () => {
    follow.current = "pressed";
    void store.update(component, undefined, redownload);
  };

  return (
    <>
      <span ref={anchor} hidden />
      {fix.kind === "download" ? (
        <button type="button" className={main} onClick={download(fix.redownload)} {...held}>
          {label(fix.label)}
        </button>
      ) : null}
      {fix.kind === "failed" ? (
        <button type="button" onClick={download(fix.redownload)} {...held}>
          {t("fix.button.again")}
        </button>
      ) : null}
      {fix.kind === "running" ? (
        <button type="button" onClick={() => void store.cancel("component", component)}>
          {t("fix.button.cancel")}
        </button>
      ) : null}
      {fix.kind === "fixed" || fix.kind === "present" ? retry(describedBy, main) : null}
      {fix.kind === "none" ? (
        <>
          <button
            type="button"
            aria-describedby={describedBy}
            onClick={() => void store.check(component)}
          >
            {t("fix.button.check")}
          </button>
          {onAddFile && path === "ytDlpPath" ? (
            <button type="button" onClick={onAddFile}>
              {t("fix.button.add_file")}
            </button>
          ) : null}
        </>
      ) : null}
      {path && onOpenSetting && ["own", "bundled", "failed", "unavailable"].includes(fix.kind) ? (
        <button type="button" onClick={() => onOpenSetting(path)}>
          {t(fix.kind === "own" ? "fix.button.change_path" : "fix.button.own_path")}
        </button>
      ) : null}
      {onOpenSetting ? (
        <button
          type="button"
          className="record-problem-link"
          onClick={() => onOpenSetting("components")}
        >
          {t("fix.button.open")}
        </button>
      ) : null}
      {note ? (
        <p className="record-problem-hint" id={noteId}>
          {note}
        </p>
      ) : null}
    </>
  );
}

/** Under the words about the press: where the download comes from. */
export function FixSource({ fix }: { fix: Fix }) {
  const { t } = useTranslation("shell");
  return fix.kind === "download" && fix.host ? (
    <p className="record-problem-source">{t("fix.from", { host: fix.host })}</p>
  ) : null;
}
