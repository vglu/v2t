// Live check of the built app (card 63): the real window, isolated data, WebView2 over CDP.
// Not part of `npm test`, `npm run build` or `npx playwright test`. Run: npm run check:live
// Needs a build that opens the WebView2 debug port (the env var WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
// does not reach this app: Tauri sets the browser arguments itself, see the report of card 63):
//   npx tauri build --debug --no-bundle --config e2e-live/tauri.live.conf.json
// The port is the one in that file (9223; 9222 is often taken by someone's Chrome).
// V2T_EXE=<path to the exe> overrides the exe.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { chromium } from "@playwright/test";

const PORT = Number(
  /remote-debugging-port=(\d+)/.exec(fs.readFileSync(path.join(import.meta.dirname, "tauri.live.conf.json"), "utf8"))?.[1],
);
const root = path.resolve(import.meta.dirname, "..");
const exe = process.env.V2T_EXE ?? path.join(root, "src-tauri", "target", "debug", "v2t.exe");
const stamp = new Date().toISOString().replace(/[:.]/g, "-");
const iso = path.join(root, ".scratch", "live-run", stamp);
// A profile with the standard layout: Windows expands the known folders (AppData, Documents)
// from %USERPROFILE%, so a bare folder gives "app data folder is unknown".
const home = path.join(iso, "home");
const dirs = {
  home,
  appdata: path.join(home, "AppData", "Roaming"),
  local: path.join(home, "AppData", "Local"),
  temp: path.join(home, "AppData", "Local", "Temp"),
};
fs.mkdirSync(path.join(home, "Documents"), { recursive: true });
const report = { steps: [], consoleErrors: [], pageErrors: [], violations: [], requests: [], blocked: [] };
const step = (name, ok, detail = "") => {
  report.steps.push({ name, ok, detail });
  console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail ? "  — " + detail : ""}`);
};

const portBusy = () =>
  new Promise((resolve) => {
    const s = net.connect(PORT, "127.0.0.1");
    s.on("connect", () => (s.destroy(), resolve(true)));
    s.on("error", () => resolve(false));
  });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

if (!fs.existsSync(exe)) {
  console.error(`NOT CHECKED: no executable at ${exe}. Build it first.`);
  process.exit(2);
}
if (await portBusy()) {
  console.error(`NOT CHECKED: port ${PORT} is already in use by another process.`);
  process.exit(2);
}
for (const d of Object.values(dirs)) fs.mkdirSync(d, { recursive: true });

const child = spawn(exe, [], {
  env: {
    ...process.env,
    APPDATA: dirs.appdata,
    LOCALAPPDATA: dirs.local,
    TEMP: dirs.temp,
    TMP: dirs.temp,
    USERPROFILE: dirs.home,
    HOME: dirs.home,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`,
  },
  stdio: ["ignore", fs.openSync(path.join(iso, "app.out.log"), "w"), fs.openSync(path.join(iso, "app.err.log"), "w")],
});
child.on("exit", (code, signal) => console.log(`app process exited: code=${code} signal=${signal}`));
child.on("error", (e) => console.log(`app process error: ${e}`));
const stopApp = () => {
  if (child.pid) spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore" });
};
let failed = false;
let screenConsole;
let screenPageErrors;
try {
  let up = false;
  for (let i = 0; i < 60 && !up; i++) {
    await sleep(1000);
    try {
      up = (await fetch(`http://127.0.0.1:${PORT}/json/version`)).ok;
    } catch {
      /* not yet */
    }
  }
  step("WebView2 debug port answers", up, `app alive=${child.exitCode === null}`);
  if (!up) {
    const list = (d, depth) => {
      if (depth > 4 || !fs.existsSync(d)) return [];
      return fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => {
        const p = path.join(d, e.name);
        return e.isDirectory() ? [p + "/", ...list(p, depth + 1)] : [p];
      });
    };
    console.log("created under the isolated profile:\n" + list(home, 0).map((p) => "  " + path.relative(home, p)).join("\n"));
    throw new Error("no CDP");
  }

  const browser = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`);
  const context = browser.contexts()[0];
  let page = context.pages()[0];
  const appPage = () => context.pages().find((p) => /^https?:\/\/tauri\.localhost/.test(p.url()));
  for (let i = 0; i < 60 && !appPage(); i++) await sleep(500);
  page = appPage() ?? page;
  step("page found", !!page, page?.url());

  await context.addInitScript(() => {
    window.__csp = [];
    document.addEventListener("securitypolicyviolation", (e) =>
      window.__csp.push({ directive: e.violatedDirective, blocked: e.blockedURI, source: e.sourceFile }),
    );
  });
  page.on("console", (m) => {
    if (m.type() === "error") report.consoleErrors.push(m.text());
  });
  page.on("pageerror", (e) => report.pageErrors.push(String(e)));
  page.on("request", (r) => report.requests.push(r.url()));
  const local = /^(http:\/\/(tauri|ipc|asset)\.localhost|tauri:|ipc:|asset:|data:|blob:|about:|http:\/\/127\.0\.0\.1:\d+\/json)/;
  await context.route("**/*", (route) => {
    const url = route.request().url();
    if (local.test(url)) return route.continue();
    report.blocked.push(url);
    return route.abort();
  });
  await page.reload();
  const invoke = (cmd, args) =>
    page.evaluate(
      async ([c, a]) => {
        try {
          return { ok: true, value: await window.__TAURI_INTERNALS__.invoke(c, a) };
        } catch (e) {
          return { ok: false, error: typeof e === "string" ? e : String(e?.message ?? e) };
        }
      },
      [cmd, args],
    );
  const tid = (id) => page.getByTestId(id);

  // 1. Main screen and IPC
  await tid("drop-zone").waitFor({ timeout: 30000 });
  step("main screen: drop zone is shown", true);
  const q = await invoke("load_ui_queue_state");
  step("IPC: queue list loads", q.ok, q.ok ? `items=${q.value.items?.length}` : q.error);
  const header = await page.evaluate(async () => (await fetch(location.href)).headers.get("content-security-policy"));
  step("CSP header is on the page", !!header, header ?? "none");

  // 2. Add a link (queue write goes to the isolated database)
  await tid("url-input").fill("https://example.com/video-live-check");
  await tid("add-urls").click();
  await page.getByTestId("queue-row").first().waitFor({ state: "attached", timeout: 10000 });
  step("add link: a row appears", true);
  await page.waitForTimeout(1500);
  const q2 = await invoke("load_ui_queue_state");
  step("IPC: queue saved and read back", q2.ok && q2.value.items?.length === 1, q2.ok ? `items=${q2.value.items?.length}` : q2.error);
  step("add file: the drop zone is on the screen (native dialog and drag-drop are not driven)", await tid("drop-zone").isVisible());

  // 3. Settings screen and settings round-trip
  await tid("open-preferences-header").click();
  await tid("settings-advanced-toggle").click();
  step("settings screen opens", await tid("settings-advanced").isVisible());
  const s1 = await invoke("load_settings");
  step("IPC: settings read", s1.ok, s1.ok ? "" : s1.error);
  if (s1.ok) {
    const flipped = { ...s1.value, copyWithTimestamps: !s1.value.copyWithTimestamps };
    const w = await invoke("save_settings", { settings: flipped });
    const s2 = await invoke("load_settings");
    step(
      "IPC: settings written to the isolated folder and read back",
      w.ok && s2.ok && s2.value.copyWithTimestamps === flipped.copyWithTimestamps,
      w.ok ? "" : w.error,
    );
    const found = [];
    const walk = (d) => {
      for (const e of fs.readdirSync(d, { withFileTypes: true })) {
        const p = path.join(d, e.name);
        if (e.isDirectory()) walk(p);
        else if (/settings.*\.json$/i.test(e.name)) found.push(p);
      }
    };
    walk(dirs.appdata);
    step("settings file lies under the isolated APPDATA", found.length > 0, found.join("; "));
    await invoke("save_settings", { settings: s1.value });
  }
  await tid("settings-back").click();

  // 4. Help
  await tid("open-help").click();
  await tid("help-nav-trouble").click();
  step("help screen: a section opens", true);
  await page.keyboard.press("Escape");
  if (await tid("open-help").isVisible().catch(() => false)) { /* header stays */ }

  // 5. Summary service dialog
  try {
    await page.reload();
    await tid("drop-zone").waitFor({ timeout: 15000 });
    await page.locator(".scenario-switch label").nth(1).click();
    await tid("not-ready").locator("button").first().click({ timeout: 5000 });
    await page.getByRole("dialog").waitFor({ timeout: 5000 });
    step("summary service dialog opens", true);
  } catch (e) {
    step("summary service dialog opens", false, String(e.message).split("\n")[0]);
  }

  const phase1 = await page.evaluate(() => window.__csp ?? []);
  report.violations.push(...phase1);
  // What the screens printed; the refusals provoked below are not screen errors.
  screenConsole = report.consoleErrors.slice();
  screenPageErrors = report.pageErrors.slice();

  // 6. Probes (expected refusals are counted apart from the screens)
  const work = path.join(dirs.temp, "v2t-work-live");
  fs.mkdirSync(work, { recursive: true });
  fs.mkdirSync(path.join(dirs.temp, "other"), { recursive: true });
  const inside = path.join(work, "a.wav");
  const outside = path.join(dirs.temp, "other", "b.wav");
  const homeFile = path.join(dirs.home, "c.wav");
  for (const f of [inside, outside, homeFile]) fs.writeFileSync(f, "RIFFtest");
  const asset = (f) =>
    page.evaluate(async (p) => {
      const url = window.__TAURI_INTERNALS__.convertFileSrc(p, "asset");
      try {
        const r = await fetch(url);
        return r.status;
      } catch (e) {
        return "error " + e;
      }
    }, f);
  const a1 = await asset(inside);
  const a2 = await asset(outside);
  const a3 = await asset(homeFile);
  step("asset: file in %TEMP%/v2t-work-* is served (browser Whisper reads wav)", a1 === 200, String(a1));
  step("asset: file in %TEMP%/other is refused", a2 !== 200, String(a2));
  step("asset: file in the profile folder is refused", a3 !== 200, String(a3));

  const bad = await invoke("open_result_file", { path: path.join(work, "x.exe") });
  step("Open file: command exists and refuses a program", !bad.ok && /Not an openable/.test(bad.error), bad.error ?? "");
  const old = await invoke("plugin:opener|open_path", { path: path.join(work, "none.txt") });
  step("opener open-path from the webview is not allowed", !old.ok && /not allowed|forbidden|permission/i.test(old.error), old.error ?? "");
  const gone = await invoke("prepare_media_audio", { source: "x", sourceKind: "url" });
  step("prepare_media_audio is not a command", !gone.ok && /not found|unknown|not registered/i.test(gone.error), gone.error ?? "");
  const ver = await invoke("yt_dlp_version", { ytDlpPathOverride: "C:\\Windows\\System32\\cmd.exe" });
  step("yt_dlp_version does not run cmd.exe", !(ver.ok && /Microsoft|Windows/i.test(ver.value)), JSON.stringify(ver).slice(0, 120));
  const del = await invoke("discard_temp_work_dir", { workDir: dirs.temp });
  step("work dir delete refuses %TEMP% itself", !del.ok && fs.existsSync(dirs.temp), del.error ?? "");
  const del2 = await invoke("discard_temp_work_dir", { workDir: path.join(dirs.temp, "other") });
  step("work dir delete refuses a neighbour", !del2.ok && fs.existsSync(path.join(dirs.temp, "other")), del2.error ?? "");

  await page.evaluate(() => (window.__csp = []));
  const probes = await page.evaluate(async () => {
    const out = {};
    // eval() called from the evaluated snippet is run by DevTools and skips the CSP check:
    // a string timer is compiled by the page itself, so the page policy applies.
    window.__evalRan = false;
    setTimeout("window.__evalRan = true", 0);
    await new Promise((r) => setTimeout(r, 300));
    out.eval = window.__evalRan ? "ran (not blocked)" : "blocked";
    try {
      await fetch("https://example.com/");
      out.fetch = "allowed";
    } catch (e) {
      out.fetch = "blocked";
    }
    return out;
  });
  step("CSP: eval is blocked", /blocked/.test(probes.eval), probes.eval);
  step("CSP: fetch to a foreign host is blocked", probes.fetch === "blocked", probes.fetch);
  const probeViolations = await page.evaluate(() => window.__csp);
  step("CSP: the refusals were reported", probeViolations.length >= 2, `${probeViolations.length}`);

  await browser.close().catch(() => {});
} catch (e) {
  step("run", false, String(e?.stack ?? e).split("\n").slice(0, 3).join(" | "));
} finally {
  stopApp();
}

step("no CSP violations on the screens", report.violations.length === 0, JSON.stringify(report.violations).slice(0, 300));
step("no console errors on the screens", (screenConsole ?? []).length === 0, (screenConsole ?? []).slice(0, 5).join(" | ").slice(0, 400));
step("no page errors", (screenPageErrors ?? []).length === 0, (screenPageErrors ?? []).slice(0, 3).join(" | "));
console.log("Outgoing requests blocked by the harness:", report.blocked.length ? report.blocked : "none");
fs.writeFileSync(path.join(iso, "report.json"), JSON.stringify(report, null, 2));
failed = report.steps.some((s) => !s.ok);
console.log(failed ? "RESULT: FAILED" : "RESULT: OK", `(isolated data: ${iso})`);
process.exit(failed ? 1 : 0);
