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

export const skipped: string[] = [];
