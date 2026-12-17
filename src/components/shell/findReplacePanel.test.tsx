/** Card 155: the panel "Find and replace" shows what would change before it does. */
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "../../i18n";
import { createEditor, type DocOp, type EditPorts } from "../../lib/record/edits";
import type { RecordDoc } from "../../lib/record/record";
import { FindReplacePanel } from "./FindReplacePanel";

const texts = [
  "Олег пришёл, Олег ушёл.",
  "Никого не было.",
  "Котлета и кот-баюн, а потом кот.",
  "олег!",
];

function doc(): RecordDoc {
  return {
    id: "r1",
    title: "T",
    madeBy: "local",
    hasTimes: true,
    durationMs: 100_000,
    revision: 0,
    speakers: [],
    phrases: texts.map((text, i) => ({
      id: i + 1,
      kind: "speech",
      startMs: i * 65_000,
      endMs: i * 65_000 + 1_000,
      text,
      speakerId: null,
    })),
    paragraphs: texts.map((_, i) => ({ phraseIds: [i + 1], speakerId: null, startMs: i * 65_000, endMs: i * 65_000 + 1_000 })),
  };
}

function setup() {
  const calls: Array<{ kind: string; payload: unknown }> = [];
  const first = doc();
  const ports: EditPorts = {
    apply: vi.fn(async (_id, _rev, t) => {
      calls.push({ kind: "setTexts", payload: t });
      return 1;
    }),
    applySeparation: vi.fn(async () => 1),
    op: vi.fn(async (_id: string, _rev: number, op: DocOp) => {
      calls.push({ kind: op.kind, payload: op });
      return 1;
    }),
    undo: vi.fn(async () => 2),
    redo: vi.fn(async () => 3),
    read: vi.fn(async () => first),
    pending: vi.fn(),
  };
  const editor = createEditor(first, ports);
  const onShow = vi.fn();
  render(<FindReplacePanel doc={first} editor={editor} onShow={onShow} onClose={() => {}} />);
  const field = (name: RegExp) => screen.getByRole("textbox", { name });
  return { calls, onShow, field };
}

afterEach(cleanup);

describe("find and replace panel", () => {
  it("shows the number of matches and their times before anything is replaced", () => {
    const { field, calls } = setup();
    fireEvent.change(field(/^(Find|Найти)$/), { target: { value: "олег" } });
    expect(screen.getByTestId("replace-count").textContent).toMatch(/3/);
    const list = screen.getByRole("list");
    const rows = within(list).getAllByRole("button");
    expect(rows).toHaveLength(3);
    expect(rows[0].textContent).toContain("00:00:00");
    expect(rows[2].textContent).toContain("00:03:15");
    expect(screen.getByRole("button", { name: /\(3\)/ })).toBeTruthy();
    expect(calls).toEqual([]);
  });

  it("takes a part of a word out of the count when whole word is on, and keeps the hyphenated word", () => {
    const { field } = setup();
    fireEvent.change(field(/^(Find|Найти)$/), { target: { value: "кот" } });
    // Котлета, кот-баюн, кот: without whole word all three.
    expect(screen.getByRole("button", { name: /\(3\)/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("checkbox", { name: /whole word|Целое слово/i }));
    expect(screen.getByRole("button", { name: /\(1\)/ })).toBeTruthy();
    expect(within(screen.getByRole("list")).getAllByRole("button")).toHaveLength(1);
  });

  it("respects the case when asked to", () => {
    const { field } = setup();
    fireEvent.change(field(/^(Find|Найти)$/), { target: { value: "Олег" } });
    expect(screen.getByRole("button", { name: /\(3\)/ })).toBeTruthy();
    fireEvent.click(screen.getByRole("checkbox", { name: /match case|регистр/i }));
    expect(screen.getByRole("button", { name: /\(2\)/ })).toBeTruthy();
  });

  it("replaces all as one operation of the record", async () => {
    const { field, calls } = setup();
    fireEvent.change(field(/^(Find|Найти)$/), { target: { value: "олег" } });
    fireEvent.change(field(/(Replace with|Заменить на)/), { target: { value: "Игорь" } });
    fireEvent.click(screen.getByRole("button", { name: /\(3\)/ }));
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(calls[0]).toEqual({
      kind: "replaceAll",
      payload: { kind: "replaceAll", find: "олег", replace: "Игорь", caseSensitive: false, wholeWord: false },
    });
  });

  it("replaces the chosen match only, in its own phrase", async () => {
    const { field, calls, onShow } = setup();
    fireEvent.change(field(/^(Find|Найти)$/), { target: { value: "олег" } });
    fireEvent.change(field(/(Replace with|Заменить на)/), { target: { value: "Игорь" } });
    const rows = within(screen.getByRole("list")).getAllByRole("button");
    fireEvent.click(rows[1]);
    expect(onShow).toHaveBeenCalledWith(1);
    fireEvent.click(screen.getAllByRole("button").find((b) => /^(Replace|Заменить)$/.test(b.textContent ?? ""))!);
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(calls[0]).toEqual({
      kind: "setTexts",
      payload: [{ phraseId: 1, text: "Олег пришёл, Игорь ушёл." }],
    });
  });

  it("offers nothing to replace when nothing is found", () => {
    const { field } = setup();
    fireEvent.change(field(/^(Find|Найти)$/), { target: { value: "зебра" } });
    expect(screen.queryByRole("list")).toBeNull();
    const all = screen.getByRole("button", { name: /\(0\)/ }) as HTMLButtonElement;
    expect(all.disabled).toBe(true);
  });
});
