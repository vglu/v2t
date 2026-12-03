import { useState } from "react";
import { useTranslation } from "react-i18next";
import { isLocalAddress, isPlainHttpExternal, OLLAMA_ADDRESS } from "../lib/briefService";
import type { AppSettings } from "../types/settings";

type Check =
  | { state: "idle" }
  | { state: "busy" }
  | { state: "ok" }
  | { state: "failed"; message: string };

/** Address, model and key of the OpenAI-compatible Brief service. */
export function BriefServiceFields({
  settings,
  onChange,
}: {
  settings: AppSettings;
  onChange: (next: AppSettings) => void;
}) {
  const { t } = useTranslation("settings");
  const [check, setCheck] = useState<Check>({ state: "idle" });
  const address = settings.briefBaseUrl;

  async function run() {
    setCheck({ state: "busy" });
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("check_brief_service", { settings });
      setCheck({ state: "ok" });
    } catch (e) {
      setCheck({ state: "failed", message: e instanceof Error ? e.message : String(e) });
    }
  }

  const edit = (patch: Partial<AppSettings>) => {
    setCheck({ state: "idle" });
    onChange({ ...settings, ...patch });
  };

  return (
    <>
      <label className="field">
        <span>{t("brief.address_label")}</span>
        <input
          type="text"
          data-testid="brief-address"
          value={address}
          placeholder={OLLAMA_ADDRESS}
          onChange={(e) => edit({ briefBaseUrl: e.target.value })}
        />
      </label>
      <button
        type="button"
        className="ghost"
        data-testid="brief-preset-ollama"
        onClick={() => edit({ briefBaseUrl: OLLAMA_ADDRESS })}
      >
        {t("brief.preset_ollama")}
      </button>
      {address.trim() ? (
        <p className="hint" data-testid="brief-address-note">
          {isLocalAddress(address) ? t("brief.address_local") : t("brief.address_external")}
        </p>
      ) : null}
      {settings.briefApiKey.trim() && isPlainHttpExternal(address) ? (
        <p className="hint" role="alert" data-testid="brief-plain-http-note">
          {t("brief.key_plain_http")}
        </p>
      ) : null}
      <label className="field">
        <span>{t("brief.openai_model_label")}</span>
        <input
          type="text"
          data-testid="brief-openai-model"
          value={settings.briefOpenaiModel}
          onChange={(e) => edit({ briefOpenaiModel: e.target.value })}
        />
      </label>
      <label className="field">
        <span>{t("brief.key_label")}</span>
        <input
          type="password"
          data-testid="brief-api-key"
          autoComplete="off"
          value={settings.briefApiKey}
          onChange={(e) => edit({ briefApiKey: e.target.value })}
        />
        <p className="hint">{t("brief.key_hint")}</p>
      </label>
      <label className="field">
        <span>{t("brief.part_label")}</span>
        <input
          type="number"
          data-testid="brief-part-chars"
          min={0}
          step={1000}
          value={settings.briefPartChars || ""}
          placeholder="8000"
          onChange={(e) =>
            edit({ briefPartChars: Math.max(0, Math.floor(Number(e.target.value) || 0)) })
          }
        />
        <p className="hint">{t("brief.part_hint")}</p>
      </label>
      <button
        type="button"
        className="ghost"
        data-testid="brief-check"
        disabled={check.state === "busy"}
        onClick={() => void run()}
      >
        {t("brief.check")}
      </button>
      {check.state === "ok" || check.state === "failed" ? (
        <p className="hint" role="status" data-testid="brief-check-result">
          {check.state === "ok" ? t("brief.check_ok") : check.message}
        </p>
      ) : null}
    </>
  );
}
