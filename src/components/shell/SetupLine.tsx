import { useTranslation } from "react-i18next";
import type { FixTarget } from "../../lib/addInput";
import type { Blocker } from "../../lib/addInput";
import type { ComponentsStore } from "../../lib/useComponents";

const COMPONENT_NEEDS = ["ffmpeg", "ytdlp", "whisper"];

/** What the manager does about a missing component, in place of "get it". */
function useDownloadState(what: Blocker | "summary", store?: Pick<ComponentsStore, "running" | "problems">) {
  const { t } = useTranslation("readiness");
  if (!store || !COMPONENT_NEEDS.includes(what)) return null;
  const going = Object.entries(store.running)
    .filter(([, operation]) => operation === "download")
    .map(([key]) => {
      const [kind, id] = key.split(":");
      return kind === "model"
        ? t("component_name.model")
        : t(`component_name.${id as "yt-dlp" | "deno" | "ffmpeg" | "whisper-cli" | "whisper-cli-vulkan"}`);
    });
  if (going.length > 0) return t("simple.downloading", { names: going.join(", ") });
  const failed = Object.values(store.problems);
  if (failed.length === 0) return null;
  return t(failed.every((p) => p.previousWorks) ? "simple.download_failed_old" : "simple.download_failed");
}

/**
 * What the chosen action still lacks, in plain words, with the way to fix it. It stands in the foot
 * of the screen and is fed by `setupNeed` only (card 205).
 */
export function SetupLine({
  what,
  onFix,
  downloads,
}: {
  what: Blocker | "summary";
  onFix?: (target: FixTarget) => void;
  downloads?: Pick<ComponentsStore, "running" | "problems">;
}) {
  const { t } = useTranslation("shell");
  const state = useDownloadState(what, downloads);
  return (
    <div className="not-ready" role="status" data-testid="not-ready">
      <p>{t(`add.not_ready.${what}`)}</p>
      {state ? <p className="not-ready-state">{state}</p> : null}
      {onFix ? (
        // A missing summary service is not what stops the screen.
        <button
          type="button"
          className={what === "summary" ? undefined : "primary"}
          onClick={() => onFix(what)}
        >
          {t(`add.fix.${what}`)}
        </button>
      ) : null}
    </div>
  );
}
