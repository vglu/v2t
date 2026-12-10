import "@testing-library/jest-dom/vitest";
// Initialize i18next with the en catalogs before any component renders.
// Without this `useTranslation()` returns the raw keys ("panel_aria") and
// text-content matchers break.
import i18n from "i18next";
import { i18nReady, loadLazyNamespaces, SUPPORTED_LANGUAGES } from "../i18n";

// Card 128: in the app, other languages and the help catalog load from their
// own chunks. Tests switch languages synchronously, as they did when every
// catalog was bundled, so all of them are loaded here once.
await i18nReady;
await loadLazyNamespaces();
await i18n.loadLanguages([...SUPPORTED_LANGUAGES]);
