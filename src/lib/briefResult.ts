/** The summary of a finished record (card 99); Rust's `brief_result.rs`. */
import type { SummaryReason } from "../types/queue";
import { paragraphs } from "./transcriptText";

export type BriefResult = {
  title?: string;
  summary: string;
  purpose: string;
  decisions: Array<{ text: string; time: string | null }>;
  tasks: Array<{
    description: string;
    assignee: string | null;
    deadline: string | null;
    time: string | null;
  }>;
  openQuestions: Array<{ text: string; time: string | null }>;
  madeBy: { provider: string; model: string; host: string };
  incomplete: {
    withoutFrames: boolean;
    transcriptGaps: boolean;
    missingParts: string[];
  };
};

export type BriefFiles = {
  data: string;
  pdf: string | null;
  markdown: string | null;
  /** The VTT pair of the transcript. */
  timed: string | null;
};

export type SavedSummary = {
  files: BriefFiles;
  result: BriefResult;
  clipboard: string;
  /** The tasks alone, one on a line. */
  tasks: string;
};

/** Null: the record has no summary that can be shown. */
export async function loadSummary(transcriptPath: string): Promise<SavedSummary | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const files = await invoke<BriefFiles | null>("find_brief_result", { transcriptPath });
    if (!files?.data) return null;
    const path = files.data;
    // Read ahead: the clipboard is only open while the click is being handled.
    const [result, clipboard, tasks] = await Promise.all([
      invoke<BriefResult | null>("read_brief_result", { path }),
      invoke<string>("brief_result_clipboard", { path }),
      invoke<string>("brief_result_clipboard", { path, tasks: true }),
    ]);
    return result ? { files, result, clipboard, tasks } : null;
  } catch {
    return null;
  }
}

/** The words of the section names and the task line, in the language of the screen. */
export type MarkdownWords = {
  short: string;
  tasks: string;
  decisions: string;
  questions: string;
  none: string;
  who: (who: string | null) => string;
  due: (due: string | null) => string;
};

/** The summary as Markdown text, for the clipboard (card 213). */
export function summaryMarkdown(result: BriefResult, w: MarkdownWords): string {
  const timed = (text: string, time: string | null) => (time ? `${text} (${time})` : text);
  const list = (lines: string[]) => (lines.length > 0 ? lines.map((l) => `- ${l}`).join("\n") : w.none);
  const parts = [
    result.title ? `# ${result.title}` : "",
    `## ${w.short}\n\n${result.summary || result.purpose || w.none}`,
    `## ${w.tasks}\n\n${list(
      result.tasks.map((task) =>
        timed(`${task.description} — ${w.who(task.assignee)}; ${w.due(task.deadline)}`, task.time),
      ),
    )}`,
    `## ${w.decisions}\n\n${list(result.decisions.map((d) => timed(d.text, d.time)))}`,
    `## ${w.questions}\n\n${list(result.openQuestions.map((q) => timed(q.text, q.time)))}`,
  ];
  return `${parts.filter(Boolean).join("\n\n")}\n`;
}

const REASONS: Array<[SummaryReason, RegExp]> = [
  ["consent", /consent/i],
  ["transcript", /transcript-(not-utf8|too-large|missing)/i],
  ["key", /\b40[13]\b|api.?key|unauthor|permission.denied|forbidden/i],
  ["limit", /\b429\b|quota|rate.?limit|resource.exhausted|too many requests/i],
  ["network", /timed? ?out|did not answer|error sending request|connect|network|dns/i],
];

/** Why a summary failed, as far as the error says. Only the code is stored. */
export const summaryReasonOf = (error: string): SummaryReason =>
  REASONS.find(([, pattern]) => pattern.test(error))?.[0] ?? "other";

const seconds = (time: string) =>
  time
    .replace(",", ".")
    .split(":")
    .reduce((total, part) => total * 60 + Number(part), 0);

const words = (text: string) =>
  text
    .replace(/<[^>]*>/g, " ")
    .toLowerCase()
    .replace(/\s+/g, " ")
    .trim();

/** The paragraph of the shown text said at `time`; -1 when it cannot be told. */
export function paragraphAt(text: string, timed: string, time: string): number {
  const shown = paragraphs(text).map(words);
  const whole = shown.join(" ");
  const wanted = seconds(time);
  // The cues are walked in order, so a repeated phrase is not taken too early.
  let from = 0;
  let found = -1;
  for (const block of timed.split(/\r?\n\s*\r?\n/)) {
    const lines = block.split(/\r?\n/);
    const head = lines.findIndex((line) => line.includes("-->"));
    if (head < 0) continue;
    const start = seconds(lines[head].split("-->")[0].trim());
    // Marks are whole seconds.
    if (Math.floor(start) > wanted && found >= 0) break;
    const cue = words(lines.slice(head + 1).join(" "));
    const at = cue ? whole.indexOf(cue, from) : -1;
    if (at < 0) continue;
    found = at;
    from = at + cue.length;
    if (Math.floor(start) > wanted) break;
  }
  if (found < 0) return -1;
  let end = 0;
  return shown.findIndex((paragraph) => {
    end += paragraph.length + 1;
    return found < end;
  });
}
