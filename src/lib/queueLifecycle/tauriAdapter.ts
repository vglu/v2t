import type { StagePort, StorePort } from "./types";

const notYet = () => Promise.reject(new Error("not implemented"));

export const tauriStages: StagePort = {
  acquire: notYet,
  transcribe: notYet,
  brief: notYet,
  cancel: notYet,
  releaseSlot: notYet,
  release: notYet,
};

export const tauriStore: StorePort = {
  load: notYet,
  save: notYet,
};
