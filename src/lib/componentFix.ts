/** Card 116: what an error of a record offers about the component it names. */
import type { AppSettings } from "../types/settings";
import { componentState, type Failure } from "./componentsView";
import type { ComponentName } from "./errorCatalog";
import { keyOf, type ComponentsStore } from "./useComponents";

export type Fix =
  /** A program or setting of the person's own: never replaced. */
  | { kind: "own"; path: string; gone: boolean }
  | { kind: "running" }
  /** Downloaded after the failure. */
  | { kind: "fixed" }
  | { kind: "loading" }
  | { kind: "failed"; failure: Failure; redownload: boolean }
  | { kind: "download"; label: "update" | "install" | "redownload"; redownload: boolean }
  /** It is there, so only the record is to be tried again. */
  | { kind: "present" }
  /** The program offers no newer version than the one that failed. */
  | { kind: "none" }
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
  code: string,
  failedAt: number | undefined,
  settings: AppSettings,
  store: Pick<ComponentsStore, "components" | "loaded" | "running" | "problems" | "downloadedAt">,
  windows: boolean,
): Fix {
  const status = store.components.find((c) => c.name === component);
  const path = settings[OWN[component]]?.trim() ?? "";
  if (path || status?.source === "manual") {
    return { kind: "own", path, gone: code === "componentMissing" };
  }
  const key = keyOf("component", component);
  const broken = code === "componentBroken";
  if (store.running[key] === "download") return { kind: "running" };
  if ((store.downloadedAt[key] ?? 0) > (failedAt ?? 0)) return { kind: "fixed" };
  if (!store.loaded) return { kind: "loading" };
  const problem = store.problems[key];
  if (problem) return { kind: "failed", failure: problem, redownload: broken };
  if (!status) return { kind: "unavailable" };

  const download = (label: "update" | "install" | "redownload", redownload = false): Fix => ({
    kind: "download",
    label,
    redownload,
  });
  const state = componentState(status, windows);
  if (state === "busy") return { kind: "busy" };
  if (state === "unavailable") return { kind: "unavailable" };
  if (state === "incompatible") return { kind: "needsApp" };
  if (state === "damaged") return download("redownload");
  if (state === "missing") return download("install");
  // Only a download made by this program can be made again (Windows).
  if (broken) return windows ? download("redownload", true) : { kind: "unavailable" };
  if (code === "componentMissing") return { kind: "present" };
  return state === "update" ? download("update") : { kind: "none" };
}
