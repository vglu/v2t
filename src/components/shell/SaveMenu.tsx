/**
 * "What to save" of the add screen (card 206): one menu in place of four
 * plaques. It reads and writes the same object as Settings (`resultPreferences`).
 * The list opens in the flow of the page, so a pinned foot never covers it.
 */
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SaveChoice } from "../../lib/resultPreferences";

export type SaveSwitch = "vtt" | "video" | "audio" | "info";

const SWITCHES: readonly SaveSwitch[] = ["vtt", "video", "audio", "info"];

export function SaveMenu({
  choice,
  disabled,
  onToggle,
}: {
  choice: SaveChoice;
  disabled: boolean;
  onToggle: (id: SaveSwitch) => void;
}) {
  const { t } = useTranslation("queue");
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);

  // The pinned foot lies over the end of the page: bring the list to the middle of the view.
  useEffect(() => {
    if (open) list.current?.scrollIntoView?.({ block: "center" });
  }, [open]);

  // A press anywhere else closes the list.
  useEffect(() => {
    if (!open) return;
    const away = (event: PointerEvent) => {
      if (!box.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [open]);

  return (
    <div
      className="save-menu"
      ref={box}
      onKeyDown={(event) => {
        if (!open || event.key !== "Escape") return;
        event.stopPropagation();
        setOpen(false);
        button.current?.focus();
      }}
    >
      <button
        ref={button}
        type="button"
        aria-expanded={open}
        aria-controls="save-menu-list"
        onClick={() => setOpen(!open)}
      >
        {t("profile.save_menu")}
        <span aria-hidden="true"> ▾</span>
      </button>
      {open ? (
        <div ref={list} className="save-menu-list" id="save-menu-list" role="group" aria-label={t("profile.save_menu")}>
          <label>
            <input type="checkbox" checked disabled readOnly />
            <span>{t("profile.save_txt")}</span>
          </label>
          {SWITCHES.map((id) => (
            <label key={id} title={t(`profile.chip_${id}`)}>
              <input
                type="checkbox"
                checked={choice[id]}
                disabled={disabled}
                data-testid={`output-chip-${id}`}
                onChange={() => onToggle(id)}
              />
              <span>{t(`format.${id}`)}</span>
            </label>
          ))}
        </div>
      ) : null}
    </div>
  );
}
