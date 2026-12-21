import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { HELP_SECTIONS, type HelpBlock, type HelpSectionId } from "../lib/helpContent";
import { SETTINGS_CATALOG } from "../lib/settingsCatalog";
import type { SettingKey } from "../lib/settingsFocus";
import { LogSettings } from "./shell/LogSettings";

type Props = {
  open: boolean;
  onClose: () => void;
  onOpenPreferences?: () => void;
  /** Shows one field of the settings screen. */
  onOpenSetting?: (key: SettingKey) => void;
  /** The lines of the log, for Diagnostics. */
  logLines?: () => string[];
};

/** Keys of the help are data (`helpContent`), so they are not literals here. */
type Words = (key: string, values?: Record<string, string>) => string;

const FOCUSABLE = "a[href], button:not([disabled])";

export function HelpSheet({
  open,
  onClose,
  onOpenPreferences,
  onOpenSetting,
  logLines,
}: Props) {
  const { t: help } = useTranslation("help");
  const { t: all } = useTranslation(["settings", "shell"]);
  const t = help as unknown as Words;
  const other = all as unknown as Words;
  const [current, setCurrent] = useState<HelpSectionId>("text");
  const dialog = useRef<HTMLDivElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const close = useRef(onClose);
  close.current = onClose;

  useEffect(() => {
    if (!open) return;
    setCurrent("text");
    const opener = document.activeElement as HTMLElement | null;
    closeButton.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        close.current();
        return;
      }
      if (e.key !== "Tab") return;
      // The keyboard stays inside the window.
      const stops = dialog.current?.querySelectorAll<HTMLElement>(FOCUSABLE);
      if (!stops?.length) return;
      const edge = e.shiftKey ? stops[0] : stops[stops.length - 1];
      if (document.activeElement === edge) {
        e.preventDefault();
        (e.shiftKey ? stops[stops.length - 1] : stops[0]).focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      opener?.focus();
    };
  }, [open]);

  if (!open) return null;

  function goTo(id: HelpSectionId) {
    setCurrent(id);
    const heading = document.getElementById(`help-${id}-title`);
    heading?.scrollIntoView?.({ block: "start" });
    heading?.focus({ preventScroll: true });
  }

  /** Leave the help, then do what was asked. */
  const leave = (then: () => void) => () => {
    onClose();
    then();
  };

  function block(item: HelpBlock, at: number) {
    if ("p" in item) return <p key={at}>{t(item.p)}</p>;
    if ("h" in item) return <h4 key={at}>{t(item.h)}</h4>;
    if ("list" in item) {
      const List = item.ordered ? "ol" : "ul";
      return (
        <List key={at} className={item.ordered ? "help-steps" : "help-list"}>
          {item.list.map((key) => (
            <li key={key}>{t(key)}</li>
          ))}
        </List>
      );
    }
    if ("error" in item) {
      return (
        <h5 key={at}>
          {other(`shell:errors.${item.error}.what`, { service: t("guide.trouble.service") })}
        </h5>
      );
    }
    if ("to" in item) {
      return (
        <p key={at}>
          <a
            href={`#help-${item.to}`}
            className="help-jump"
            onClick={(e) => {
              e.preventDefault();
              goTo(item.to);
            }}
          >
            {t(item.label)}
          </a>
        </p>
      );
    }
    if (!onOpenSetting) return null;
    return (
      <div key={at} className="help-links">
        {item.links.map((key) => (
          <button
            key={key}
            type="button"
            className="ghost"
            data-help-setting={key}
            onClick={leave(() => onOpenSetting(key))}
          >
            {t("open_in_settings", { name: other(`settings:${SETTINGS_CATALOG[key].labelKey}`) })}
          </button>
        ))}
      </div>
    );
  }

  return (
    <div
      className="preferences-backdrop help-backdrop"
      data-testid="help-sheet"
      role="presentation"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={dialog}
        className="preferences-modal help-modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby="help-title"
      >
        <div className="preferences-modal-top">
          <div className="preferences-modal-head">
            <div>
              <span className="preferences-eyebrow">{t("eyebrow")}</span>
              <h2 id="help-title">{t("title")}</h2>
              <p>{t("lead")}</p>
            </div>
            <button
              ref={closeButton}
              type="button"
              className="ghost preferences-close"
              data-testid="help-close"
              aria-label={t("close_aria")}
              onClick={onClose}
            >
              {t("close")}
            </button>
          </div>
          <div className="help-actions" role="group">
            {onOpenPreferences ? (
              <button
                type="button"
                className="ghost"
                data-testid="help-open-preferences"
                onClick={leave(onOpenPreferences)}
              >
                {t("open_preferences")}
              </button>
            ) : null}
          </div>
        </div>

        <div className="preferences-layout">
          <nav className="preferences-depth-nav help-toc" aria-label={t("nav_aria")}>
            {HELP_SECTIONS.map(({ id, nav }) => (
              <a
                key={id}
                href={`#help-${id}`}
                className={
                  current === id
                    ? "help-toc-link help-toc-link--active"
                    : "help-toc-link"
                }
                aria-current={current === id ? "location" : undefined}
                data-testid={`help-nav-${id}`}
                onClick={(e) => {
                  e.preventDefault();
                  goTo(id);
                }}
              >
                {t(nav)}
              </a>
            ))}
          </nav>

          <div className="preferences-modal-body help-body">
            {HELP_SECTIONS.map(({ id, title, blocks }) => (
              <section
                key={id}
                id={`help-${id}`}
                className="help-article"
                aria-labelledby={`help-${id}-title`}
              >
                <h3 id={`help-${id}-title`} tabIndex={-1}>
                  {t(title)}
                </h3>
                {blocks.map(block)}
              </section>
            ))}
            {logLines ? (
              <div className="help-article" id="help-diagnostics">
                <LogSettings lines={logLines} testId="help-diagnostics-log" showText />
              </div>
            ) : null}
          </div>
        </div>
      </div>
    </div>
  );
}
