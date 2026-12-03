import type { AppSettings } from "../types/settings";

export const OLLAMA_ADDRESS = "http://127.0.0.1:11434/v1";

/** Mirror of Rust `is_local_address`: only 127.0.0.1, localhost and ::1 stay
 * on this computer; the local network is outside. */
export function isLocalAddress(address: string): boolean {
  try {
    const url = new URL(address.trim());
    return ["127.0.0.1", "localhost", "[::1]"].includes(url.hostname);
  } catch {
    return false;
  }
}

/** Whether a request to `address` leaves this computer unencrypted, the key
 * included: plain http to a host that is not local. */
export function isPlainHttpExternal(address: string): boolean {
  try {
    return new URL(address.trim()).protocol === "http:" && !isLocalAddress(address);
  } catch {
    return false;
  }
}

/** Whether the chosen Brief service has what it needs to be asked. */
export function briefServiceReady(settings: AppSettings): boolean {
  switch (settings.briefProvider) {
    case "gemini":
      return Boolean(settings.geminiApiKey);
    case "openaiCompatible":
      return Boolean(settings.briefBaseUrl.trim() && settings.briefOpenaiModel.trim());
    default:
      return false;
  }
}
