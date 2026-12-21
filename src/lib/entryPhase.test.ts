/** Card 201: one phase of a record, whoever asks. */
import { describe, expect, it } from "vitest";
import { shownStatus } from "../components/shell/processing";
import { entryPhase, summaryStateOf, type EntryPhaseName, type SummaryState } from "./entryPhase";
import type { QueueItem, StageStatus } from "../types/queue";

const item = (
  acquire: StageStatus,
  transcribe: StageStatus,
  extra: Partial<QueueItem> = {},
): QueueItem => ({
  id: "a",
  kind: "file",
  source: "C:/a.mp4",
  displayLabel: "a",
  language: null,
  acquire: { status: acquire, attempts: 1 },
  transcribe: { status: transcribe, attempts: 1 },
  ...extra,
});

const SUMMARIES: SummaryState[] = ["none", "working", "ready", "incomplete", "failed", "consent"];

type Row = [string, QueueItem, EntryPhaseName];
const rows: Row[] = [
  ["prepared", item("pending", "pending"), "prepared"],
  ["queued: waiting to retry", item("waiting", "pending"), "queued"],
  ["queued: downloaded, waits for a slot", item("done", "pending"), "queued"],
  ["working: downloading", item("running", "pending"), "working"],
  ["working: recognising", item("done", "running"), "working"],
  ["done", item("done", "done"), "done"],
  ["attention: download error", item("error", "pending"), "attention"],
  ["attention: recognition error", item("done", "error"), "attention"],
  ["attention: stopped in download", item("cancelled", "pending"), "attention"],
  ["attention: stopped in recognition", item("done", "cancelled"), "attention"],
  ["attention: unsupported", item("unsupported", "pending"), "attention"],
  ["no speech", item("done", "done", { noSpeech: true }), "no_speech"],
];

describe("entryPhase: one phase for every state of a record x state of the summary", () => {
  for (const [name, it_, expected] of rows) {
    for (const summary of SUMMARIES) {
      it(`${name} x summary ${summary}`, () => {
        const result = entryPhase(it_, summary);
        const finished = expected === "done";
        if (finished && summary === "working") {
          // A summary being made is work, not a finished record.
          expect(result.phase).toBe("working");
          expect(result.stage).toBe("summary");
        } else {
          expect(result.phase).toBe(expected);
        }
        // The summary is a flag of a finished record only.
        expect(result.summary).toBe(finished ? summary : "none");
      });
    }
  }

  it("stages of the work", () => {
    expect(entryPhase(item("running", "pending"), "none").stage).toBe("download");
    expect(entryPhase(item("done", "running"), "none").stage).toBe("recognise");
    expect(entryPhase(item("done", "done"), "working").stage).toBe("summary");
    expect(entryPhase(item("done", "done"), "ready").stage).toBeUndefined();
  });

  it("no speech and attention differ, and neither is done", () => {
    const silent = entryPhase(item("done", "done", { noSpeech: true }), "ready");
    const failed = entryPhase(item("done", "error"), "none");
    const stopped = entryPhase(item("done", "cancelled"), "none");
    expect(silent.phase).toBe("no_speech");
    expect(failed.phase).toBe("attention");
    expect(failed.attention).toBe("error");
    expect(stopped.attention).toBe("stopped");
    expect(new Set([silent.phase, failed.phase]).size).toBe(2);
    for (const r of [silent, failed, stopped]) {
      expect(r.phase).not.toBe("done");
      expect(r.shown).not.toBe("done");
    }
    expect(entryPhase(item("unsupported", "pending"), "none").attention).toBe("unsupported");
  });

  it("the shown words of the screens stay as they were", () => {
    const d = item("done", "done", { scenario: "summary" });
    expect(entryPhase(d, "ready").shown).toBe("done");
    expect(entryPhase(d, "incomplete").shown).toBe("incomplete");
    expect(entryPhase(d, "failed").shown).toBe("text_only");
    expect(entryPhase(d, "consent").shown).toBe("waits_consent");
    expect(entryPhase(d, "working").shown).toBe("running");
    expect(entryPhase(item("done", "done"), "none").shown).toBe("done");
    expect(entryPhase(item("pending", "pending"), "none").shown).toBe("pending");
    expect(entryPhase(item("done", "pending"), "none").shown).toBe("waiting");
    expect(entryPhase(item("running", "pending"), "none").shown).toBe("running");
    expect(entryPhase(item("done", "cancelled"), "none").shown).toBe("cancelled");
    expect(entryPhase(item("done", "error"), "none").shown).toBe("error");
  });
});

describe("summaryStateOf", () => {
  const sum = (extra: Partial<QueueItem> = {}) => item("done", "done", { scenario: "summary", ...extra });
  it("text scenario has no summary", () => {
    expect(summaryStateOf(item("done", "done"))).toBe("none");
  });
  it("from the item alone", () => {
    expect(summaryStateOf(sum())).toBe("ready");
    expect(summaryStateOf(sum({ summaryIssue: "summaryNotConfigured" }))).toBe("failed");
    expect(summaryStateOf(sum({ summaryIssue: "summaryFailed", summaryReason: "consent" }))).toBe(
      "consent",
    );
  });
  it("the disk and a running summary win", () => {
    expect(summaryStateOf(sum(), { kept: "incomplete" })).toBe("incomplete");
    expect(summaryStateOf(sum(), { kept: "whole" })).toBe("ready");
    expect(summaryStateOf(sum(), { kept: "none" })).toBe("failed");
    expect(summaryStateOf(sum({ summaryIssue: "summaryFailed", summaryReason: "consent" }), { kept: "none" })).toBe("consent");
    expect(summaryStateOf(sum(), { running: true, kept: "whole" })).toBe("working");
  });
});

describe("card 201 boundary", () => {
  it("a summary record without a transcript path and a failed summary is text only, not done", () => {
    const r = item("done", "done", {
      scenario: "summary",
      summaryIssue: "summaryNotConfigured",
      transcriptPath: null,
    });
    const result = entryPhase(r, summaryStateOf(r));
    expect(result.phase).toBe("done");
    expect(result.summary).toBe("failed");
    expect(result.shown).toBe("text_only");
    expect(result.shown).not.toBe("done");
  });

  it("the feed path and the record path say the same word for the same inputs", () => {
    const items = [
      item("pending", "pending"),
      item("done", "pending"),
      item("running", "pending"),
      item("done", "error"),
      item("done", "cancelled"),
      item("done", "done"),
      item("done", "done", { noSpeech: true }),
      item("done", "done", { scenario: "summary" }),
      item("done", "done", { scenario: "summary", summaryIssue: "summaryNotConfigured" }),
      item("done", "done", {
        scenario: "summary",
        summaryIssue: "summaryFailed",
        summaryReason: "consent",
      }),
    ];
    for (const r of items) {
      expect(shownStatus(r)).toBe(entryPhase(r, summaryStateOf(r)).shown);
    }
    // Different words come only from different inputs (the live state of an open record).
    const s = item("done", "done", { scenario: "summary" });
    expect(shownStatus(s)).toBe("done");
    expect(entryPhase(s, summaryStateOf(s, { kept: "incomplete" })).shown).toBe("incomplete");
  });
});
