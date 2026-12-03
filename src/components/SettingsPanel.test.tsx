import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SettingsPanel } from "./SettingsPanel";
import { defaultAppSettings } from "../types/settings";

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

vi.mock("../lib/invokeSafe", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/invokeSafe")>();
  return {
    ...actual,
    listWhisperModels: vi.fn().mockResolvedValue([
      { id: "base", fileName: "ggml-base.bin", sizeMib: 142 },
    ]),
    defaultWhisperModelsDir: vi.fn().mockResolvedValue("C:\\\\AppData\\\\models"),
  };
});

describe("SettingsPanel", () => {
  it("uses the yt-dlp node runtime name for the nodejs shortcut", async () => {
    const onChange = vi.fn();
    render(
      <SettingsPanel
        settings={defaultAppSettings}
        onChange={onChange}
        onSave={vi.fn()}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={vi.fn()}
        onLanguageChange={vi.fn()}
        saving={false}
        depth="advanced"
      />,
    );
    const { default: userEvent } = await import("@testing-library/user-event");
    await userEvent.setup().click(screen.getByRole("button", { name: "nodejs" }));
    expect(onChange).toHaveBeenCalledWith({
      ...defaultAppSettings,
      ytDlpJsRuntimes: "node",
    });
  });

  it("shows OS credential store API key hint", async () => {
    render(
      <SettingsPanel
        settings={defaultAppSettings}
        onChange={vi.fn()}
        onSave={vi.fn()}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={vi.fn()}
        onLanguageChange={vi.fn()}
        saving={false}
      />,
    );
    await waitFor(() => {
      expect(screen.getByTestId("cloud-credential-store-hint")).toBeVisible();
    });
  });

  it("language switcher updates the unsaved settings draft", async () => {
    const onChange = vi.fn();
    render(
      <SettingsPanel
        settings={defaultAppSettings}
        onChange={onChange}
        onSave={vi.fn()}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={vi.fn()}
        onLanguageChange={vi.fn()}
        saving={false}
      />,
    );
    const select = screen.getByTestId("settings-language-switcher") as HTMLSelectElement;
    expect(select.value).toBe("auto");
    const { default: userEvent } = await import("@testing-library/user-event");
    const user = userEvent.setup();
    await user.selectOptions(select, "uk");
    expect(onChange).toHaveBeenCalledWith({
      ...defaultAppSettings,
      uiLanguage: "uk",
    });
  });

  it("toggling subtitles fast-path reveals priority langs and keep-srt", async () => {
    const onChange = vi.fn();
    render(
      <SettingsPanel
        settings={{ ...defaultAppSettings, useSubtitlesWhenAvailable: false }}
        onChange={onChange}
        onSave={vi.fn()}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={vi.fn()}
        onLanguageChange={vi.fn()}
        saving={false}
      />,
    );
    expect(screen.queryByTestId("subtitle-priority-langs")).toBeNull();

    render(
      <SettingsPanel
        settings={{ ...defaultAppSettings, useSubtitlesWhenAvailable: true }}
        onChange={onChange}
        onSave={vi.fn()}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={vi.fn()}
        onLanguageChange={vi.fn()}
        saving={false}
      />,
    );
    const langInput = screen.getByTestId("subtitle-priority-langs") as HTMLInputElement;
    expect(langInput.value).toBe("uk, ru, en");
  });

  it("reflects and enables WebVTT export", async () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <SettingsPanel
        settings={{ ...defaultAppSettings, exportWebVtt: true }}
        onChange={onChange}
        onSave={vi.fn()}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={vi.fn()}
        onLanguageChange={vi.fn()}
        saving={false}
      />,
    );

    const checkbox = screen.getByRole("checkbox", {
      name: "Export timed transcript as WebVTT",
    });
    expect(checkbox).toBeChecked();

    rerender(
      <SettingsPanel
        settings={{ ...defaultAppSettings, exportWebVtt: false }}
        onChange={onChange}
        onSave={vi.fn()}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={vi.fn()}
        onLanguageChange={vi.fn()}
        saving={false}
      />,
    );
    expect(checkbox).not.toBeChecked();

    const { default: userEvent } = await import("@testing-library/user-event");
    await userEvent.setup().click(checkbox);

    expect(onChange).toHaveBeenCalledWith({
      ...defaultAppSettings,
      exportWebVtt: true,
    });
  });

  it("Engine depth hides cloud credentials when mode is local", () => {
    render(
      <SettingsPanel
        settings={{ ...defaultAppSettings, transcriptionMode: "localWhisper" }}
        onChange={vi.fn()}
        onSave={vi.fn()}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={vi.fn()}
        onLanguageChange={vi.fn()}
        saving={false}
        depth="engine"
      />,
    );
    expect(screen.getByTestId("local-whisper-block")).toBeInTheDocument();
    expect(
      screen.queryByTestId("cloud-credential-store-hint"),
    ).not.toBeInTheDocument();
  });

  it("disables speaker labels when WebVTT export is off", () => {
    const onChange = vi.fn();
    render(
      <SettingsPanel
        settings={{
          ...defaultAppSettings,
          exportWebVtt: false,
          labelSpeakers: true,
        }}
        onChange={onChange}
        onSave={vi.fn()}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={vi.fn()}
        onLanguageChange={vi.fn()}
        saving={false}
        depth="advanced"
      />,
    );

    const checkbox = screen.getByRole("checkbox", {
      name: "Label speakers (Person 1 / Person 2)",
    });
    expect(checkbox).toBeChecked();
    expect(checkbox).toBeDisabled();
  });

  it("toggles speaker labels when WebVTT export is on", async () => {
    const onChange = vi.fn();
    render(
      <SettingsPanel
        settings={{ ...defaultAppSettings, exportWebVtt: true, language: "en" }}
        onChange={onChange}
        onSave={vi.fn()}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={vi.fn()}
        onLanguageChange={vi.fn()}
        saving={false}
        depth="advanced"
      />,
    );

    const checkbox = screen.getByRole("checkbox", {
      name: "Label speakers (Person 1 / Person 2)",
    });
    expect(checkbox).not.toBeDisabled();

    const { default: userEvent } = await import("@testing-library/user-event");
    await userEvent.setup().click(checkbox);

    expect(onChange).toHaveBeenCalledWith({
      ...defaultAppSettings,
      exportWebVtt: true,
      language: "en",
      labelSpeakers: true,
    });
  });
});
