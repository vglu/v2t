/** The matrix of `ui-acceptance.md`, point 2. An axis that does not exist yet is named in `skipped`. */
export const matrix = {
  languages: ["en", "ru", "uk"] as const,
  themes: ["light"] as const,
  skins: ["default"] as const,
  sizes: [
    { width: 800, height: 600 },
    { width: 375, height: 800 },
  ],
};

export const skipped: string[] = [
  "theme=dark: the interface has no themes yet (card 94)",
  "skin=paper|studio: the interface has no skins yet (card 94)",
];
