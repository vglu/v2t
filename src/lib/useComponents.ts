/**
 * Card 115: statuses of components and models and what runs on them. Held by the app, so leaving
 * the settings does not lose a download or its failure. Nothing is downloaded without a press.
 */
import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import type { ComponentStatus } from "../types/components";
import type { ModelStatus } from "../types/models";
import { failureOf, type Failure, type Needed } from "./componentsView";

export type Operation = "download" | "rollback" | "check";
/** Keys are `component:<name>` and `model:<id>`. */
export const keyOf = (kind: "component" | "model", id: string) => `${kind}:${id}`;

export type Problem = Failure & {
  /** There was a working version before the failed step: it still works. */
  previousWorks: boolean;
  retry: () => void;
};

const POLL_MS = 700;

/** `onChanged` runs after every step: the readiness of the app may have changed. */
export function useComponents(onChanged: () => void) {
  const changed = useRef(onChanged);
  changed.current = onChanged;
  const [components, setComponents] = useState<ComponentStatus[]>([]);
  const [models, setModels] = useState<ModelStatus[]>([]);
  const [running, setRunning] = useState<Record<string, Operation>>({});
  const [problems, setProblems] = useState<Record<string, Problem>>({});
  const [checked, setChecked] = useState<Record<string, boolean>>({});
  const [loadFailed, setLoadFailed] = useState(false);
  const now = useRef(components);
  now.current = components;
  const cancelled = useRef(false);

  const refresh = useCallback(async () => {
    try {
      const [c, m] = await Promise.all([
        invoke<ComponentStatus[] | null>("components_statuses"),
        invoke<ModelStatus[] | null>("models_statuses"),
      ]);
      setComponents(c ?? []);
      setModels(m ?? []);
      setLoadFailed(false);
    } catch {
      setLoadFailed(true);
    }
  }, []);

  /** One step on one thing; resolves to false when it failed or was cancelled. */
  const run = useCallback(
    async (
      key: string,
      operation: Operation,
      step: () => Promise<unknown>,
      previousWorks: boolean,
    ): Promise<boolean> => {
      setRunning((was) => ({ ...was, [key]: operation }));
      setProblems(({ [key]: _, ...rest }) => rest);
      setChecked(({ [key]: _, ...rest }) => rest);
      let ok = true;
      try {
        await step();
        if (operation === "check") setChecked((was) => ({ ...was, [key]: true }));
      } catch (e) {
        ok = false;
        const failure = failureOf(e);
        if (failure.code === "cancelled") cancelled.current = true;
        else {
          setProblems((was) => ({
            ...was,
            [key]: {
              ...failure,
              previousWorks,
              retry: () => void run(key, operation, step, previousWorks),
            },
          }));
        }
      }
      await refresh();
      setRunning(({ [key]: _, ...rest }) => rest);
      if (operation !== "check") changed.current();
      return ok;
    },
    [refresh],
  );

  const worked = (name: string) => Boolean(now.current.find((c) => c.name === name)?.source);

  const update = useCallback(
    (name: string) =>
      run(keyOf("component", name), "download", () => invoke("components_update", { name }), worked(name)),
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
  const install = useCallback(
    (id: string, redownload = false) =>
      run(
        keyOf("model", id),
        "download",
        () => invoke("models_install", redownload ? { id, redownload } : { id }),
        false,
      ),
    [run],
  );
  const cancel = useCallback(async (kind: "component" | "model", id: string) => {
    cancelled.current = true;
    await invoke(
      kind === "component" ? "components_cancel" : "models_cancel",
      kind === "component" ? { name: id } : { id },
    ).catch(() => {});
  }, []);

  /** One after another; a cancel ends the whole batch. True when all of it worked. */
  const downloadAll = useCallback(
    async (list: Needed[]) => {
      cancelled.current = false;
      let ok = true;
      for (const item of list) {
        const done =
          item.kind === "component" ? await update(item.id) : await install(item.id, item.redownload);
        ok = ok && done;
        if (cancelled.current) return false;
      }
      return ok;
    },
    [update, install],
  );

  // The engine sends no progress for these commands: the size on the disk is read again.
  const modelRuns = Object.keys(running).some((key) => key.startsWith("model:"));
  useEffect(() => {
    if (!modelRuns) return;
    const timer = setInterval(() => {
      void invoke<ModelStatus[] | null>("models_statuses").then(
        (m) => m && setModels(m),
        () => {},
      );
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [modelRuns]);

  return {
    components,
    models,
    running,
    problems,
    checked,
    loadFailed,
    refresh,
    update,
    rollback,
    check,
    install,
    cancel,
    downloadAll,
  };
}

export type ComponentsStore = ReturnType<typeof useComponents>;
