// Card 46, part A: the list of hosts a webhook may go to is edited in the REST section.
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SettingsPanel } from "./SettingsPanel";
import { defaultAppSettings, type AppSettings } from "../types/settings";

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

describe("SettingsPanel — webhook allowed hosts", () => {
  it("shows the list and keeps what is typed, one host per line", () => {
    const onChange = vi.fn();
    const apiServer = {
      enabled: true,
      port: 8788,
      bearerToken: "t",
      webhookAllowedHosts: ["hooks.example.com"],
    };
    const settings: AppSettings = { ...defaultAppSettings, apiServer };
    render(
      <SettingsPanel
        settings={settings}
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

    const field = screen.getByTestId("api-server-webhook-hosts") as HTMLTextAreaElement;
    expect(field.value).toBe("hooks.example.com");
    fireEvent.change(field, { target: { value: "hooks.example.com\n" } });

    expect(onChange).toHaveBeenLastCalledWith({
      ...settings,
      apiServer: { ...apiServer, webhookAllowedHosts: ["hooks.example.com", ""] },
    });
  });
});
