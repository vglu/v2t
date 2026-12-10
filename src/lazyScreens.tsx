/**
 * Screens that are not needed for the first paint load from their own chunks
 * (card 128). Once a chunk is in, the screen renders synchronously; before
 * that, `React.lazy` shows the Suspense fallback.
 */
import { lazy, Suspense, type ComponentType, type JSX, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { loadLazyNamespaces } from "./i18n";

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
  const Lazy = lazy(() => preload().then((component) => ({ default: component })));
  function Screen(props: P) {
    const Loaded = loaded;
    return Loaded ? <Loaded {...props} /> : <Lazy {...props} />;
  }
  return Object.assign(Screen, { preload });
}

export const SettingsScreen = preloadable(() =>
  import("./components/shell/SettingsScreen").then((m) => m.SettingsScreen),
);

// The help catalog comes with the help chunk, so the sheet never shows raw keys.
export const HelpSheet = preloadable(() =>
  Promise.all([import("./components/HelpSheet"), loadLazyNamespaces()]).then(([m]) => m.HelpSheet),
);

/** Load both chunks after the first paint, so opening them does not wait. */
export function preloadScreens() {
  return Promise.all([SettingsScreen.preload(), HelpSheet.preload()]);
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

export function LazyBoundary({ children }: { children: ReactNode }) {
  return <Suspense fallback={<ScreenLoading />}>{children}</Suspense>;
}
