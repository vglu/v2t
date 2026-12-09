import { Trans, useTranslation } from "react-i18next";
import type { ComponentsStore } from "../lib/useComponents";
import type { PrefsTarget } from "../types/preferences";
import type { AppSettings, DependencyReport } from "../types/settings";

type Props = {
  report: DependencyReport | null;
  /** OS Documents path (for “using Documents” hint). */
  documentsPath: string | null;
  settings: Pick<
    AppSettings,
    "outputDir" | "apiKey" | "transcriptionMode" | "whisperCliPath"
  >;
  onOpenPreferences: (target?: PrefsTarget) => void;
  /** Say nothing when the setup is complete (the settings screen). */
  hideWhenReady?: boolean;
  /** Given on the settings screen: the button leads to the field itself. */
  onGoToField?: (key: "outputDir" | "apiKey") => void;
  /** The section of components is open: a notice that only leads there says nothing. */
  componentsShown?: boolean;
  /** What the component manager is doing, for the steps that a download settles. */
  downloads?: Pick<ComponentsStore, "running" | "problems">;
};

function StatusDot({ ok }: { ok: boolean }) {
  return (
    <span className={`readiness-dot ${ok ? "readiness-dot-ok" : "readiness-dot-bad"}`} aria-hidden />
  );
}

function pathsProbablyEqual(a: string | null | undefined, b: string | null | undefined): boolean {
  const x = a?.trim();
  const y = b?.trim();
  if (!x || !y) return false;
  return x.replace(/\\/g, "/").toLowerCase() === y.replace(/\\/g, "/").toLowerCase();
}

export function ReadinessPanel({
  report,
  documentsPath,
  settings,
  onOpenPreferences,
  hideWhenReady,
  onGoToField,
  componentsShown,
  downloads: manager,
}: Props) {
  const { t } = useTranslation("readiness");
  const { t: tSettings } = useTranslation("settings");
  const toolsUnknown = report === null;
  const ffmpegOk = report?.ffmpegFound ?? false;
  const ytDlpOk = report?.ytDlpFound ?? false;
  const outputOk = Boolean(settings.outputDir?.trim());
  const outputIsDocuments = pathsProbablyEqual(settings.outputDir, documentsPath);

  const useLocal = settings.transcriptionMode === "localWhisper";
  const useBrowser = settings.transcriptionMode === "browserWhisper";

  const whisperCliOk = !toolsUnknown && (report?.whisperCliFound ?? false);
  const modelOk = !toolsUnknown && (report?.whisperModelReady ?? false);
  const apiKeyOk = Boolean(settings.apiKey?.trim());

  const toolsReady = !toolsUnknown && ffmpegOk && ytDlpOk;
  const transcriptionReady = useLocal
    ? whisperCliOk && modelOk
    : useBrowser
      ? true
      : apiKeyOk;

  const allOk = toolsReady && outputOk && transcriptionReady;
  const localOnly = !toolsUnknown && ffmpegOk && !ytDlpOk && outputOk && transcriptionReady;

  function fixTarget(): PrefsTarget {
    if (!outputOk) return { depth: "essentials", focus: "output-dir" };
    if (!toolsUnknown && !ffmpegOk) return { depth: "advanced", focus: "ffmpeg" };
    if (!toolsUnknown && !ytDlpOk) return { depth: "advanced", focus: "yt-dlp" };
    if (useLocal && (!whisperCliOk || !modelOk)) {
      return { depth: "engine", focus: "whisper-model" };
    }
    if (!useLocal && !useBrowser && !apiKeyOk) {
      return { depth: "engine", focus: "api-credentials" };
    }
    return { depth: "essentials" };
  }

  const rows: {
    id: string;
    label: string;
    ok: boolean;
    hint: string;
  }[] = [
    {
      id: "ffmpeg",
      label: t("row.ffmpeg.label"),
      ok: toolsUnknown ? false : ffmpegOk,
      hint: toolsUnknown
        ? t("row.ffmpeg.hint_checking")
        : ffmpegOk
          ? t("row.ffmpeg.hint_ok")
          : t("row.ffmpeg.hint_missing"),
    },
    {
      id: "ytdlp",
      label: t("row.ytdlp.label"),
      ok: toolsUnknown ? false : ytDlpOk,
      hint: toolsUnknown
        ? t("row.ytdlp.hint_checking")
        : ytDlpOk
          ? t("row.ytdlp.hint_ok")
          : t("row.ytdlp.hint_missing"),
    },
    {
      id: "output",
      label: t("row.output.label"),
      ok: outputOk,
      hint: !outputOk
        ? t("row.output.hint_missing")
        : outputIsDocuments
          ? t("row.output.hint_documents")
          : t("row.output.hint_custom"),
    },
  ];

  if (useLocal) {
    rows.push(
      {
        id: "whisper-cli",
        label: t("row.whisper_cli.label"),
        ok: toolsUnknown ? false : whisperCliOk,
        hint: toolsUnknown
          ? t("row.whisper_cli.hint_checking")
          : whisperCliOk
            ? t("row.whisper_cli.hint_ok")
            : t("row.whisper_cli.hint_missing"),
      },
      {
        id: "ggml-model",
        label: t("row.ggml.label"),
        ok: toolsUnknown ? false : modelOk,
        hint: toolsUnknown
          ? t("row.ggml.hint_checking")
          : modelOk
            ? t("row.ggml.hint_ok")
            : t("row.ggml.hint_missing"),
      },
    );
  } else if (useBrowser) {
    rows.push({
      id: "wasm-whisper",
      label: t("row.wasm_whisper.label"),
      ok: true,
      hint: t("row.wasm_whisper.hint"),
    });
  } else {
    rows.push({
      id: "api",
      label: t("row.api_key.label"),
      ok: apiKeyOk,
      hint: apiKeyOk ? t("row.api_key.hint_ok") : t("row.api_key.hint_missing"),
    });
  }

  const rowsList = (
    <ul className="readiness-list">
      {rows.map((row) => (
        <li key={row.id} className="readiness-row">
          <StatusDot ok={row.ok} />
          <div className="readiness-row-text">
            <span className="readiness-row-label">{row.label}</span>
            <span className="readiness-row-hint">{row.hint}</span>
          </div>
        </li>
      ))}
    </ul>
  );

  // Always present (sr-only) so automated checks and screen readers see status
  // regardless of whether the panel is collapsed.
  const statusSpans = (
    <>
      <span
        className={`sr-only deps ${
          toolsUnknown ? "deps-unknown" : ffmpegOk && ytDlpOk ? "deps-ok" : "deps-bad"
        }`}
        data-testid="deps-status"
      />
      <span className="sr-only" data-testid="ffmpeg-status">
        {t(`ready.tool_state.${toolsUnknown ? "unknown" : ffmpegOk ? "ok" : "missing"}`)}
      </span>
      <span className="sr-only" data-testid="ytdlp-status">
        {t(`ready.tool_state.${toolsUnknown ? "unknown" : ytDlpOk ? "ok" : "missing"}`)}
      </span>
    </>
  );

  const modeLabel = useLocal
    ? t("ready.mode.local", { defaultValue: "On this computer" })
    : useBrowser
      ? t("ready.mode.app", { defaultValue: "Inside the app" })
      : t("ready.mode.online", { defaultValue: "Online service" });

  /** The one thing to do now, in the order of `fixTarget`. */
  const step = !outputOk
    ? "output"
    : toolsUnknown
      ? null
      : !ffmpegOk
        ? "ffmpeg"
        : !ytDlpOk
          ? localOnly
            ? null
            : "ytdlp"
          : useLocal && (!whisperCliOk || !modelOk)
            ? "whisper"
            : !transcriptionReady
              ? "apiKey"
              : null;

  // Programs and models are downloaded in the section of components, not typed into a field.
  const downloads = step === "ffmpeg" || step === "ytdlp" || step === "whisper";
  const field = step === "output" ? "outputDir" : step === "apiKey" ? "apiKey" : null;
  const action = !onGoToField
    ? { label: t("open_settings_btn"), run: () => onOpenPreferences(fixTarget()) }
    : field
      ? { label: tSettings("screen.go_to_field"), run: () => onGoToField(field) }
      : {
          label: downloads ? tSettings("screen.go_to_components") : t("open_settings_btn"),
          run: () => onOpenPreferences(fixTarget()),
        };

  /** What the manager says about the step, in place of "get it". */
  const going = Object.entries(manager?.running ?? {})
    .filter(([, operation]) => operation === "download")
    .map(([key]) => {
      const [kind, id] = key.split(":");
      return kind === "model"
        ? tSettings("catalog.whisperModel.label")
        : tSettings(`components.name.${id as "yt-dlp" | "deno" | "ffmpeg"}`);
    });
  const failed = Object.values(manager?.problems ?? {});
  const state =
    !downloads
      ? null
      : going.length > 0
        ? t("simple.downloading", { names: going.join(", ") })
        : failed.length > 0
          ? t(
              failed.every((p) => p.previousWorks)
                ? "simple.download_failed_old"
                : "simple.download_failed",
            )
          : null;
  const technical = step === "ffmpeg" ? "ffmpeg" : step === "ytdlp" ? "yt-dlp" : null;

  if ((allOk && hideWhenReady) || (downloads && componentsShown)) {
    return (
      <div className="sr-only" data-testid="readiness-panel">
        {statusSpans}
      </div>
    );
  }

  // All set → one neutral line naming the way of transcription. The 5-row
  // checklist is onboarding reassurance; once everything's set it shouldn't eat
  // half the window. No "Ready": it read as the state of the open record.
  if (allOk) {
    return (
      <div
        className="readiness readiness-all-ok readiness-compact"
        data-testid="readiness-panel"
        role="status"
      >
        <span className="readiness-summary-detail">
          {t("ready.detail", {
            mode: modeLabel,
            defaultValue: `New batches use: ${modeLabel}`,
          })}
        </span>
        {statusSpans}
      </div>
    );
  }

  return (
    <section
      className="readiness setup-notice"
      aria-label={t("panel_aria")}
      data-testid="readiness-panel"
    >
      <div className="setup-notice-main">
        <span className="setup-notice-mark" aria-hidden>!</span>
        <div>
          <h2>{t(localOnly ? "simple.local_only_title" : "simple.title")}</h2>
          {step ? (
            <p className="setup-notice-step">
              {state ?? t(`simple.step.${step}`)}
              {!state && technical && !t(`simple.step.${step}`).includes(technical) ? (
                <>
                  {" "}
                  <small>{technical}</small>
                </>
              ) : null}
            </p>
          ) : null}
        </div>
        <button
          type="button"
          className="readiness-settings-btn link-button"
          data-testid="readiness-open-settings"
          onClick={action.run}
        >
          {action.label}
        </button>
      </div>
      <details className="setup-notice-details">
        <summary>{t("simple.details")}</summary>
        {/* Behind "details": the notice must not push the main action away. */}
        <p>{t(localOnly ? "simple.local_only_body" : "simple.body")}</p>
        {toolsUnknown ? (
          <p className="readiness-tools-unknown" data-testid="deps-unknown">
            {t("tools_unknown")}
          </p>
        ) : null}
        {rowsList}
        {!toolsUnknown && (!ffmpegOk || !ytDlpOk) ? (
          <p className="readiness-tool-hint" data-testid="readiness-tool-hint">
            <Trans i18nKey="tool_hint" t={t} components={{ strong: <strong /> }} />
          </p>
        ) : null}
      </details>
      {statusSpans}
    </section>
  );
}
