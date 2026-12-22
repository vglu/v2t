/**
 * Screens that are not needed for the first paint load from their own chunks
 * (card 128). Once a chunk is in, the screen renders synchronously; before
 * that, `React.lazy` shows the Suspense fallback. A chunk that did not load is
 * said in place of the screen, with a retry; the rest of the window stays (card 131).
 */
import {
  Component,
  lazy,
  Suspense,
  useState,
  type ComponentType,
  type JSX,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import { lazyNamespacesLoaded, loadLazyNamespaces } from "./i18n";

/** How many times a failed screen was asked again; a lazy that failed before it is replaced. */
let retries = 0;

type Preloadable<P> = ((props: P) => JSX.Element) & { preload: () => Promise<unknown> };

export function preloadable<P extends object>(load: () => Promise<ComponentType<P>>): Preloadable<P> {
  let loaded: ComponentType<P> | null = null;
  let pending: Promise<ComponentType<P>> | null = null;
  const preload = () => {
    pending ??= load().then(
      (component) => (loaded = component),
      (error: unknown) => {
        pending = null; // A failed chunk may be fetched again on the next open.
        throw error;
      },
    );
    return pending;
  };
  // React keeps a failed lazy failed, so a retry (and only a retry) needs a new one.
  let failedAt: number | null = null;
  const fresh = () =>
    lazy(() =>
      preload().then(
        (component) => ({ default: component }),
        (error: unknown) => {
          failedAt = retries;
          throw error;
        },
      ),
    );
  let Lazy = fresh();
  function Screen(props: P) {
    // Chosen once per instance: a redraw after the chunk came in keeps the same screen.
    const [Shown] = useState<ComponentType<P>>(() => {
      if (loaded) return loaded;
      if (failedAt !== null && retries > failedAt) {
        failedAt = null;
        Lazy = fresh();
      }
      return Lazy;
    });
    return <Shown {...props} />;
  }
  return Object.assign(Screen, { preload });
}

/** A chunk together with the catalogs of the lazy screens; a catalog left missing is a failure. */
export async function withLazyNamespaces<T>(
  chunk: Promise<T>,
  load: () => Promise<unknown> = loadLazyNamespaces,
  loadedAll: () => boolean = lazyNamespacesLoaded,
): Promise<T> {
  const [value] = await Promise.all([chunk, load()]);
  if (!loadedAll()) throw new Error("The texts of the screen did not load.");
  return value;
}

export const SettingsScreen = preloadable(() =>
  withLazyNamespaces(import("./components/shell/SettingsScreen")).then((m) => m.SettingsScreen),
);

export const ComponentsScreen = preloadable(() =>
  withLazyNamespaces(import("./components/shell/ComponentsScreen")).then((m) => m.ComponentsScreen),
);

// The help catalog comes with the help chunk, so the sheet never shows raw keys.
export const HelpSheet = preloadable(() =>
  withLazyNamespaces(import("./components/HelpSheet")).then((m) => m.HelpSheet),
);

export const JobScreen = preloadable(() =>
  withLazyNamespaces(import("./components/shell/JobScreen")).then((m) => m.JobScreen),
);

export const ServiceSetup = preloadable(() =>
  import("./components/ServiceSetup").then((m) => m.ServiceSetup),
);

export const SummaryView = preloadable(() =>
  import("./components/shell/SummaryView").then((m) => m.SummaryView),
);

export const RecordTranscript = preloadable(() =>
  import("./components/shell/RecordTranscript").then((m) => m.RecordTranscript),
);

/** Load the chunks after the first paint, so opening them does not wait. */
export function preloadScreens() {
  return Promise.all([
    SettingsScreen.preload(),
    ComponentsScreen.preload(),
    HelpSheet.preload(),
    JobScreen.preload(),
    ServiceSetup.preload(),
    SummaryView.preload(),
    RecordTranscript.preload(),
  ]);
}

/** What a screen shows while its chunk loads: announced, not focusable. */
export function ScreenLoading() {
  const { t } = useTranslation("common");
  return (
    <div className="screen-loading" role="status" aria-live="polite" data-testid="screen-loading">
      {t("screen_loading")}
    </div>
  );
}

/** A chunk that did not load: said, not focused, with a retry. */
function ScreenFailed({ onRetry }: { onRetry: () => void }) {
  const { t } = useTranslation("common");
  return (
    <div className="screen-loading" data-testid="screen-failed">
      <p role="alert">{t("screen_load_failed")}</p>
      <button type="button" onClick={onRetry}>
        {t("screen_retry")}
      </button>
    </div>
  );
}

class LoadErrorBoundary extends Component<{ children: ReactNode }, { failed: boolean; turn: number }> {
  state = { failed: false, turn: 0 };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  retry = () => {
    retries += 1;
    this.setState((s) => ({ failed: false, turn: s.turn + 1 }));
  };
  render() {
    if (this.state.failed) return <ScreenFailed onRetry={this.retry} />;
    // A new key remounts the screen, which then takes a new lazy.
    return <Suspense key={this.state.turn} fallback={<ScreenLoading />}>{this.props.children}</Suspense>;
  }
}

export function LazyBoundary({ children }: { children: ReactNode }) {
  return <LoadErrorBoundary>{children}</LoadErrorBoundary>;
}
