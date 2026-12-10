/**
 * Card 118: what the "Licenses" section shows. Everything is built into the program: the components
 * manifest, `licenses/notices.json` (what is bundled but not in the manifest) and the license texts.
 * No backend call and no network.
 */
import manifest from "../../src-tauri/components.manifest.json";
import notices from "../../licenses/notices.json";

/** The license texts, by their path in the repository (`license_file`). */
const TEXTS = import.meta.glob(["../../licenses/*.txt", "../../src-tauri/assets/fonts/OFL.txt"], {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

export type LicenseEntry = {
  /** The id: the component name of the manifest or of notices.json. */
  name: string;
  /** The name a person reads (a program name, never translated). */
  title: string;
  version: string;
  license: string;
  licenseFile: string;
  sourceUrl: string;
  text: string | null;
};

/** How the manifest's components are named on screen (the same as the section of components). */
const TITLES: Record<string, string> = {
  "yt-dlp": "yt-dlp",
  deno: "Deno",
  ffmpeg: "ffmpeg, ffprobe",
};

type Raw = {
  name: string;
  title?: string;
  version: string;
  license?: string;
  license_file?: string;
  source_url?: string;
};

const entry = (raw: Raw): LicenseEntry => {
  const licenseFile = raw.license_file ?? "unknown";
  return {
    name: raw.name,
    title: raw.title ?? TITLES[raw.name] ?? raw.name,
    version: raw.version,
    license: raw.license ?? "unknown",
    licenseFile,
    sourceUrl: raw.source_url ?? "unknown",
    text: TEXTS[`../../${licenseFile}`] ?? null,
  };
};

export function licenseEntries(): LicenseEntry[] {
  return [...(manifest.components as Raw[]), ...(notices.notices as Raw[])].map(entry);
}

/** Only an https address is handed to the system browser. */
export const isOpenableSource = (url: string) => /^https:\/\/[^\s]+$/.test(url);
