/**
 * Card 115: statuses of components and models and what runs on them. Held by the app, so leaving
 * the settings does not lose a download or its failure. Nothing is downloaded without a press.
 */
import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import type { ComponentStatus } from "../types/components";
import type { ModelStatus } from "../types/models";
import { failureOf, type Failure, type Needed } from "./componentsView";

export type Operation = "download" | "rollback" | "check" | "remove";
/** Keys are `component:<name>` and `model:<id>`. */
export const keyOf = (kind: "component" | "model", id: string) => `${kind}:${id}`;

export type Problem = Failure & {
  /** What was being done when it failed (card 116). */
  operation: Operation;
  /** There was a working version before the failed step: it still works. */
  previousWorks: boolean;
  retry: () => void;
};

/** The answer of the last check; `absent` when there was nothing to check. */
export type Checked = { at: number; absent: boolean };

/** One press: its own cancel, shared by the steps of a batch. */
type Cancel = { cancelled: boolean };

const POLL_MS = 700;

const without = <T,>(map: Record<string, T>, key: string): Record<string, T> => {
  const { [key]: _, ...rest } = map;
  return rest;
};

/** `onChanged` runs after every step: the readiness of the app may have changed. */
export function useComponents(onChanged: () => void) {
  const changed = useRef(onChanged);
  changed.current = onChanged;
  const [components, setComponents] = useState<ComponentStatus[]>([]);
  const [models, setModels] = useState<ModelStatus[]>([]);
  const [running, setRunning] = useState<Record<string, Operation>>({});
  const [problems, setProblems] = useState<Record<string, Problem>>({});
  const [checked, setChecked] = useState<Record<string, Checked>>({});
  const [cancelFailed, setCancelFailed] = useState<Record<string, boolean>>({});
  /** The last download that ended well, to be announced. */
  const [done, setDone] = useState<string | null>(null);
  /** When each key was last downloaded in this session, epoch ms (card 116). */
  const [downloadedAt, setDownloadedAt] = useState<Record<string, number>>({});
  const [loaded, setLoaded] = useState(false);
  /** When the lists were last read, epoch ms. */
  const [readAt, setReadAt] = useState<number | null>(null);
  /** The code of the failed read of the lists. */
  const [loadFailed, setLoadFailed] = useState<string | null>(null);
  const now = useRef(components);
  now.current = components;
  /** What runs, known before the state is drawn: a second press finds it here. */
  const active = useRef(new Map<string, Cancel>());
  /** The number of the newest full read: an older answer is dropped. */
  const reading = useRef(0);

  const refresh = useCallback(async () => {
    const turn = ++reading.current;
    try {
      const [c, m] = await Promise.all([
        invoke<ComponentStatus[] | null>("components_statuses"),
        invoke<ModelStatus[] | null>("models_statuses"),
      ]);
      if (turn !== reading.current) return;
      setComponents(c ?? []);
      setModels(m ?? []);
      setLoadFailed(null);
      setReadAt(Date.now());
    } catch (e) {
      if (turn !== reading.current) return;
      setLoadFailed(failureOf(e).code);
    }
    setLoaded(true);
  }, []);

  /** One step on one thing; resolves to false when it failed, was cancelled or already runs. */
  const run = useCallback(
    async (
      key: string,
      operation: Operation,
      step: () => Promise<unknown>,
      previousWorks: boolean,
      cancel: Cancel = { cancelled: false },
    ): Promise<boolean> => {
      if (active.current.has(key)) return false;
      active.current.set(key, cancel);
      setRunning((was) => ({ ...was, [key]: operation }));
      setProblems((was) => without(was, key));
      setDone(null);
      let ok = true;
      try {
        const answer = await step();
        if (operation === "check") {
          const absent = !(answer as ComponentStatus | null)?.source;
          setChecked((was) => ({ ...was, [key]: { at: Date.now(), absent } }));
        }
      } catch (e) {
        ok = false;
        const failure = failureOf(e);
        if (failure.code === "cancelled") cancel.cancelled = true;
        else {
          setProblems((was) => ({
            ...was,
            [key]: {
              ...failure,
              operation,
              previousWorks,
              retry: () => void run(key, operation, step, previousWorks),
            },
          }));
        }
      }
      await refresh();
      active.current.delete(key);
      setRunning((was) => without(was, key));
      setCancelFailed((was) => without(was, key));
      if (ok && operation === "download") {
        setDone(key);
        setDownloadedAt((was) => ({ ...was, [key]: Date.now() }));
      }
      if (operation !== "check") changed.current();
      return ok;
    },
    [refresh],
  );

  const worked = (name: string) => Boolean(now.current.find((c) => c.name === name)?.source);

  const update = useCallback(
    (name: string, cancel?: Cancel, redownload = false) =>
      run(
        keyOf("component", name),
        "download",
        () => invoke("components_update", redownload ? { name, redownload } : { name }),
        worked(name),
        cancel,
      ),
    [run],
  );
  const rollback = useCallback(
    (name: string) =>
      run(keyOf("component", name), "rollback", () => invoke("components_rollback", { name }), true),
    [run],
  );
  const check = useCallback(
    (name: string) =>
      run(keyOf("component", name), "check", () => invoke("components_check", { name }), worked(name)),
    [run],
  );
  /** Deletes an optional component (card 156). */
  const removeComponent = useCallback(
    (name: string) =>
      run(keyOf("component", name), "remove", () => invoke("components_remove", { name }), false),
    [run],
  );
  const install = useCallback(
    (id: string, redownload = false, cancel?: Cancel) =>
      run(
        keyOf("model", id),
        "download",
        () => invoke("models_install", redownload ? { id, redownload } : { id }),
        false,
        cancel,
      ),
    [run],
  );
  const remove = useCallback(
    (id: string) =>
      run(keyOf("model", id), "remove", () => invoke("models_remove", { id }), false),
    [run],
  );

  const cancel = useCallback(async (kind: "component" | "model", id: string) => {
    const key = keyOf(kind, id);
    const own = active.current.get(key);
    let answer: unknown;
    try {
      answer = await invoke(
        kind === "component" ? "components_cancel" : "models_cancel",
        kind === "component" ? { name: id } : { id },
      );
    } catch {
      answer = false;
    }
    if (answer === false) setCancelFailed((was) => ({ ...was, [key]: true }));
    else if (own) own.cancelled = true;
  }, []);

  const dismiss = useCallback((key: string) => setProblems((was) => without(was, key)), []);

  /** One after another; a cancel ends this batch only. True when all of it worked. */
  const downloadAll = useCallback(
    async (list: Needed[]) => {
      const batch: Cancel = { cancelled: false };
      let ok = true;
      for (const item of list) {
        const done =
          item.kind === "component"
            ? await update(item.id, batch)
            : await install(item.id, item.redownload, batch);
        ok = ok && done;
        if (batch.cancelled) return false;
      }
      return ok;
    },
    [update, install],
  );

  // The engine sends no progress for these commands: the size on the disk is read again. The next
  // look is asked for only after the answer to this one.
  const modelRuns = Object.entries(running).some(
    ([key, operation]) => key.startsWith("model:") && operation === "download",
  );
  useEffect(() => {
    if (!modelRuns) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    const look = () => {
      const turn = reading.current;
      const next = () => {
        if (live) timer = setTimeout(look, POLL_MS);
      };
      void invoke<ModelStatus[] | null>("models_statuses").then((m) => {
        // A full read made meanwhile is newer than this answer.
        if (live && m && turn === reading.current) setModels(m);
        next();
      }, next);
    };
    timer = setTimeout(look, POLL_MS);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [modelRuns]);

  return {
    components,
    models,
    running,
    problems,
    checked,
    cancelFailed,
    done,
    downloadedAt,
    loaded,
    readAt,
    loadFailed,
    refresh,
    update,
    rollback,
    check,
    removeComponent,
    install,
    remove,
    cancel,
    dismiss,
    downloadAll,
  };
}

export type ComponentsStore = ReturnType<typeof useComponents>;
