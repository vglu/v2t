/**
 * Card 219: the downloads a press of "Get text" makes before its run. They go through the same
 * store as the screen of components; `T` is what was asked for and is run afterwards.
 */
import { useCallback, useRef, useState } from "react";
import type { Needed } from "./componentsView";
import { type Cancel, type ComponentsStore, keyOf } from "./useComponents";

export function useRunDownloads<T>(
  store: ComponentsStore | undefined,
  /** Reads again what the computer has; resolves when the app knows it. */
  reread: (() => Promise<unknown>) | undefined,
) {
  /** What this press downloads, while it does. */
  const [list, setList] = useState<Needed[] | null>(null);
  /** What was asked for, once the downloads have ended and were not cancelled. */
  const [ready, setReady] = useState<T | null>(null);
  const batch = useRef<Cancel | null>(null);

  const start = useCallback(
    async (needed: Needed[], asked: T) => {
      if (!store || batch.current) return;
      const own: Cancel = { cancelled: false };
      batch.current = own;
      setList(needed);
      await store.downloadAll(needed, own);
      await reread?.();
      batch.current = null;
      setList(null);
      if (!own.cancelled) setReady(() => asked);
    },
    [store, reread],
  );

  const cancel = useCallback(() => {
    if (!batch.current || !store || !list) return;
    batch.current.cancelled = true;
    for (const item of list) {
      if (store.running[keyOf(item.kind, item.id)]) void store.cancel(item.kind, item.id);
    }
  }, [store, list]);

  const taken = useCallback(() => setReady(null), []);

  return { list, ready, taken, start, cancel };
}
