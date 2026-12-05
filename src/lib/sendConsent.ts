/** The consent commands (card 86). Rust keeps the consents and enforces them. */
import type { AppSettings } from "../types/settings";

/** A send that waits for consent (`send_consent.rs::Outgoing`). */
export type PendingSend = {
  kind: "recognition" | "images" | "summary";
  host: string;
  local: boolean;
  parts: Array<"text" | "frames" | "audio" | "images" | "title">;
};

/** Empty when nothing is asked, and outside the app: Rust refuses by itself. */
export async function pendingSends(
  settings: AppSettings,
  sources: string[],
  summary: boolean,
): Promise<PendingSend[]> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const sends = await invoke<PendingSend[] | null>("pending_sends", {
      settings,
      sources,
      summary,
    });
    return Array.isArray(sends) ? sends : [];
  } catch {
    return [];
  }
}

export async function grantSendConsent(kind: PendingSend["kind"], host: string): Promise<void> {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("grant_send_consent", { kind, host });
}

export type SendConsent = Pick<PendingSend, "kind" | "host">;

export async function listSendConsents(): Promise<SendConsent[]> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const list = await invoke<SendConsent[] | null>("list_send_consents");
    return Array.isArray(list) ? list : [];
  } catch {
    return [];
  }
}

export async function revokeSendConsent(kind: PendingSend["kind"], host: string): Promise<void> {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("revoke_send_consent", { kind, host });
}
