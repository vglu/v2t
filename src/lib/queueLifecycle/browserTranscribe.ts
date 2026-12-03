/**
 * The "inside the app" transcription: begin → WASM → finish, releasing the slot
 * when it does not finish. Goes away together with that mode.
 */
import type { AppSettings } from "../../types/settings";
import type { BrowserPreparedPayload } from "../../types/queue";
import { transcribeBrowserTracks } from "../browserWhisper";
import { beginBrowserQueueJob, browserQueueJobFinish, releaseQueueJobSlot } from "../invokeSafe";
import type { JobRef, TranscribeResult } from "./types";

export async function transcribeInBrowser(
  job: JobRef,
  payload: BrowserPreparedPayload,
  settings: AppSettings,
  stopped: () => boolean,
): Promise<TranscribeResult> {
  let tracks = payload.tracks;
  let browserTracks: BrowserPreparedPayload["tracks"] | undefined;
  try {
    const outputDir = settings.outputDir?.trim();
    if (!outputDir) throw new Error("Output folder is not set");
    const replanned = await beginBrowserQueueJob({
      jobId: job.id,
      jobIndex: job.jobIndex,
      source: job.source,
      displayLabel: job.displayLabel,
      settings: { ...settings, exportWebVtt: payload.exportWebVtt },
      tracks,
    });
    if (stopped()) throw new Error("Job cancelled");
    if (replanned) tracks = browserTracks = replanned;
    const results = await transcribeBrowserTracks({
      whisperModelId: payload.whisperModelId,
      tracks,
      language: settings.language,
      exportWebVtt: payload.exportWebVtt,
      shouldStop: stopped,
      onProgress: () => {},
    });
    if (stopped()) throw new Error("Job cancelled");
    const saved = await browserQueueJobFinish({
      jobId: job.id,
      tracks,
      results,
      workDir: payload.workDir,
      deleteAudioAfter: payload.deleteAudioAfter,
      outputDir,
      exportWebVtt: payload.exportWebVtt,
      shouldStop: stopped,
    });
    return { ...saved, kind: "done" };
  } catch (e) {
    let message = e instanceof Error ? e.message : String(e);
    try {
      await releaseQueueJobSlot(job.id);
    } catch (releaseError) {
      message = releaseError instanceof Error ? releaseError.message : String(releaseError);
    }
    const unfinished = { holding: "kept", ...(browserTracks && { browserTracks }) } as const;
    return message.toLowerCase().includes("cancelled")
      ? { kind: "cancelled", ...unfinished }
      : { kind: "failed", message, ...unfinished };
  }
}
