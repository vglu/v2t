/** Cards 111/115: mirrors `components.rs` / `components_commands.rs`. */

export type ComponentSource = "manual" | "downloaded" | "bundled" | "legacy";

export interface ComponentStatus {
  name: string;
  installed: string | null;
  previous: string | null;
  available: string;
  updateAvailable: boolean;
  compatible: boolean;
  busy: boolean;
  source: ComponentSource | null;
  activeVersion: string | null;
  error: string | null;
  /** Size of the download. */
  sizeBytes: number;
  /** What the folder of the component takes on the disk. */
  diskBytes: number;
  /** The file in use; never for a manual path. */
  path?: string | null;
  /** The host the download comes from. */
  sourceHost?: string;
  /** A build for this platform (ADR 0006), not a Windows program offered everywhere. */
  platformBuild?: boolean;
  /** Not in the installer: added by the person, and may be removed again. */
  optional?: boolean;
}

export interface ComponentErrorView {
  /** `checksum`, `network`, `no_space`, `probe_failed`, `busy`, `cancelled`, `disk`, … */
  code: string;
  message: string;
  neededMb?: number | null;
  freeMb?: number | null;
  /** For `no_space`: the disk or folder to free. */
  place?: string | null;
}
