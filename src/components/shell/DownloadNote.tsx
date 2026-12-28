/** Card 219: what "Get text" downloads first, how much, and the way to stop it. */
import { useTranslation } from "react-i18next";
import { toMb, VAD_ID, type Needed } from "../../lib/componentsView";
import { keyOf, type ComponentsStore, type Problem } from "../../lib/useComponents";

type Name =
  | "yt-dlp"
  | "deno"
  | "ffmpeg"
  | "whisper-cli"
  | "whisper-cli-vulkan"
  | "silero-vad"
  | "model";

const failedKey = (code: string) =>
  code === "network" ? "failed_network" : code === "no_space" ? "failed_space" : "failed";

/** Bytes of one item that are here. A component says nothing until it is whole. */
function arrived(item: Needed, store: ComponentsStore): number {
  const key = keyOf(item.kind, item.id);
  if (item.kind === "component") {
    const whole = !store.running[key] && store.components.find((c) => c.name === item.id)?.source;
    return whole ? item.bytes : 0;
  }
  const model = store.models.find((m) => m.id === item.id);
  if (model?.state === "ready") return item.bytes;
  if (model?.state !== "partial") return 0;
  // What was on the disk before this download is not part of the sum.
  return Math.max(0, model.bytesOnDisk - (model.sizeBytes - item.bytes));
}

export function DownloadNote({
  list,
  running,
  store,
  button,
  problem,
  onCancel,
  onOpenComponents,
}: {
  list: Needed[];
  running: boolean;
  /** Says how much of the list has arrived. */
  store: ComponentsStore;
  /** The name of the button that starts it: the words of a failure send the person to it. */
  button: string;
  /** The last failed download among them. */
  problem?: Problem;
  onCancel: () => void;
  onOpenComponents?: () => void;
}) {
  const { t } = useTranslation("shell");
  const { t: tReady } = useTranslation("readiness");
  const names = [
    ...new Set(
      list.map((n) => {
        const id = n.kind === "model" && n.id !== VAD_ID ? "model" : n.id;
        return tReady(`component_name.${id as Name}`);
      }),
    ),
  ].join(", ");
  const total = list.reduce((sum, n) => sum + n.bytes, 0);
  const size = toMb(total);
  const done = running ? Math.min(total, list.reduce((sum, n) => sum + arrived(n, store), 0)) : 0;
  return (
    <div className="fetch-note" role="status" data-testid="fetch-note">
      <p>{t(running ? "add.fetch.running" : "add.fetch.before", { size, names })}</p>
      {running ? (
        <>
          <progress aria-label={t("add.fetch.progress")} max={total} value={done} />
          <span aria-hidden="true">
            {t("add.fetch.done_of", { done: Math.floor(done / (1024 * 1024)), size })}
          </span>
        </>
      ) : null}
      {running ? (
        <button type="button" onClick={onCancel}>
          {t("add.fetch.cancel")}
        </button>
      ) : null}
      {!running && problem ? (
        <div data-testid="fetch-failed">
          <p>
            {t(`add.fetch.${failedKey(problem.code)}`, {
              button,
              needed: problem.neededMb ?? "?",
              free: problem.freeMb ?? "?",
              place: problem.place ?? "",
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
