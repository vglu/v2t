/**
 * The developer block of the settings screen (card 104): the REST server, its
 * state, token and lists. Every part is written into `apiServer` on its own
 * (ADR 0002); the server restarts after the write, as before.
 */
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { FieldSaves } from "../../lib/fieldSaves";
import type { ApiServerInfo } from "../../lib/invokeSafe";
import { isProbablyWindows } from "../../lib/platform";
import { SETTINGS_CATALOG } from "../../lib/settingsCatalog";
import type { ApiServerSettings, AppSettings } from "../../types/settings";
import { catalogWords, SaveState, SettingControlView, type Control } from "./SettingField";

export type RestServer = {
  info: ApiServerInfo | null;
  /** Why the last start failed. */
  error: string | null;
  appVersion: string | null;
  /** Both reject with the reason; the reason also lands in `error`. */
  onRestart: () => Promise<unknown>;
  onRegenerate: () => Promise<unknown>;
};

type ListKey = "webhookAllowedHosts" | "allowedFolders";

/** A bare name or address, as the webhook check of Rust reads it. */
export function isWebhookHost(entry: string): boolean {
  const bare = entry.replace(/^\[(.*)\]$/, "$1");
  const ipv6 = /^[0-9a-f.]*:[0-9a-f.]*:[0-9a-f:.]*$/i.test(bare);
  if (!ipv6 && /[\s/\\:@?#[\]]/.test(bare)) return false;
  try {
    return new URL(`http://${ipv6 ? `[${bare}]` : bare}/`).hostname !== "";
  } catch {
    return false;
  }
}

/** A webhook sent there stays on this computer or in the local network. */
export function isInsideAddress(entry: string): boolean {
  const bare = entry.replace(/^\[(.*)\]$/, "$1");
  let host: string;
  try {
    host = new URL(`http://${bare.includes(":") ? `[${bare}]` : bare}/`).hostname;
  } catch {
    return false;
  }
  host = host.replace(/\.$/, "");
  if (host === "localhost" || /^\[(::1\]|f[cd]|fe[89ab])/.test(host)) return true;
  return /^(10|127|192\.168|169\.254|172\.(1[6-9]|2\d|3[01]))(\.\d+){2,3}$/.test(host);
}

/** Why the server did not start. Rust ends every such line with the question
 * "is the port already in use?", so only the system's own words are read. */
export function startFailure(error: string): "port_taken" | "port_denied" | "failed" {
  const reason = error.replace("(is the port already in use?)", "");
  if (/address already in use|os error (10048|98|48)\b/i.test(reason)) return "port_taken";
  if (/permission denied|os error (10013|13)\b/i.test(reason)) return "port_denied";
  return "failed";
}

/** REST takes full paths only. */
export function isFullPath(entry: string): boolean {
  return isProbablyWindows() ? /^([a-z]:[\\/]|\\\\)/i.test(entry) : entry.startsWith("/");
}

function ListEditor({
  name,
  saves,
  stored,
  onSave,
}: {
  name: ListKey;
  saves: FieldSaves;
  stored: string[];
  onSave: (id: string, next: string[]) => void;
}) {
  const { t } = useTranslation("settings");
  const inputId = useId();
  const hintId = useId();
  const [entered, setEntered] = useState("");
  const [problem, setProblem] = useState<"host" | "folder" | "duplicate" | null>(null);
  const folders = name === "allowedFolders";
  const part = SETTINGS_CATALOG.apiServer.parts![name];
  const words = catalogWords(t, part);
  const id = `apiServer.${name}`;
  const draft = saves.drafts[id] as string[] | undefined;
  const shown = (draft ?? stored).filter((entry) => entry.trim());
  const inside = folders
    ? []
    : [...new Set([...shown, entered.trim()])].filter((e) => e && isInsideAddress(e));

  const add = (value: string) => {
    const entry = value.trim();
    if (!entry) return;
    const wrong = folders ? !isFullPath(entry) && "folder" : !isWebhookHost(entry) && "host";
    const twice = shown.some((e) => e.trim().toLowerCase() === entry.toLowerCase());
    if (wrong || twice) {
      setProblem(wrong || "duplicate");
      return;
    }
    setProblem(null);
    setEntered("");
    onSave(id, [...shown, entry]);
  };

  return (
    <div role="group" aria-label={words.label} data-testid={`list-${id}`}>
      <label className="setting-label" htmlFor={inputId}>
        {words.label}
      </label>
      {shown.length > 0 ? (
        <ul className="setting-list">
          {shown.map((entry) => (
            <li key={entry}>
              <span className="setting-path">{entry}</span>
              <button
                type="button"
                aria-label={t("screen.rest.remove_entry", { entry })}
                onClick={() => onSave(id, shown.filter((e) => e !== entry))}
              >
                {t("screen.rest.remove")}
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      <div className="setting-row">
        <input
          id={inputId}
          type="text"
          spellCheck={false}
          autoComplete="off"
          aria-describedby={hintId}
          aria-invalid={problem !== null}
          placeholder={t(folders ? "screen.rest.example_folder" : "screen.rest.example_host")}
          value={entered}
          onChange={(e) => {
            setEntered(e.target.value);
            setProblem(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") add(entered);
          }}
        />
        <button type="button" onClick={() => add(entered)}>
          {t("screen.rest.add")}
        </button>
        {folders ? (
          <button
            type="button"
            onClick={() =>
              void import("@tauri-apps/plugin-dialog")
                .then(({ open }) => open({ directory: true, multiple: false }))
                .then((path) => typeof path === "string" && add(path))
            }
          >
            {t("screen.choose")}
          </button>
        ) : null}
      </div>
      {problem ? (
        <p className="setting-error" role="alert">
          {t(`screen.rest.invalid_${problem}`)}
        </p>
      ) : null}
      <SaveState
        name={words.label}
        status={saves.status[id]}
        unsaved={draft !== undefined}
        onRetry={() => draft && onSave(id, draft)}
      />
      <p className="hint" id={hintId}>
        {words.hint}
      </p>
      {inside.length > 0 ? (
        <p className="setting-note setting-note--warn" data-testid="inside-network">
          {t("screen.rest.inside_network", { entry: inside.join(", ") })}
        </p>
      ) : null}
    </div>
  );
}

export function RestSettings({
  settings,
  saves,
  server,
}: {
  settings: AppSettings;
  saves: FieldSaves;
  server: RestServer;
}) {
  const { t } = useTranslation("settings");
  const parts = SETTINGS_CATALOG.apiServer.parts!;
  const api = settings.apiServer;
  const { info, error } = server;
  const [tokenShown, setTokenShown] = useState(false);
  /** What the last press of a "Copy" button did. */
  const [copied, setCopied] = useState<{ what: "token" | "address"; ok: boolean } | null>(null);
  /** A new token was made while the block was open. */
  const [replaced, setReplaced] = useState(false);
  const [busy, setBusy] = useState(false);

  const copy = (what: "token" | "address", text: string) =>
    void Promise.resolve()
      .then(() => navigator.clipboard.writeText(text))
      .then(
        () => setCopied({ what, ok: true }),
        () => setCopied({ what, ok: false }),
      );
  const copyResult = (what: "token" | "address") => (
    <p role="status" className="hint">
      {copied?.what !== what
        ? ""
        : t(copied.ok ? "screen.rest.copied" : "screen.rest.copy_failed")}
    </p>
  );

  /** The reason of a failure is already in `server.error`. */
  const run = async (operation: () => Promise<unknown>, done?: () => void) => {
    setBusy(true);
    try {
      await operation();
      done?.();
    } catch {
      /* said by the status line */
    } finally {
      setBusy(false);
    }
  };

  // The failure of a start at launch is only in the log file: one more try
  // gives the reason. Decided once, by the first state that is known.
  const checked = useRef(false);
  useEffect(() => {
    if (checked.current || !info) return;
    checked.current = true;
    if (api.enabled && !info.running && !error) void run(server.onRestart);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [info]);

  const write = <K extends keyof ApiServerSettings>(key: K, value: ApiServerSettings[K]) =>
    (fresh: AppSettings) => ({ apiServer: { ...fresh.apiServer, [key]: value } });

  const failure = api.enabled && error !== null ? startFailure(error) : null;

  const control = (key: "enabled" | "port"): Control => {
    const words = catalogWords(t, parts[key]);
    return {
      id: `apiServer.${key}`,
      kind: parts[key].control,
      ...words,
      hint:
        key === "enabled" && !api.enabled
          ? `${words.hint} ${t("screen.rest.off_by_default")}`
          : words.hint,
      invalid: key === "port" && (failure === "port_taken" || failure === "port_denied"),
      stored: key === "enabled" ? api.enabled : String(api.port),
      change: (entered) =>
        key === "enabled"
          ? write("enabled", Boolean(entered))
          : write("port", Math.min(65535, Math.max(0, Math.floor(Number(entered) || 0)))),
    };
  };

  const status = !api.enabled
    ? t("screen.rest.off")
    : failure
      ? t("screen.rest.not_running")
      : info?.running
        ? t("screen.rest.running", { port: info.port })
        : t("screen.rest.stopped");
  const address = `http://127.0.0.1:${api.port}`;
  // `curl` alone is another command in Windows PowerShell.
  const example = `${isProbablyWindows() ? "curl.exe" : "curl"} -H "Authorization: Bearer ${t("screen.rest.your_token")}" ${address}/v1/health`;
  const token = api.bearerToken;
  const tokenWords = catalogWords(t, parts.bearerToken);

  return (
    <>
      <p className="hint">{t("screen.rest.intro")}</p>
      {server.appVersion ? (
        <div>
          <p className="setting-label">{t("screen.rest.about")}</p>
          <p className="hint" data-testid="rest-version">
            {t("screen.rest.version", { version: server.appVersion })}
          </p>
        </div>
      ) : null}
      <div data-testid="rest-status">
        <p
          className={failure ? "setting-error" : "setting-path"}
          role={failure ? "alert" : "status"}
        >
          {status}
        </p>
        {failure ? (
          <>
            <p className="setting-path">{t(`screen.rest.${failure}`)}</p>
            {failure === "port_taken" ? (
              <p className="hint">
                {t("screen.rest.try_port", {
                  port: api.port < 65535 ? api.port + 1 : api.port - 1,
                })}
              </p>
            ) : null}
            <details>
              <summary>{t("screen.rest.details")}</summary>
              <pre>{error}</pre>
            </details>
          </>
        ) : null}
      </div>
      <SettingControlView control={control("enabled")} saves={saves} />
      {!api.enabled ? <p className="hint">{t("screen.rest.docs_later")}</p> : null}
      {parts.port.visible(settings) ? (
        <>
          <div className="setting-row">
            <button type="button" disabled={busy} onClick={() => void run(server.onRestart)}>
              {t("screen.rest.restart")}
            </button>
            {info?.running ? (
              <a href={`${info.baseUrl}/v1/docs`} target="_blank" rel="noreferrer">
                {t("screen.rest.docs")}
              </a>
            ) : null}
          </div>
          <SettingControlView control={control("port")} saves={saves} />
          <div role="group" aria-label={t("screen.rest.address")}>
            <p className="setting-label">{t("screen.rest.address")}</p>
            <div className="setting-row">
              <code className="setting-path" data-testid="rest-address">
                {address}
              </code>
              <button
                type="button"
                aria-label={t("screen.rest.copy_address")}
                onClick={() => copy("address", address)}
              >
                {t("screen.rest.copy")}
              </button>
            </div>
            {copyResult("address")}
            <p className="hint">{t("screen.rest.example")}</p>
            <pre className="setting-example" data-testid="rest-example">
              {example}
            </pre>
          </div>
          <div role="group" aria-label={tokenWords.label}>
            <p className="setting-label">{tokenWords.label}</p>
            <div className="setting-row">
              {token ? (
                <>
                  <input
                    data-testid="rest-token"
                    aria-label={tokenWords.label}
                    type={tokenShown ? "text" : "password"}
                    readOnly
                    // A hidden token is not in the page at all.
                    value={tokenShown ? token : "••••••••••••"}
                  />
                  <button type="button" onClick={() => setTokenShown((was) => !was)}>
                    {tokenShown ? t("screen.rest.hide") : t("screen.rest.show")}
                  </button>
                  <button type="button" onClick={() => copy("token", token)}>
                    {t("screen.rest.copy")}
                  </button>
                </>
              ) : (
                <p className="hint">{t("screen.rest.token_later")}</p>
              )}
              <button
                type="button"
                disabled={busy}
                onClick={() =>
                  void run(server.onRegenerate, () => {
                    setCopied(null);
                    setTokenShown(true);
                    setReplaced(true);
                  })
                }
              >
                {t("screen.rest.new_token")}
              </button>
            </div>
            {copyResult("token")}
            {replaced ? (
              <>
                <p className="setting-note setting-note--warn">{t("screen.rest.shown_once")}</p>
                <p className="setting-note setting-note--warn">{t("screen.rest.old_stopped")}</p>
              </>
            ) : null}
            <p className="hint">{tokenWords.hint}</p>
          </div>
          {(["webhookAllowedHosts", "allowedFolders"] as const).map((key) => (
            <ListEditor
              key={key}
              name={key}
              saves={saves}
              stored={api[key] ?? []}
              onSave={(id, next) => void saves.save(id, next, write(key, next))}
            />
          ))}
        </>
      ) : null}
    </>
  );
}
