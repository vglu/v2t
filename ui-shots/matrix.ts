/** The matrix of `ui-acceptance.md`, point 2. An axis that does not exist yet is named in `skipped`. */
export const matrix = {
  languages: ["en", "ru", "uk"] as const,
  themes: ["light", "dark"] as const,
  skins: ["paper", "studio"] as const,
  sizes: [
    { width: 800, height: 600 },
    { width: 375, height: 800 },
  ],
};

/**
 * Card 109: the other five languages are photographed in a narrow group, not over the whole matrix:
 * one theme (light, paper), the two sizes, and only the main screens.
 */
export const otherLanguages = ["de", "es", "fr", "pl", "pt"] as const;
export const otherScreens = [
  "first-run",
  "queue",
  "proc-download",
  "settings-simple",
  "components-ready",
  "components-error",
];

export const skipped: string[] = [];
