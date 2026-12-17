/**
 * Online recognition after OpenAI turns off `whisper-1` (card 162, ADR 0012):
 * the notice with its button, and the ready choice of the service.
 */
import { useId } from "react";
import { useTranslation } from "react-i18next";
import type { FieldSaves } from "../../lib/fieldSaves";
import {
  CLOUD_FIELD,
  CLOUD_PRESETS,
  GROQ,
  presetChange,
  presetOf,
  usesRetiringOpenAiModel,
} from "../../lib/cloudService";
import type { AppSettings } from "../../types/settings";
import { SaveState, SettingBox } from "./SettingField";

/**
 * The saved settings go through a model OpenAI turns off. The text says what
 * happens and the button moves to Groq; nothing is changed before it is pressed.
 */
export function CloudModelNotice({
  settings,
  onSwitch,
}: {
  settings: AppSettings;
  onSwitch?: () => void;
}) {
  const { t } = useTranslation("settings");
  if (!usesRetiringOpenAiModel(settings)) return null;
  return (
    <div className="setting-note-row" data-testid="cloud-retiring-notice">
      <p className="setting-note setting-note--warn" role="note">
        {t("cloud.retiring_notice")}
      </p>
      {onSwitch ? (
        <button type="button" onClick={onSwitch}>
          {t("cloud.switch_groq")}
        </button>
      ) : null}
    </div>
  );
}

/** The ready choice of the online service, with the notice, above its address. */
export function CloudServiceField({
  settings,
  saves,
}: {
  settings: AppSettings;
  saves: FieldSaves;
}) {
  const { t } = useTranslation("settings");
  const selectId = useId();
  const hintId = useId();
  const draft = saves.drafts[CLOUD_FIELD] as string | undefined;
  const chosen = draft ?? presetOf(settings);
  const choose = (id: string) => {
    const preset = CLOUD_PRESETS.find((p) => p.id === id);
    if (!preset) return;
    void saves.save(CLOUD_FIELD, id, (fresh) => presetChange(fresh, preset));
  };
  return (
    <SettingBox name={CLOUD_FIELD}>
      <label className="setting-label" htmlFor={selectId}>
        {t("cloud.preset_label")}
      </label>
      <select
        id={selectId}
        aria-describedby={hintId}
        value={chosen}
        onChange={(e) => choose(e.target.value)}
      >
        {CLOUD_PRESETS.map((p) => (
          <option key={p.id} value={p.id}>
            {t(`cloud.preset_${p.id}`)}
          </option>
        ))}
        {chosen === "custom" ? (
          <option value="custom" disabled>
            {t("cloud.preset_custom")}
          </option>
        ) : null}
      </select>
      <div className="setting-notes">
        <CloudModelNotice settings={settings} onSwitch={() => choose(GROQ.id)} />
      </div>
      <SaveState
        name={t("cloud.preset_label")}
        status={saves.status[CLOUD_FIELD]}
        unsaved={draft !== undefined}
        onRetry={() => draft !== undefined && choose(draft)}
      />
      <p className="hint" id={hintId}>
        {t("cloud.preset_hint")}
      </p>
    </SettingBox>
  );
}
