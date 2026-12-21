/** The tabs "Summary | Text" of an open record (card 212). Only the shell: what is in them is theirs. */
import { type KeyboardEvent, type ReactNode, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { RecordTab } from "../../lib/recordTabs";

const ORDER: RecordTab[] = ["summary", "text"];

type Props = {
  active: RecordTab;
  onPick: (tab: RecordTab) => void;
  /** Null while the tab is not the open one (a mounted-but-hidden panel is allowed). */
  summary: ReactNode;
  text: ReactNode;
};

export function RecordTabs({ active, onPick, summary, text }: Props) {
  const { t } = useTranslation("shell");
  const refs = useRef<Partial<Record<RecordTab, HTMLButtonElement | null>>>({});

  function onKey(event: KeyboardEvent<HTMLButtonElement>) {
    const at = ORDER.indexOf(active);
    const next =
      event.key === "ArrowRight"
        ? ORDER[(at + 1) % ORDER.length]
        : event.key === "ArrowLeft"
          ? ORDER[(at + ORDER.length - 1) % ORDER.length]
          : event.key === "Home"
            ? ORDER[0]
            : event.key === "End"
              ? ORDER[ORDER.length - 1]
              : null;
    if (!next) return;
    event.preventDefault();
    onPick(next);
    refs.current[next]?.focus();
  }

  return (
    <div className="record-tabs">
      <div role="tablist" aria-label={t("record.tabs.label")} className="record-tablist">
        {ORDER.map((name) => (
          <button
            key={name}
            ref={(el) => {
              refs.current[name] = el;
            }}
            type="button"
            role="tab"
            id={`record-tab-${name}`}
            aria-selected={active === name}
            aria-controls={`record-panel-${name}`}
            tabIndex={active === name ? 0 : -1}
            className="record-tab"
            onClick={() => onPick(name)}
            onKeyDown={onKey}
          >
            {t(`record.tabs.${name}`)}
          </button>
        ))}
      </div>
      {ORDER.map((name) => (
        <div
          key={name}
          role="tabpanel"
          id={`record-panel-${name}`}
          aria-labelledby={`record-tab-${name}`}
          hidden={active !== name}
        >
          {name === "summary" ? summary : text}
        </div>
      ))}
    </div>
  );
}
