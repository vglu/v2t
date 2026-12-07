/** Card 116: the buttons and the words of a failure that a component solves. */
import { type ReactNode, useId } from "react";
import { useTranslation } from "react-i18next";
import { type Fix, PATH_SETTING } from "../../lib/componentFix";
import type { ComponentName } from "../../lib/errorCatalog";
import type { SettingKey } from "../../lib/settingsFocus";
import type { ComponentsStore } from "../../lib/useComponents";

type Props = {
  component: ComponentName;
  fix: Fix;
  store: ComponentsStore;
  /** The link of the record is a YouTube one. */
  youtube: boolean;
  /** A record is being worked on: nothing in use is replaced meanwhile. */
  blocked: boolean;
  primary: boolean;
  describedBy: string;
  /** "Retry" of the record, shown once there is a reason to press it. */
  retry: (describedBy: string, className?: string) => ReactNode;
  onOpenSetting?: (key: SettingKey | "components") => void;
};

/** What the paragraph under the buttons says; it is read out when it changes. */
export function useFixWords() {
  const { t } = useTranslation("shell");
  return (component: ComponentName, fix: Fix): string => {
    const path = PATH_SETTING[component];
    const noNewer = path ? t("fix.none") : t("fix.none_no_path");
    switch (fix.kind) {
      case "own":
        if (component === "deno") return t("fix.own_runtime", { path: fix.path });
        return fix.gone ? t("fix.own_gone", { path: fix.path }) : t("fix.own", { path: fix.path });
      case "none":
        return noNewer;
      case "failed": {
        const { code, neededMb, freeMb } = fix.failure;
        if (code === "network") return `${t("fix.failed.network")} ${noNewer}`;
        if (code === "no_space") {
          return t("fix.failed.no_space", { needed: neededMb ?? "?", free: freeMb ?? "?" });
        }
        if (code === "checksum") return t("fix.failed.checksum");
        if (code === "probe_failed") return t("fix.failed.probe_failed");
        return t("fix.failed.other");
      }
      case "download":
        return t(`fix.hint.${fix.label}`);
      default:
        return t(`fix.${fix.kind}`);
    }
  };
}

export function ComponentFix({
  component,
  fix,
  store,
  youtube,
  blocked,
  primary,
  describedBy,
  retry,
  onOpenSetting,
}: Props) {
  const { t } = useTranslation("shell");
  const blockedId = useId();
  const main = primary ? "primary" : undefined;
  const path = PATH_SETTING[component];
  const held = blocked
    ? { disabled: true, "aria-describedby": `${describedBy} ${blockedId}` }
    : { "aria-describedby": describedBy };
  const label = (kind: "update" | "install" | "redownload") => {
    if (kind !== "update") return t(`fix.button.${kind}`);
    if (youtube && (component === "yt-dlp" || component === "deno")) {
      return t("fix.button.update_youtube");
    }
    return component === "yt-dlp" ? t("fix.button.update_links") : t("fix.button.update");
  };
  const download = (redownload: boolean) => () =>
    void store.update(component, undefined, redownload);

  return (
    <>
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
      {path && onOpenSetting && ["own", "none", "failed", "unavailable"].includes(fix.kind) ? (
        <button type="button" onClick={() => onOpenSetting(path)}>
          {t(fix.kind === "own" ? "fix.button.change_path" : "fix.button.own_path")}
        </button>
      ) : null}
      {onOpenSetting ? (
        <button type="button" className="record-problem-link"onClick={() => onOpenSetting("components")}>
          {t("fix.button.open")}
        </button>
      ) : null}
      {blocked && (fix.kind === "download" || fix.kind === "failed") ? (
        <p className="record-problem-hint" id={blockedId}>
          {t("fix.task_running")}
        </p>
      ) : null}
    </>
  );
}
