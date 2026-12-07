/** Card 113: speech models and Silero VAD. Mirrors `model_store.rs` / `models_commands.rs`. */

export type ModelState = "missing" | "partial" | "ready" | "damaged";

export interface ModelStatus {
  id: string;
  fileName: string;
  state: ModelState;
  /** Bytes in the file (ready/damaged) or in the unfinished download (partial). */
  bytesOnDisk: number;
  /** 0 for a model that only 2.x offered. */
  sizeBytes: number;
  sizeMib: number;
  /** An estimate in MB, not a measurement. */
  minMemoryMb: number;
  /** Key of `settings.json` (en, ru, uk): the purpose in plain words. */
  purposeKey: string;
  downloadable: boolean;
  isDefault: boolean;
  /** Offered by 2.x: picked up by its file name, never downloaded. */
  legacy2x: boolean;
  /** The model file, when it is there. */
  path?: string | null;
  /** The host the download comes from. */
  sourceHost?: string | null;
}

export interface ModelErrorView {
  /** Key of `settings.json`, for example `settings.models.error.no_space`. */
  key: string;
  message: string;
  neededMb?: number | null;
  freeMb?: number | null;
  place?: string | null;
}

export interface ModelChoice {
  id: string;
  minMemoryMb: number;
  purposeKey: string;
}

export interface MemoryAdvice {
  fits: boolean;
  suggested: ModelChoice | null;
  best: ModelChoice | null;
}

/** Commands: `models_statuses`, `models_install { id, redownload? }`, `models_cancel { id }`,
 *  `models_remove { id }`, `models_memory_advice { id, availableMb }`,
 *  `models_language_hint { uiLocale, language }`. */
export const MODELS_UK_HINT_KEY = "settings.models.warn.uk_set_language";
