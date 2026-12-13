/** The column filters of a job (card 139): the name contains, the state equals. */
import type { ShownStatus } from "./processing";

export type JobFilter = { name: string; state: ShownStatus | "" };

export const NO_FILTER: JobFilter = { name: "", state: "" };
