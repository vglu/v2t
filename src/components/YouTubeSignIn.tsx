/**
 * "YouTube sign-in" (card 81): the user's own choice to let the downloader use
 * the sign-in their browser already has. Nothing about a browser is asked for
 * until that choice is made. The backend is card 80 (`youtube_signin.rs`).
 */
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { AppSettings, CookiesFromBrowser } from "../types/settings";

export type SignInFields = Pick<AppSettings, "cookiesFromBrowser" | "cookiesProfile">;

const FIREFOX: SignInFields = { cookiesFromBrowser: "firefox", cookiesProfile: null };
const OFF: SignInFields = { cookiesFromBrowser: "none", cookiesProfile: null };

/** Firefox first: it is the one chosen when the switch is turned on. */
const BROWSERS = ["firefox", "chrome", "edge", "brave"] as const;
const BROWSER_NAMES: Record<(typeof BROWSERS)[number], string> = {
  firefox: "Firefox",
  chrome: "Chrome",
  edge: "Edge",
  brave: "Brave",
};

const CODES = [
  "ok",
  "browserNotFound",
  "cookieStoreLocked",
  "rateLimited",
  "botCheck",
  "notSignedIn",
  "ytdlpOutdated",
  "offline",
  "unknown",
] as const;
/** The codes of the backend, and `failed` for a check that did not run. */
type ResultCode = (typeof CODES)[number] | "failed";
export type TroubleReason = "rateLimited" | "botCheck" | "signInRequired";

type Discovery = { found: boolean; profiles: { id: string; name: string }[] };
type Looked = { browser: string } & ({ data: Discovery } | { error: string });
type Result = { code: ResultCode; about: string; details?: string };

const aboutKey = (browser: string, profile: string) => `${browser}:${profile}`;

function Details({ text }: { text?: string }) {
  const { t } = useTranslation("common");
  if (!text) return null;
  return (
    <details className="signin-details">
      <summary>{t("youtube_signin.details")}</summary>
      <pre>{text}</pre>
    </details>
  );
}

/** What happened and what to do about it. */
function Outcome({ code, todo = true }: { code: ResultCode | TroubleReason; todo?: boolean }) {
  const { t } = useTranslation("common");
  return (
    <>
      <p className="signin-what">{t(`youtube_signin.result.${code}.what`)}</p>
      {todo ? <p>{t(`youtube_signin.result.${code}.todo`)}</p> : null}
    </>
  );
}

type TroubleProps = {
  reason: TroubleReason;
  settings: SignInFields;
  /** Must save these fields and nothing else; the download is not repeated. */
  onUseFirefox: (fields: SignInFields) => void;
  details?: string;
  /** Off where the same warning is already on the screen. */
  warn?: boolean;
  /** Off where the screen already says what to do. */
  todo?: boolean;
};

/** A site turned the download away: say so and offer Firefox. */
export function SignInTrouble({
  reason,
  settings,
  onUseFirefox,
  details,
  warn = true,
  todo,
}: TroubleProps) {
  const { t } = useTranslation("common");
  const [chosen, setChosen] = useState(false);
  const onFirefox = settings.cookiesFromBrowser === "firefox";
  return (
    <div className="signin-result signin-result--warn" role="status" data-testid="signin-result">
      <Outcome code={reason} todo={todo} />
      {!onFirefox ? (
        <>
          {warn ? <p>{t("youtube_signin.separate_account")}</p> : null}
          <button
            type="button"
            onClick={() => {
              setChosen(true);
              onUseFirefox(FIREFOX);
            }}
          >
            {t("youtube_signin.use_firefox")}
          </button>
          <p className="hint">{t("youtube_signin.why_firefox")}</p>
        </>
      ) : chosen ? (
        <p>{t("youtube_signin.firefox_chosen")}</p>
      ) : null}
      <Details text={details} />
    </div>
  );
}

type Props = {
  settings: SignInFields;
  onChange: (fields: SignInFields) => void;
  onUseFirefox: (fields: SignInFields) => void;
  /** Shown right under the switch, e.g. whether it was saved. */
  notice?: ReactNode;
  /** More to read, behind "More". */
  more?: ReactNode;
};

export function YouTubeSignIn({ settings, onChange, onUseFirefox, notice, more }: Props) {
  const { t } = useTranslation("common");
  const titleId = useId();
  const browser = BROWSERS.find((b) => b === settings.cookiesFromBrowser);
  const profile = settings.cookiesProfile ?? "";
  const about = aboutKey(browser ?? "", profile);

  const [looked, setLooked] = useState<Looked | null>(null);
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState<Result | null>(null);
  /** Number of the check being waited for; 0 when there is none. */
  const waiting = useRef(0);
  const started = useRef(0);

  function stop() {
    if (!waiting.current) return;
    waiting.current = 0;
    setChecking(false);
    void invoke("cancel_youtube_signin_check").catch(() => {});
  }

  useEffect(() => {
    if (!browser) return;
    let current = true;
    setLooked(null);
    invoke<Discovery>("detect_browser_profiles", { browser }).then(
      (data) => current && setLooked({ browser, data }),
      (e) => current && setLooked({ browser, error: String(e) }),
    );
    return () => {
      current = false;
    };
  }, [browser]);

  // A check belongs to the browser and profile it was started for.
  useEffect(() => stop, [about]);

  async function runCheck(chosen: CookiesFromBrowser) {
    const mine = ++started.current;
    waiting.current = mine;
    setChecking(true);
    setResult(null);
    let next: Result;
    try {
      const answer = await invoke<string>("check_youtube_signin", {
        browser: chosen,
        profile: profile || null,
      });
      next = { code: CODES.find((c) => c === answer) ?? "unknown", about };
    } catch (e) {
      next = { code: "failed", about, details: String(e) };
    }
    if (waiting.current !== mine) return;
    waiting.current = 0;
    setChecking(false);
    setResult(next);
  }

  const seen = looked && looked.browser === browser ? looked : null;
  const found = seen && "data" in seen ? seen.data : null;
  const profiles = found?.profiles ?? [];
  const name = browser ? BROWSER_NAMES[browser] : "";
  const shown = result && result.about === about ? result : null;
  const trouble =
    shown && (shown.code === "rateLimited" || shown.code === "botCheck") ? shown.code : null;

  return (
    <section className="signin" aria-labelledby={titleId} data-testid="youtube-signin">
      <h3 id={titleId}>{t("youtube_signin.title")}</h3>
      <label className="field checkbox">
        <input
          type="checkbox"
          checked={browser !== undefined}
          onChange={(e) => {
            setResult(null);
            onChange(e.target.checked ? FIREFOX : OFF);
          }}
        />
        <span>{t("youtube_signin.toggle")}</span>
      </label>
      {notice}
      <p className="hint">{t("youtube_signin.reads")}</p>
      <details className="signin-details">
        <summary>{t("youtube_signin.more")}</summary>
        <p>{t("youtube_signin.intro")}</p>
        <p className="signin-account">{t("youtube_signin.separate_account")}</p>
        {more}
      </details>

      {browser ? (
        <>
          <label className="field">
            <span>{t("youtube_signin.browser")}</span>
            <select
              value={browser}
              onChange={(e) => {
                setResult(null);
                // A profile belongs to the browser it was chosen for.
                onChange({
                  cookiesFromBrowser: e.target.value as CookiesFromBrowser,
                  cookiesProfile: null,
                });
              }}
            >
              {BROWSERS.map((b) => (
                <option key={b} value={b}>
                  {BROWSER_NAMES[b]}
                </option>
              ))}
            </select>
          </label>

          <p
            className={found && !found.found ? "hint hint--warn" : "hint"}
            role="status"
            data-testid="signin-found"
          >
            {!seen
              ? t("youtube_signin.looking", { browser: name })
              : !found
                ? t("youtube_signin.look_failed", { browser: name })
                : found.found
                  ? t("youtube_signin.found", { browser: name })
                  : t("youtube_signin.not_found", { browser: name })}
          </p>
          <Details text={seen && "error" in seen ? seen.error : undefined} />

          <label className="field">
            <span>{t("youtube_signin.profile")}</span>
            <select
              value={profile}
              onChange={(e) => {
                setResult(null);
                onChange({
                  cookiesFromBrowser: browser,
                  cookiesProfile: e.target.value || null,
                });
              }}
            >
              <option value="">{t("youtube_signin.profile_default")}</option>
              {profile && !profiles.some((p) => p.id === profile) ? (
                <option value={profile}>{profile}</option>
              ) : null}
              {profiles.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>

          <p className="hint">
            {t(
              browser === "firefox"
                ? "youtube_signin.close_firefox"
                : "youtube_signin.prefer_firefox",
            )}
          </p>

          <div className="signin-actions">
            {checking ? (
              <>
                <span role="status">{t("youtube_signin.checking")}</span>
                <button type="button" onClick={stop}>
                  {t("youtube_signin.cancel")}
                </button>
              </>
            ) : (
              <button type="button" onClick={() => void runCheck(browser)}>
                {t("youtube_signin.check")}
              </button>
            )}
          </div>

          {trouble ? (
            <SignInTrouble
              reason={trouble}
              settings={settings}
              warn={false}
              onUseFirefox={(fields) => {
                // The answer stays on the screen next to what was chosen.
                setResult({ code: trouble, about: aboutKey("firefox", "") });
                onUseFirefox(fields);
              }}
            />
          ) : shown ? (
            <div
              className={`signin-result signin-result--${shown.code === "ok" ? "ok" : "warn"}`}
              role="status"
              data-testid="signin-result"
            >
              <Outcome code={shown.code} />
              <Details text={shown.details} />
            </div>
          ) : null}
        </>
      ) : null}
    </section>
  );
}
