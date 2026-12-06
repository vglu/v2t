/** Choosing who writes the summaries (card 100). Nothing is chosen for the user,
 * and the consent window follows as the last step. */
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { summaryReasonOf } from "../lib/briefResult";
import {
  briefServiceReady,
  isLocalAddress,
  isPlainHttpExternal,
  OLLAMA_ADDRESS,
} from "../lib/briefService";
import type { AppSettings } from "../types/settings";
import type { SummaryReason } from "../types/queue";
import { Dialog } from "./Modal";

type Choice = "local" | "gemini" | "own";
const CHOICES: Choice[] = ["local", "gemini", "own"];
const GEMINI_KEY_PAGE = "https://aistudio.google.com/apikey";

/** The choice already made; none until the service is really set up. */
function chosenOf(settings: AppSettings): Choice | null {
  if (!briefServiceReady(settings)) return null;
  if (settings.briefProvider === "gemini") return "gemini";
  return isLocalAddress(settings.briefBaseUrl) ? "local" : "own";
}

type Check = "idle" | "busy" | "ok" | SummaryReason;

export function ServiceSetup({
  settings,
  onDone,
  onClose,
}: {
  settings: AppSettings;
  onDone: (next: AppSettings) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation("shell");
  const about = useId();
  const errorId = useId();
  const [choice, setChoice] = useState<Choice | null>(() => chosenOf(settings));
  const [address, setAddress] = useState(settings.briefBaseUrl);
  const [name, setName] = useState(settings.briefOpenaiModel);
  // Kept out of state used for rendering: the key must not reach the DOM.
  const key = useRef("");
  /** Redraws when a key appears or goes: "Continue" depends on it. */
  const [, setTyped] = useState(false);
  const [check, setCheck] = useState<Check>("idle");
  /** The answer of a check for something since edited is dropped. */
  const asked = useRef(0);
  /** The key page did not open: its address is shown instead. */
  const [pageFailed, setPageFailed] = useState(false);

  const edited = () => {
    asked.current += 1;
    setCheck("idle");
  };

  function choose(next: Choice) {
    edited();
    setChoice(next);
    key.current = "";
    setTyped(false);
    if (next === "local" && !isLocalAddress(address)) setAddress(OLLAMA_ADDRESS);
    if (next === "own" && isLocalAddress(address)) setAddress("");
  }

  function draft(): AppSettings {
    if (choice === "gemini") {
      return {
        ...settings,
        briefProvider: "gemini",
        geminiApiKey: key.current || settings.geminiApiKey,
      };
    }
    return {
      ...settings,
      briefProvider: "openaiCompatible",
      briefBaseUrl: address.trim(),
      briefOpenaiModel: name.trim(),
      briefApiKey: key.current || settings.briefApiKey,
    };
  }

  async function openKeyPage() {
    try {
      const { openUrl } = await import("@tauri-apps/plugin-opener");
      await openUrl(GEMINI_KEY_PAGE);
    } catch {
      setPageFailed(true);
    }
  }

  const wrongPlace = choice === "local" && address.trim() !== "" && !isLocalAddress(address);
  const complete = choice !== null && !wrongPlace && briefServiceReady(draft());

  const hasSaved =
    choice === "gemini" ? Boolean(settings.geminiApiKey) : Boolean(settings.briefApiKey);
  /** A saved key that stays, going where it already went: nothing to check. */
  const kept =
    hasSaved &&
    !key.current &&
    (choice === "gemini" ||
      (choice === "own" &&
        settings.briefProvider === "openaiCompatible" &&
        address.trim() === settings.briefBaseUrl.trim() &&
        name.trim() === settings.briefOpenaiModel.trim()));
  // A check that was run outranks the saved key: a failed one holds.
  const mayContinue = complete && (check === "ok" || (kept && check === "idle"));

  async function run() {
    const turn = ++asked.current;
    setCheck("busy");
    let result: Check = "ok";
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("check_brief_service", { settings: draft() });
    } catch (e) {
      // Only the kind of the failure: the text may repeat what was typed.
      result = summaryReasonOf(e instanceof Error ? e.message : String(e));
    }
    if (turn === asked.current) setCheck(result);
  }

  const failure =
    check === "idle" || check === "busy" || check === "ok"
      ? null
      : t(
          check === "key"
            ? "service.check_key"
            : check === "limit" || check === "network"
              ? `summary.reason.${check}`
              : "service.check_failed",
        );
  // In a low window the failure appears under the buttons of the window.
  const said = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    said.current?.scrollIntoView?.({ block: "nearest" });
  }, [failure]);

  return (
    <Dialog
      title={t("service.title")}
      close={t("consent.close")}
      describedBy={about}
      onClose={onClose}
    >
      <p className="modal-note" id={about}>
        {t("service.intro")}
      </p>
      <fieldset className="service-choices">
        <legend className="sr-only">{t("service.title")}</legend>
        {CHOICES.map((each) => (
          <label key={each}>
            <input
              type="radio"
              name="summary-service"
              checked={choice === each}
              onChange={() => choose(each)}
            />
            <span>
              <strong>{t(`service.${each}`)}</strong>
              <span className="hint">{t(`service.${each}_hint`)}</span>
            </span>
          </label>
        ))}
      </fieldset>

      {choice === "local" || choice === "own" ? (
        <>
          <label className="field">
            <span>{t("service.address")}</span>
            <input
              type="text"
              value={address}
              onChange={(e) => {
                edited();
                setAddress(e.target.value);
              }}
            />
          </label>
          {wrongPlace ? <p className="record-note record-partial">{t("service.not_local")}</p> : null}
          {choice === "own" && isPlainHttpExternal(address) ? (
            <p className="record-note record-partial" role="alert">
              {t("service.plain_http")}
            </p>
          ) : null}
          <label className="field">
            <span>{t("service.name")}</span>
            <input
              type="text"
              value={name}
              onChange={(e) => {
                edited();
                setName(e.target.value);
              }}
            />
          </label>
        </>
      ) : null}
      {choice === "gemini" || choice === "own" ? (
        <>
          <label className="field">
            <span>{t("service.key")}</span>
            {/* Uncontrolled: a controlled field would put the key into an attribute. */}
            <input
              key={choice}
              type="password"
              autoComplete="off"
              placeholder={hasSaved ? t("service.key_saved") : undefined}
              aria-invalid={check === "key" || undefined}
              aria-describedby={check === "key" ? errorId : undefined}
              onChange={(e) => {
                edited();
                key.current = e.target.value.trim();
                setTyped(key.current !== "");
              }}
            />
          </label>
          {choice === "own" ? (
            <p className="hint">{t("service.key_own")}</p>
          ) : (
            <p className="hint">
              <button type="button" className="service-link" onClick={() => void openKeyPage()}>
                {t("service.key_get")}
              </button>
              {pageFailed ? ` ${GEMINI_KEY_PAGE}` : null}
            </p>
          )}
        </>
      ) : null}

      {choice ? (
        <div className="service-check">
          <button type="button" disabled={!complete || check === "busy"} onClick={() => void run()}>
            {t("service.check")}
          </button>
          <p role="status">
            {check === "busy" ? t("service.checking") : check === "ok" ? t("service.check_ok") : ""}
          </p>
        </div>
      ) : null}
      {failure ? (
        <p ref={said} className="service-error" id={errorId} role="alert">
          {failure}
        </p>
      ) : null}
      {choice && !mayContinue ? (
        <p className="hint">{t(complete ? "service.check_first" : "service.fill")}</p>
      ) : null}
      {choice ? <p className="modal-note">{t("service.again")}</p> : null}

      <div className="modal-actions">
        <button type="button" onClick={onClose}>
          {t("service.cancel")}
        </button>
        <button
          type="button"
          className="primary"
          disabled={!mayContinue}
          onClick={() => onDone(draft())}
        >
          {t("service.continue")}
        </button>
      </div>
    </Dialog>
  );
}
