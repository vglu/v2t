/**
 * "A field is saved at once" (card 102, ADR 0002). What was typed and is not in
 * the file yet is held here, outside the screen, so that neither leaving the
 * screen nor a failed write loses it.
 */
import { useCallback, useRef, useState } from "react";
import type { AppSettings } from "../types/settings";
import { redactSecrets } from "./errorCatalog";

/** The fields to change, said on top of what the file holds at the moment. */
export type SettingsChange = (fresh: AppSettings) => Partial<AppSettings>;
export type SaveChange = (change: SettingsChange) => Promise<void>;

export type FieldStatus =
  | { state: "saving" }
  | { state: "saved" }
  | { state: "failed"; reason: string };

/** `id` names a control: a field of the settings, or a part of one. */
export type FieldSaves = {
  drafts: Record<string, unknown>;
  status: Record<string, FieldStatus>;
  /** Typed, not to be written yet. */
  edit: (id: string, value: unknown) => void;
  /** Drop what was typed without writing it. */
  forget: (id: string) => void;
  save: (id: string, value: unknown, change: SettingsChange) => Promise<void>;
  /** How many writes have succeeded; the head of the screen watches it. */
  written: number;
};

const without = <T,>(map: Record<string, T>, id: string): Record<string, T> => {
  if (!(id in map)) return map;
  const rest = { ...map };
  delete rest[id];
  return rest;
};

export function useFieldSaves(saveChange: SaveChange): FieldSaves {
  const [drafts, setDrafts] = useState<Record<string, unknown>>({});
  const [status, setStatus] = useState<Record<string, FieldStatus>>({});
  const [written, setWritten] = useState(0);
  /** The latest write of each control: only its answer counts. */
  const turns = useRef<Record<string, number>>({});

  const edit = useCallback((id: string, value: unknown) => {
    setDrafts((all) => ({ ...all, [id]: value }));
    setStatus((all) => without(all, id));
  }, []);

  const forget = useCallback((id: string) => {
    setDrafts((all) => without(all, id));
    setStatus((all) => without(all, id));
  }, []);

  const save = useCallback(
    async (id: string, value: unknown, change: SettingsChange) => {
      const turn = (turns.current[id] ?? 0) + 1;
      turns.current[id] = turn;
      setDrafts((all) => ({ ...all, [id]: value }));
      setStatus((all) => ({ ...all, [id]: { state: "saving" } }));
      let failed: string | null = null;
      try {
        await saveChange(change);
        setWritten((n) => n + 1);
      } catch (e) {
        failed = redactSecrets(e instanceof Error ? e.message : String(e));
      }
      if (turns.current[id] !== turn) return;
      if (failed === null) setDrafts((all) => without(all, id));
      setStatus((all) => ({
        ...all,
        [id]: failed === null ? { state: "saved" } : { state: "failed", reason: failed },
      }));
    },
    [saveChange],
  );

  return { drafts, status, edit, forget, save, written };
}
