/** Card 159: the panel "Versions" lists what was kept and compares any two of them. */
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "../../i18n";
import { createEditor, type DocOp, type EditPorts } from "../../lib/record/edits";
import type { RecordDoc } from "../../lib/record/record";
import type { DocBody, VersionInfo, VersionRef } from "../../lib/record/versions";
import { VersionsPanel } from "./VersionsPanel";

const now: DocBody = {
  original: false,
  speakers: [
    { id: 1, name: null, ordinal: 1 },
    { id: 2, name: "Олег", ordinal: 2 },
  ],
  phrases: [
    { id: 1, kind: "speech", startMs: 0, endMs: 900, text: "Привет всем.", speakerId: 1, sources: [[1, 0]] },
    { id: 2, kind: "speech", startMs: 5_000, endMs: 5_900, text: "Он ушёл домой.", speakerId: 2, sources: [[1, 1]] },
  ],
};
const earlier: DocBody = {
  ...now,
  speakers: [
    { id: 1, name: null, ordinal: 1 },
    { id: 2, name: null, ordinal: 2 },
  ],
  phrases: [
    now.phrases[0],
    { ...now.phrases[1], text: "Он пришёл домой." },
  ],
};
const list: VersionInfo[] = [
  { version: { kind: "original" }, reason: null, label: null, revision: null, createdAt: "2026-12-01T10:00:00.000Z" },
  { version: { kind: "saved", id: 4 }, reason: "manual", label: "до правок", revision: 3, createdAt: "2026-12-02T10:00:00.000Z" },
  { version: { kind: "now" }, reason: null, label: null, revision: 5, createdAt: null },
];

function doc(): RecordDoc {
  return {
    id: "r1",
    title: "T",
    madeBy: "local",
    hasTimes: true,
    durationMs: 100_000,
    revision: 5,
    speakers: [],
    phrases: now.phrases.map((p) => ({ id: p.id, kind: "speech", startMs: p.startMs, endMs: p.endMs, text: p.text, speakerId: p.speakerId })),
    paragraphs: [{ phraseIds: [1, 2], speakerId: null, startMs: 0, endMs: 6_000 }],
  };
}

function setup(withPlayer = true) {
  const ops: DocOp[] = [];
  const first = doc();
  const edits: EditPorts = {
    apply: vi.fn(async () => 6),
    applySeparation: vi.fn(async () => 6),
    op: vi.fn(async (_id: string, _rev: number, op: DocOp) => {
      ops.push(op);
      return 6;
    }),
    undo: vi.fn(async () => 7),
    redo: vi.fn(async () => 8),
    read: vi.fn(async () => first),
    pending: vi.fn(),
  };
  const editor = createEditor(first, edits);
  const ports = {
    list: vi.fn(async () => list),
    body: vi.fn(async (_id: string, v: VersionRef) => (v.kind === "now" ? now : earlier)),
    save: vi.fn(async () => 9),
  };
  const onShow = vi.fn();
  const onPlay = vi.fn();
  render(
    <VersionsPanel
      doc={first}
      editor={editor}
      ports={ports}
      onShow={onShow}
      onPlay={withPlayer ? onPlay : undefined}
      onClose={() => {}}
    />,
  );
  return { ops, ports, onShow, onPlay };
}

afterEach(cleanup);

describe("versions panel", () => {
  it("compares the newest snapshot with now at once and shows only what differs, by words", async () => {
    setup();
    await waitFor(() => expect(screen.getByTestId("versions-count")).toBeTruthy());
    expect(screen.getByTestId("versions-count").textContent).toMatch(/1/);
    const changed = screen.getByRole("list", { name: /Changed text|Изменённый текст/ });
    expect(within(changed).getAllByRole("listitem")).toHaveLength(1);
    expect(changed.querySelector("del")?.textContent).toBe("пришёл");
    expect(changed.querySelector("ins")?.textContent).toBe("ушёл");
    // The speaker who got a name is told apart from the text.
    const who = screen.getByRole("list", { name: /^(Speakers|Говорящие)$/ });
    expect(who.textContent).toMatch(/Speaker 2|Говорящий 2/);
    expect(who.textContent).toContain("Олег");
  });

  it("lists the original, the snapshots and now; all but now can be restored", async () => {
    const { ops } = setup();
    const versions = await screen.findByRole("list", { name: /Versions of this text|Версии этого текста/ });
    const items = within(versions).getAllByRole("listitem");
    expect(items).toHaveLength(3);
    expect(items[0].textContent).toMatch(/Original|Исходник/);
    expect(items[1].textContent).toContain("до правок");
    expect(items[2].textContent).toMatch(/Now|Сейчас/);
    const buttons = within(versions).getAllByRole("button");
    expect(buttons).toHaveLength(2);
    fireEvent.click(buttons[1]);
    await waitFor(() =>
      expect(ops).toEqual([{ kind: "restoreVersion", version: { kind: "saved", id: 4 } }]),
    );
    fireEvent.click(buttons[0]);
    await waitFor(() =>
      expect(ops[1]).toEqual({ kind: "restoreVersion", version: { kind: "original" } }),
    );
  });

  it("goes to the place and plays from it", async () => {
    const { onShow, onPlay } = setup();
    const changed = await screen.findByRole("list", { name: /Changed text|Изменённый текст/ });
    fireEvent.click(within(changed).getByRole("button", { name: /^(Go to|Перейти к) 00:00:05/ }));
    expect(onShow).toHaveBeenCalledWith(2);
    expect(onPlay).not.toHaveBeenCalled();
    fireEvent.click(within(changed).getByRole("button", { name: /Play|Играть/ }));
    expect(onPlay).toHaveBeenCalledWith(2, 5_000);
  });

  it("offers no playing where there is nothing to play", async () => {
    setup(false);
    const changed = await screen.findByRole("list", { name: /Changed text|Изменённый текст/ });
    expect(within(changed).queryByRole("button", { name: /Play|Играть/ })).toBeNull();
  });

  it("saves a version by hand with its name", async () => {
    const { ports } = setup();
    await screen.findByTestId("versions-count");
    fireEvent.change(screen.getByRole("textbox"), { target: { value: " перед сдачей " } });
    fireEvent.click(screen.getByRole("button", { name: /Save version|Сохранить версию/ }));
    await waitFor(() => expect(ports.save).toHaveBeenCalledWith("r1", "manual", "перед сдачей"));
  });

  it("compares the original with now when asked", async () => {
    const { ports } = setup();
    await screen.findByTestId("versions-count");
    fireEvent.change(screen.getByLabelText(/^(Was|Было)$/), { target: { value: "original" } });
    await waitFor(() =>
      expect(ports.body).toHaveBeenCalledWith("r1", { kind: "original" }),
    );
  });
});
