/**
 * Card 128, tests only (alias in vite.config.ts): the screens imported statically,
 * as before they loaded lazily, so `vi.mock` of a test file applies to them and
 * a click renders them at once. The lazy path is tested in `src/lazyScreens.test.tsx`
 * (which imports `./lazyScreens.tsx` with the extension, past this alias) and in e2e.
 */
export { HelpSheet } from "../components/HelpSheet";
export { JobScreen } from "../components/shell/JobScreen";
export { ServiceSetup } from "../components/ServiceSetup";
export { SummaryView } from "../components/shell/SummaryView";
export { RecordTranscript } from "../components/shell/RecordTranscript";
export { ComponentsScreen } from "../components/shell/ComponentsScreen";
export { SettingsScreen } from "../components/shell/SettingsScreen";
export { LazyBoundary, ScreenLoading, preloadable } from "../lazyScreens.tsx";

export function preloadScreens() {
  return Promise.resolve();
}
