/** The screen of components, opened from the left column (card 215). */
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { ComponentsSection, type ComponentsProps } from "./ComponentsSection";
import type { SettingKey } from "../../lib/settingsFocus";
import type { AppSettings } from "../../types/settings";

type Props = {
  settings: AppSettings;
  components: ComponentsProps;
  onBack: () => void;
  /** A field of the settings that a row points to (a path of one's own, the language). */
  onGo: (key: SettingKey) => void;
  onChooseModel: (id: string) => void;
};

export function ComponentsScreen({ settings, components, onBack, onGo, onChooseModel }: Props) {
  const { t } = useTranslation("settings");
  const { t: tShell } = useTranslation("shell");
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    heading.current?.focus();
  }, []);
  return (
    <div
      className="settings-screen components-screen"
      data-testid="components-screen"
      onKeyDown={(event) => {
        // A key that something inside already handled (a menu, a question) is not a way back.
        if (event.key === "Escape" && !event.defaultPrevented) onBack();
      }}
    >
      <header className="settings-head" data-testid="components-head">
        <button type="button" data-testid="components-back" onClick={onBack}>
          <span aria-hidden="true">← </span>
          {t("screen.back")}
        </button>
        <h2 ref={heading} tabIndex={-1}>
          {tShell("frame.components")}
        </h2>
      </header>
      <ComponentsSection {...components} settings={settings} onGo={onGo} onChooseModel={onChooseModel} />
    </div>
  );
}
