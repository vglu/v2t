/**
 * The help of 3.0 (card 105) as data: its sections, their texts (keys of the
 * `help` namespace) and the settings they lead to. Every statement of the texts
 * was checked against the code; a change of behaviour must change them.
 */
import type { ErrorCode } from "./errorCatalog";
import type { SettingKey } from "./settingsFocus";

export const HELP_SECTION_IDS = [
  "text",
  "summary",
  "files",
  "internet",
  "youtube",
  "limits",
  "trouble",
] as const;
export type HelpSectionId = (typeof HELP_SECTION_IDS)[number];

export type HelpBlock =
  | { p: string }
  | { h: string }
  | { list: string[]; ordered?: boolean }
  /** A paragraph that is a link to another section of the help. */
  | { to: HelpSectionId; label: string }
  /** Buttons "Open in settings". */
  | { links: SettingKey[] }
  /** One frequent failure, headed by the words the screen itself uses. */
  | { error: ErrorCode };

export type HelpSection = {
  id: HelpSectionId;
  nav: string;
  title: string;
  blocks: HelpBlock[];
};

const numbered = (prefix: string, count: number) =>
  Array.from({ length: count }, (_, i) => `${prefix}${i + 1}`);

const failure = (error: ErrorCode, links: SettingKey[]): HelpBlock[] => [
  { error },
  { p: `guide.trouble.${error}` },
  ...(links.length ? [{ links }] : []),
];

const section = (id: HelpSectionId, blocks: HelpBlock[], title = `guide.${id}.title`) => ({
  id,
  nav: `guide.${id}.nav`,
  title,
  blocks,
});

export const HELP_SECTIONS: readonly HelpSection[] = [
  section("text", [
    { p: "guide.text.simple" },
    { p: "guide.text.intro" },
    { list: numbered("guide.text.step", 5), ordered: true },
    { p: "guide.text.subtitles" },
    { links: ["outputDir", "language", "transcriptionMode"] },
  ]),
  section(
    "summary",
    [
      { p: "guide.summary.audience" },
      { p: "brief.intro" },
      { h: "brief.requirements_title" },
      { list: ["brief.req_key", "brief.req_video", "brief.req_vtt"] },
      { h: "brief.privacy_title" },
      { p: "brief.privacy" },
      { to: "internet", label: "guide.summary.to_internet" },
      { h: "guide.summary.choose_title" },
      { list: numbered("guide.summary.choose", 3) },
      { links: ["briefProvider"] },
      { h: "guide.summary.steps_title" },
      { list: numbered("guide.summary.step", 3), ordered: true },
      { h: "brief.output_title" },
      { p: "brief.output" },
      { h: "guide.summary.wrong_title" },
      { p: "guide.summary.wrong" },
      { p: "guide.summary.speakers" },
      { h: "brief.cost_title" },
      { p: "brief.cost" },
    ],
    "brief.title",
  ),
  section("files", [
    { p: "guide.files.intro" },
    { list: numbered("guide.files.item", 5) },
    { p: "guide.files.names" },
    { p: "guide.files.other" },
    { links: ["outputDir", "filenameTemplate", "exportWebVtt"] },
  ]),
  section("internet", [
    { p: "guide.internet.intro" },
    { h: "guide.internet.usual_title" },
    { list: ["guide.internet.item1", "guide.internet.item2", "guide.internet.item6"] },
    { h: "guide.internet.optional_title" },
    {
      list: [
        "guide.internet.item3",
        "guide.internet.item5",
        "guide.internet.item4",
        "guide.internet.item7",
      ],
    },
    { p: "guide.internet.ask" },
    { links: ["transcriptionMode", "briefProvider", "visionMode", "apiServer"] },
  ]),
  section("youtube", [
    { p: "guide.youtube.when" },
    { p: "guide.youtube.reads" },
    { h: "guide.youtube.account_title" },
    { p: "guide.youtube.account_note" },
    { list: numbered("guide.youtube.step", 4), ordered: true },
    { p: "guide.youtube.browsers" },
    { links: ["cookiesFromBrowser"] },
  ]),
  section("limits", [
    { h: "guide.limits.everyone_title" },
    { list: [6, 1, 2, 7, 5].map((n) => `guide.limits.item${n}`) },
    { h: "guide.limits.more_title" },
    { list: ["guide.limits.item3", "guide.limits.item4"] },
    { h: "guide.limits.systems_title" },
    { list: numbered("guide.limits.system", 3) },
  ]),
  section("trouble", [
    { p: "guide.trouble.intro" },
    { h: "guide.trouble.everyone_title" },
    ...failure("botCheck", ["cookiesFromBrowser"]),
    ...failure("rateLimited", []),
    ...failure("componentMissing", []),
    ...failure("noSpeech", ["language"]),
    { h: "guide.trouble.more_title" },
    ...failure("badKey", ["briefProvider", "transcriptionMode"]),
  ]),
];

/** Every setting the help leads to. */
export const HELP_LINKS: readonly SettingKey[] = [
  ...new Set(
    HELP_SECTIONS.flatMap((s) => s.blocks.flatMap((b) => ("links" in b ? b.links : []))),
  ),
];
