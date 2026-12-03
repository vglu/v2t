/** Theme and skin of the interface (card 94). */
import type { UiSkin, UiTheme } from "../types/settings";

export type Appearance = { skin: "paper" | "studio"; mode: "light" | "dark" };

/** The settings are read after the first paint; `index.html` reads this copy before it. */
const STORAGE_KEY = "v2t.appearance";
const DARK_QUERY = "(prefers-color-scheme: dark)";

/** Keep in step with the inline script of `index.html`. */
export function resolveAppearance(theme: UiTheme, skin: UiSkin, systemDark: boolean): Appearance {
  const mode = theme === "light" || theme === "dark" ? theme : systemDark ? "dark" : "light";
  return {
    mode,
    skin: skin === "paper" || skin === "studio" ? skin : mode === "dark" ? "studio" : "paper",
  };
}

/** Returns the function that stops following the OS. */
export function applyAppearance(theme: UiTheme, skin: UiSkin): () => void {
  const system = typeof window.matchMedia === "function" ? window.matchMedia(DARK_QUERY) : null;
  const apply = () => {
    const look = resolveAppearance(theme, skin, system?.matches ?? false);
    document.documentElement.dataset.mode = look.mode;
    document.documentElement.dataset.skin = look.skin;
  };
  apply();
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ theme, skin }));
  } catch {
    // Without storage only the first paint of the next launch is affected.
  }
  system?.addEventListener("change", apply);
  return () => system?.removeEventListener("change", apply);
}
