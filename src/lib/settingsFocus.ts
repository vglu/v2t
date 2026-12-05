/** From a problem to the setting that solves it (card 102). */
import type { AppSettings } from "../types/settings";
import type { ErrorCode } from "./errorCatalog";

export type SettingKey = keyof AppSettings;

/** The field an error is solved in; undefined where no single field does it. */
export function fieldForError(
  code: ErrorCode,
  /** The failure is of the summary, not of the text. */
  ofSummary: boolean,
  settings: Pick<AppSettings, "briefProvider">,
  /** The words of the program. */
  detail = "",
): SettingKey | undefined {
  switch (code) {
    case "badKey":
      if (ofSummary) {
        return settings.briefProvider === "openaiCompatible" ? "briefApiKey" : "geminiApiKey";
      }
      return /Gemini error/.test(detail) ? "geminiApiKey" : "apiKey";
    case "serviceNotSetUp":
      return "apiKey";
    case "browserSignIn":
      return "cookiesFromBrowser";
    case "noOutputFolder":
    case "noWriteAccess":
      return "outputDir";
    default:
      return undefined;
  }
}
