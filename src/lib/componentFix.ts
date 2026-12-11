/** Card 116: what an error of a record offers about the component it names. */
import type { AppSettings } from "../types/settings";
import { componentState, type Failure } from "./componentsView";
import type { ComponentName, Failure as RecordFailure } from "./errorCatalog";
import { keyOf, type ComponentsStore } from "./useComponents";

export type DownloadLabel = "update" | "install" | "redownload" | "reinstall";

export type Fix =
  /** A program or setting of the person's own: never replaced. */
  | { kind: "own"; path: string; gone: boolean }
  /** The copy beside the app stays in use whatever is downloaded. */
  | { kind: "bundled" }
  | { kind: "running"; cancelFailed: boolean }
  /** Downloaded after the failure. */
  | { kind: "fixed" }
  | { kind: "loading" }
  | { kind: "failed"; failure: Failure; label: DownloadLabel; redownload: boolean }
  | { kind: "download"; label: DownloadLabel; redownload: boolean; host: string }
  /** It is there, so only the record is to be tried again. */
  | { kind: "present" }
  /** The program offers no newer version than the one that failed. */
  | { kind: "none"; version: string | null; checkedAt: number | null }
  | { kind: "busy" }
  | { kind: "needsApp" }
  | { kind: "unavailable" };

const OWN: Record<ComponentName, "ytDlpPath" | "ytDlpJsRuntimes" | "ffmpegPath" | "whisperCliPath"> = {
  "yt-dlp": "ytDlpPath",
  deno: "ytDlpJsRuntimes",
  ffmpeg: "ffmpegPath",
  "whisper-cli": "whisperCliPath",
};

/** The settings field with the path of one's own; Deno has none on the settings screen. */
export const PATH_SETTING: Partial<Record<ComponentName, "ytDlpPath" | "ffmpegPath" | "whisperCliPath">> = {
  "yt-dlp": "ytDlpPath",
  ffmpeg: "ffmpegPath",
  "whisper-cli": "whisperCliPath",
};

export function componentFix(
  component: ComponentName,
  { code, origin }: Pick<RecordFailure, "code" | "origin">,
  failedAt: number | undefined,
  settings: AppSettings,
  store: Pick<
    ComponentsStore,
    "components" | "loaded" | "running" | "problems" | "downloadedAt" | "cancelFailed" | "checked" | "readAt"
  >,
  windows: boolean,
): Fix {
  const status = store.components.find((c) => c.name === component);
  const path = settings[OWN[component]]?.trim() ?? "";
  if (path || origin === "own" || status?.source === "manual") {
    return { kind: "own", path, gone: code === "componentMissing" };
  }
  const key = keyOf("component", component);
  if (store.running[key] === "download") {
    return { kind: "running", cancelFailed: Boolean(store.cancelFailed[key]) };
  }
  if ((store.downloadedAt[key] ?? 0) > (failedAt ?? 0)) return { kind: "fixed" };
  if (!store.loaded) return { kind: "loading" };
  if (origin === "bundled") return { kind: "bundled" };
  if (!status) return { kind: "unavailable" };

  const host = status.sourceHost ?? "";
  const plan = ((): Fix => {
    const download = (label: DownloadLabel, redownload = false): Fix => ({
      kind: "download",
      label,
      redownload,
      host,
    });
    // A download of the same version would leave the bundled copy in use.
    const bundledStays = status.source === "bundled" && !status.updateAvailable;
    const again = (label: "redownload" | "reinstall"): Fix =>
      bundledStays
        ? { kind: "bundled" }
        : windows || status.platformBuild
          ? download(label, true)
          : { kind: "unavailable" };
    const state = componentState(status, windows);
    if (state === "busy") return { kind: "busy" };
    if (state === "unavailable") return { kind: "unavailable" };
    if (state === "incompatible") return { kind: "needsApp" };
    if (state === "damaged") return download("redownload");
    if (state === "missing") return download("install");
    if (code === "componentBroken") return again("redownload");
    if (code === "componentMissing") return { kind: "present" };
    if (state === "update") return download("update");
    // Deno is there and yt-dlp still found none: it does not start.
    if (code === "noJsRuntime") return again("reinstall");
    return {
      kind: "none",
      version: status.activeVersion ?? status.installed,
      checkedAt: store.checked[key]?.at ?? store.readAt,
    };
  })();

  const problem = store.problems[key];
  // A failed check or rollback on the other screen is not a failed download.
  if (problem?.operation !== "download") return plan;
  return plan.kind === "download"
    ? { kind: "failed", failure: problem, label: plan.label, redownload: plan.redownload }
    : { kind: "failed", failure: problem, label: "update", redownload: code === "componentBroken" };
}
