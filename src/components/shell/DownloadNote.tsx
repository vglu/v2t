/** Card 219: what "Get text" downloads first, how much, and the way to stop it. */
import { useTranslation } from "react-i18next";
import { failureKey, toMb, VAD_ID, type Needed } from "../../lib/componentsView";
import type { Problem } from "../../lib/useComponents";

type Name =
  | "yt-dlp"
  | "deno"
  | "ffmpeg"
  | "whisper-cli"
  | "whisper-cli-vulkan"
  | "silero-vad"
  | "model";

export function DownloadNote({
  list,
  running,
  problem,
  onCancel,
  onOpenComponents,
}: {
  list: Needed[];
  running: boolean;
  /** The last failed download among them. */
  problem?: { kind: "component" | "model"; problem: Problem };
  onCancel: () => void;
  onOpenComponents?: () => void;
}) {
  const { t } = useTranslation("shell");
  const { t: tReady } = useTranslation("readiness");
  const { t: tSettings } = useTranslation("settings");
  const names = [
    ...new Set(
      list.map((n) => {
        const id = n.kind === "model" && n.id !== VAD_ID ? "model" : n.id;
        return tReady(`component_name.${id as Name}`);
      }),
    ),
  ].join(", ");
  const size = toMb(list.reduce((sum, n) => sum + n.bytes, 0));
  return (
    <div className="fetch-note" role="status" data-testid="fetch-note">
      <p>{t(running ? "add.fetch.running" : "add.fetch.before", { size, names })}</p>
      {running ? <progress aria-label={t("add.fetch.progress")} /> : null}
      {running ? (
        <button type="button" onClick={onCancel}>
          {t("add.fetch.cancel")}
        </button>
      ) : null}
      {!running && problem ? (
        <div data-testid="fetch-failed">
          <p>
            {tReady("simple.download_failed")}{" "}
            {tSettings(failureKey(problem.kind, problem.problem.code), {
              needed: problem.problem.neededMb ?? "?",
              free: problem.problem.freeMb ?? "?",
              place: problem.problem.place ?? "",
            })}
          </p>
          {onOpenComponents ? (
            <button type="button" onClick={onOpenComponents}>
              {t("add.fetch.open")}
            </button>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
