/**
 * Card 81: the "YouTube sign-in" block. Nothing of a browser is looked at before
 * the user turns it on, every answer of the check is said in words, and moving to
 * Firefox is a press that changes the cookie fields only.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import i18n from "../i18n";
import en from "../locales/en/common.json";
import ru from "../locales/ru/common.json";
import uk from "../locales/uk/common.json";
import { defaultAppSettings, type AppSettings } from "../types/settings";
import { SettingsPanel } from "./SettingsPanel";
import { SignInTrouble, YouTubeSignIn, type SignInFields } from "./YouTubeSignIn";

type Call = { cmd: string; args: Record<string, unknown> };

let calls: Call[] = [];
let discovery: () => unknown;
let check: () => unknown;

const asked = (cmd: string) => calls.filter((c) => c.cmd === cmd);
const signInCalls = () => calls.filter((c) => /browser_profiles|youtube_signin/.test(c.cmd));

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 10));
  });
}

const OFF: SignInFields = { cookiesFromBrowser: "none", cookiesProfile: null };
const FIREFOX: SignInFields = { cookiesFromBrowser: "firefox", cookiesProfile: null };
const CHROME: SignInFields = { cookiesFromBrowser: "chrome", cookiesProfile: null };

let changed = vi.fn();
let usedFirefox = vi.fn();

function Harness({ initial }: { initial: SignInFields }) {
  const [fields, setFields] = useState(initial);
  return (
    <YouTubeSignIn
      settings={fields}
      onChange={(next) => {
        changed(next);
        setFields(next);
      }}
      onUseFirefox={(next) => {
        usedFirefox(next);
        setFields(next);
      }}
    />
  );
}

async function open(initial: SignInFields = OFF) {
  const view = render(<Harness initial={initial} />);
  await settle();
  return view;
}

const toggle = () => screen.getByRole("checkbox", { name: en.youtube_signin.toggle });
const browserSelect = () =>
  screen.getByLabelText(en.youtube_signin.browser) as HTMLSelectElement;
const checkButton = () => screen.getByRole("button", { name: en.youtube_signin.check });
const useFirefoxButton = (words = en) =>
  screen.queryByRole("button", { name: words.youtube_signin.use_firefox });

beforeEach(async () => {
  calls = [];
  changed = vi.fn();
  usedFirefox = vi.fn();
  discovery = () => ({ found: true, profiles: [{ id: "ab12.blog", name: "blog" }] });
  check = () => "ok";
  mockWindows("main");
  mockIPC((cmd, args) => {
    calls.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
    if (cmd === "detect_browser_profiles") return discovery();
    if (cmd === "check_youtube_signin") return check();
    return null;
  });
  await i18n.changeLanguage("en");
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  await i18n.changeLanguage("en");
});

describe("before the user turns it on", () => {
  it("asks nothing about any browser", async () => {
    await open();

    expect(toggle()).not.toBeChecked();
    expect(screen.queryByLabelText(en.youtube_signin.browser)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: en.youtube_signin.check })).toBeNull();
    expect(signInCalls()).toEqual([]);
  });

  it("treats a saved 'auto' as off", async () => {
    await open({ cookiesFromBrowser: "auto", cookiesProfile: null });

    expect(toggle()).not.toBeChecked();
    expect(signInCalls()).toEqual([]);
  });

  it("says what is read and why a separate account", async () => {
    await open();

    expect(screen.getByText(en.youtube_signin.reads)).toBeInTheDocument();
    expect(screen.getByText(en.youtube_signin.separate_account)).toBeInTheDocument();
  });
});

describe("turned on", () => {
  it("starts with Firefox, looks for it and does not check by itself", async () => {
    await open();
    fireEvent.click(toggle());
    await settle();

    expect(changed).toHaveBeenLastCalledWith(FIREFOX);
    expect(browserSelect().value).toBe("firefox");
    expect(browserSelect().options[0].value).toBe("firefox");
    expect([...browserSelect().options].map((o) => o.value)).not.toContain("auto");
    expect(asked("detect_browser_profiles").map((c) => c.args)).toEqual([{ browser: "firefox" }]);
    expect(asked("check_youtube_signin")).toEqual([]);
    expect(screen.getByText(en.youtube_signin.close_firefox)).toBeInTheDocument();
    expect(screen.getByTestId("signin-found")).toHaveTextContent("Firefox");
  });

  it("offers the profiles the browser lists", async () => {
    await open(FIREFOX);
    const profile = screen.getByLabelText(en.youtube_signin.profile) as HTMLSelectElement;
    expect(profile.value).toBe("");

    fireEvent.change(profile, { target: { value: "ab12.blog" } });

    expect(changed).toHaveBeenLastCalledWith({ ...FIREFOX, cookiesProfile: "ab12.blog" });
  });

  it("keeps showing a saved profile that is no longer listed", async () => {
    await open({ ...FIREFOX, cookiesProfile: "gone" });

    const profile = screen.getByLabelText(en.youtube_signin.profile) as HTMLSelectElement;
    expect(profile.value).toBe("gone");
  });

  it("says when the browser is not found", async () => {
    discovery = () => ({ found: false, profiles: [] });
    await open(FIREFOX);

    expect(screen.getByTestId("signin-found")).toHaveTextContent(
      en.youtube_signin.not_found.replace("{{browser}}", "Firefox"),
    );
  });

  it("drops the profile with the browser, and turns off to 'none'", async () => {
    await open({ ...FIREFOX, cookiesProfile: "ab12.blog" });
    fireEvent.change(browserSelect(), { target: { value: "chrome" } });
    await settle();

    expect(changed).toHaveBeenLastCalledWith(CHROME);
    expect(asked("detect_browser_profiles").map((c) => c.args)).toEqual([
      { browser: "firefox" },
      { browser: "chrome" },
    ]);

    fireEvent.click(toggle());
    expect(changed).toHaveBeenLastCalledWith(OFF);
  });
});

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

describe("the check", () => {
  it("is asked about the chosen browser and profile", async () => {
    await open({ ...FIREFOX, cookiesProfile: "ab12.blog" });
    fireEvent.click(checkButton());
    await settle();

    expect(asked("check_youtube_signin").map((c) => c.args)).toEqual([
      { browser: "firefox", profile: "ab12.blog" },
    ]);
  });

  it.each(
    [
      ["en", en],
      ["ru", ru],
      ["uk", uk],
    ].flatMap(([language, words]) => CODES.map((code) => [language, code, words] as const)),
  )("says in %s what '%s' means and what to do", async (language, code, words) => {
    const said = (words as typeof en).youtube_signin;
    await i18n.changeLanguage(language as string);
    check = () => code;
    await open(CHROME);
    fireEvent.click(screen.getByRole("button", { name: said.check }));
    await settle();

    const { what, todo } = said.result[code as (typeof CODES)[number]];
    expect(what).toBeTruthy();
    expect(todo).toBeTruthy();
    if (language !== "en") expect(what).not.toBe(en.youtube_signin.result[code as "ok"].what);
    expect(screen.getByTestId("signin-result")).toHaveTextContent(what);
    expect(screen.getByTestId("signin-result")).toHaveTextContent(todo);
  });

  it("takes an answer it does not know as 'unknown'", async () => {
    check = () => "somethingNew";
    await open(FIREFOX);
    fireEvent.click(checkButton());
    await settle();

    expect(screen.getByTestId("signin-result")).toHaveTextContent(
      en.youtube_signin.result.unknown.what,
    );
  });

  it("keeps the raw text of a failure closed until it is opened", async () => {
    check = () => {
      throw "yt-dlp not found (needed for URLs)";
    };
    await open(FIREFOX);
    fireEvent.click(checkButton());
    await settle();

    const result = screen.getByTestId("signin-result");
    expect(result).toHaveTextContent(en.youtube_signin.result.failed.what);
    const raw = screen.getByText("yt-dlp not found (needed for URLs)");
    expect(raw.closest("details")).not.toBeNull();
    expect(raw.closest("details")).not.toHaveAttribute("open");
  });

  it("can be cancelled, and a late answer is not shown", async () => {
    let answer: (value: string) => void = () => {};
    check = () => new Promise<string>((resolve) => (answer = resolve));
    await open(FIREFOX);
    fireEvent.click(checkButton());
    await settle();

    expect(screen.getByText(en.youtube_signin.checking)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: en.youtube_signin.check })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: en.youtube_signin.cancel }));
    await act(async () => answer("ok"));
    await settle();

    expect(asked("cancel_youtube_signin_check")).toHaveLength(1);
    expect(screen.queryByTestId("signin-result")).not.toBeInTheDocument();
    expect(checkButton()).toBeInTheDocument();
  });

  it("is cancelled when the browser changes or the block is closed", async () => {
    check = () => new Promise(() => {});
    const view = await open(FIREFOX);
    fireEvent.click(checkButton());
    await settle();
    fireEvent.change(browserSelect(), { target: { value: "edge" } });
    await settle();

    expect(asked("cancel_youtube_signin_check")).toHaveLength(1);
    expect(screen.queryByText(en.youtube_signin.checking)).not.toBeInTheDocument();

    fireEvent.click(checkButton());
    await settle();
    view.unmount();
    await settle();
    expect(asked("cancel_youtube_signin_check")).toHaveLength(2);
  });

  it("forgets the answer given about another browser", async () => {
    await open(FIREFOX);
    fireEvent.click(checkButton());
    await settle();
    fireEvent.change(browserSelect(), { target: { value: "edge" } });
    await settle();

    expect(screen.queryByTestId("signin-result")).not.toBeInTheDocument();
  });
});

describe("'Use Firefox'", () => {
  it.each(["rateLimited", "botCheck"] as const)(
    "after %s changes the cookie fields only and repeats nothing",
    (reason) => {
      const trouble = (settings: SignInFields) => (
        <SignInTrouble reason={reason} settings={settings} onUseFirefox={usedFirefox} />
      );
      const view = render(trouble(OFF));
      expect(screen.getByText(en.youtube_signin.result[reason].what)).toBeInTheDocument();
      expect(screen.getByText(en.youtube_signin.separate_account)).toBeInTheDocument();
      expect(usedFirefox).not.toHaveBeenCalled();

      fireEvent.click(useFirefoxButton()!);

      expect(usedFirefox.mock.calls).toEqual([[FIREFOX]]);
      expect(calls).toEqual([]);
      // The parent shows what it was told to save.
      view.rerender(trouble(FIREFOX));
      expect(screen.getByText(en.youtube_signin.firefox_chosen)).toBeInTheDocument();
      expect(useFirefoxButton()).toBeNull();
    },
  );

  it("is not offered when Firefox is already chosen", () => {
    render(<SignInTrouble reason="botCheck" settings={FIREFOX} onUseFirefox={usedFirefox} />);

    expect(useFirefoxButton()).toBeNull();
  });

  it("inside the block neither saves the draft nor checks again", async () => {
    check = () => "botCheck";
    await open(CHROME);
    fireEvent.click(checkButton());
    await settle();
    fireEvent.click(useFirefoxButton()!);
    await settle();

    expect(usedFirefox.mock.calls).toEqual([[FIREFOX]]);
    expect(changed).not.toHaveBeenCalled();
    expect(asked("check_youtube_signin")).toHaveLength(1);
    expect(browserSelect().value).toBe("firefox");
    expect(screen.getByText(en.youtube_signin.firefox_chosen)).toBeInTheDocument();
  });
});

describe("in the settings of today", () => {
  const settings: AppSettings = {
    ...defaultAppSettings,
    outputDir: "C:\\Out",
    cookiesFromBrowser: "chrome",
  };

  it("saves nothing but the cookie fields for 'Use Firefox'", async () => {
    check = () => "rateLimited";
    const onChange = vi.fn();
    const onPersistChange = vi.fn().mockResolvedValue(undefined);
    render(
      <SettingsPanel
        settings={settings}
        onChange={onChange}
        onSave={() => {}}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={onPersistChange}
        onChangeAfterWait={() => {}}
        onLanguageChange={() => {}}
        saving={false}
      />,
    );
    await settle();
    fireEvent.click(checkButton());
    await settle();
    fireEvent.click(useFirefoxButton()!);
    await settle();

    expect(onChange).not.toHaveBeenCalled();
    expect(onPersistChange).toHaveBeenCalledTimes(1);
    const fresh: AppSettings = { ...settings, outputDir: "D:\\Later", cookiesProfile: "old" };
    const change = onPersistChange.mock.calls[0][0] as (s: AppSettings) => AppSettings;
    expect(change(fresh)).toEqual({ ...fresh, ...FIREFOX });
  });
});
