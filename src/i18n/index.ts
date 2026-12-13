/**
 * i18n entry point — initialized exactly once during app boot.
 *
 * Imported (for side effects) by `src/main.tsx` *before* `<App/>` so the
 * very first render already has translations. `App.tsx` later writes to
 * `globalThis.__v2tUiLanguage` after `loadSettings()` resolves and calls
 * `i18next.changeLanguage(...)` to apply the persisted choice.
 *
 * Configured invariants:
 * - `fallbackLng = "en"` — missing keys / unsupported locales degrade to EN.
 * - `supportedLngs` lists every locale the bot will eventually fill in.
 *   Catalogs that haven't shipped yet are still safe — i18next falls back
 *   per-key, not per-locale.
 * - `interpolation.escapeValue = false` — React already escapes; double
 *   escape would break `<Trans/>` HTML composition.
 * - `detection.caches = []` — disables i18next's own LocalStorage cache so
 *   we don't end up with two competing sources of truth.
 */
import i18n, { type BackendModule } from "i18next";
import { initReactI18next } from "react-i18next";
import LanguageDetector from "i18next-browser-languagedetector";

import { LAZY_NAMESPACES, loadCatalog, resources } from "./resources";
import { settingsDetector } from "./customDetector";

export const SUPPORTED_LANGUAGES = ["en", "uk", "ru", "de", "es", "fr", "pl", "pt"] as const;
export type SupportedLanguage = (typeof SUPPORTED_LANGUAGES)[number];
export const I18N_NAMESPACES = [
  "common",
  "settings",
  "queue",
  "readiness",
  "jobs",
  "help",
  "shell",
] as const;

const detector = new LanguageDetector();
detector.addDetector(settingsDetector);

/** Non-English catalogs come from their own chunks (card 128); `changeLanguage`
 * resolves only after they are loaded, so the switch has no untranslated frame. */
const lazyCatalogs: BackendModule = {
  type: "backend",
  init() {},
  read(language, namespace, callback) {
    loadCatalog(language, namespace).then(
      (catalog) => callback(null, catalog),
      (error: unknown) => callback(error instanceof Error ? error : new Error(String(error)), false),
    );
  },
};

/** Resolves once the detected language is loaded; `main.tsx` renders after it. */
export const i18nReady = i18n
  .use(detector)
  .use(lazyCatalogs)
  .use(initReactI18next)
  .init({
    resources,
    partialBundledLanguages: true,
    fallbackLng: "en",
    supportedLngs: [...SUPPORTED_LANGUAGES],
    // `help` is loaded with the help screen (`loadLazyNamespaces`), not at start-up.
    ns: I18N_NAMESPACES.filter((ns) => !(LAZY_NAMESPACES as readonly string[]).includes(ns)),
    defaultNS: "common",
    interpolation: { escapeValue: false },
    detection: {
      order: ["customSettings", "navigator"],
      caches: [],
    },
    returnNull: false,
    // Don't crash builds when a key is genuinely missing during M1; the
    // CI script `check:i18n` (added in M3) is the strict enforcer.
    saveMissing: false,
  });

/** `<html lang>` follows the language of the interface, for screen readers and hyphenation. */
function setHtmlLang(language: string | undefined) {
  if (typeof document === "undefined" || !language) return;
  document.documentElement.lang = language.split("-")[0];
}
setHtmlLang(i18n.language);
i18n.on("initialized", () => setHtmlLang(i18n.language));
i18n.on("languageChanged", setHtmlLang);

/** Catalogs of the screens that load lazily, for the current and fallback language. */
export function loadLazyNamespaces() {
  return i18n.loadNamespaces([...LAZY_NAMESPACES]);
}

/** Whether those catalogs are in: a failed load resolves too, without them (card 131). */
export function lazyNamespacesLoaded() {
  return LAZY_NAMESPACES.every((ns) => i18n.hasLoadedNamespace(ns));
}

export default i18n;
