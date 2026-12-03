/** Theme and skin of the interface (card 94). */
import type { UiSkin, UiTheme } from "../types/settings";

export type Appearance = { skin: "paper" | "studio"; mode: "light" | "dark" };

export function resolveAppearance(_theme: UiTheme, _skin: UiSkin, _systemDark: boolean): Appearance {
  return { skin: "paper", mode: "light" };
}

/** Returns the function that stops following the OS. */
export function applyAppearance(_theme: UiTheme, _skin: UiSkin): () => void {
  return () => {};
}
