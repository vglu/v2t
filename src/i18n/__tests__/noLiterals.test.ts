/**
 * Card 108 / 93: no visible text is written into the markup of the new interface.
 * Every word a person reads comes from `src/locales`, so en, ru and uk can all be complete.
 * Also: the keys of en, ru and uk are the same, with the same `{{…}}` placeholders.
 */
import ts from "typescript";
import { describe, expect, it } from "vitest";

const sources = import.meta.glob<string>(
  [
    "../../App.tsx",
    "../../components/*.tsx",
    "../../components/shell/*.tsx",
    "!../../**/*.test.tsx",
  ],
  { eager: true, query: "?raw", import: "default" },
);

/** Attributes whose value a person reads or hears. */
const VISIBLE_ATTRS = new Set(["title", "aria-label", "placeholder", "alt", "aria-description", "aria-placeholder", "label"]);

/**
 * Text that is not a word of a language: a name, a format, a technical token. Add a reason
 * with every entry. Matched against the whole trimmed text.
 */
const ALLOWED: Array<[RegExp, string]> = [
  [/^(YouTube|Gemini|Whisper|OpenAI|Groq|Deepgram|AssemblyAI|ElevenLabs|Anthropic|Claude|Ollama|Hugging Face|GigaAM|ffmpeg|yt-dlp|v2t|API|REST|MCP)$/, "service and program names"],
  [/^Video to Text$/, "the name of the program"],
  [/^REST API$/, "the name of the interface (a technical term, like the format names)"],
  [/^docs\/API\.md$/, "a file name"],
  [/^Authorization: Bearer (<|&lt;)token(>|&gt;)$/, "the header REST expects, as written in the protocol"],
  [/^(deno|nodejs|node)$/, "names of JavaScript runtimes (values of a setting)"],
  [/^(PDF|DOCX|TXT|MD|SRT|VTT|JSON|MP3|MP4|WAV|URL|HTTP|GPU|CPU|OCR)$/, "file formats and technical tokens"],
];

/** Letters of the three languages; symbols like ℹ or ↗ are not words. */
const VISIBLE_RE = /[A-Za-zА-Яа-яІіЇїЄєҐґ]/;

/**
 * String literals that end up as text when an expression is rendered: the literal itself, both
 * branches of `a ? "x" : "y"`, the right side of `a && "x"`, both sides of `a || "x"` and `a ?? "x"`.
 */
function literalsIn(expr: ts.Expression): ts.StringLiteralLike[] {
  if (ts.isStringLiteralLike(expr)) return [expr];
  if (ts.isParenthesizedExpression(expr)) return literalsIn(expr.expression);
  if (ts.isConditionalExpression(expr)) return [...literalsIn(expr.whenTrue), ...literalsIn(expr.whenFalse)];
  if (ts.isBinaryExpression(expr)) {
    const op = expr.operatorToken.kind;
    if (op === ts.SyntaxKind.AmpersandAmpersandToken) return literalsIn(expr.right);
    if (op === ts.SyntaxKind.BarBarToken || op === ts.SyntaxKind.QuestionQuestionToken) {
      return [...literalsIn(expr.left), ...literalsIn(expr.right)];
    }
  }
  return [];
}

export function findings(file: string, text: string): string[] {
  const sf = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const out: string[] = [];
  const report = (node: ts.Node, what: string, value: string) => {
    const trimmed = value.replace(/\s+/g, " ").trim();
    if (!VISIBLE_RE.test(trimmed)) return;
    if (ALLOWED.some(([re]) => re.test(trimmed))) return;
    // An example in an empty field: one token with a dot, slash, underscore or digit (an address, a path, a model).
    if (what === "attribute placeholder" && !/\s/.test(trimmed) && /[._\\/\d…]/.test(trimmed)) return;
    const { line } = sf.getLineAndCharacterOfPosition(node.getStart());
    out.push(`${file}:${line + 1} ${what} «${trimmed}»`);
  };
  const visit = (node: ts.Node) => {
    if (ts.isJsxText(node)) report(node, "text", node.text);
    else if (ts.isJsxAttribute(node) && ts.isIdentifier(node.name) && VISIBLE_ATTRS.has(node.name.text)) {
      const init = node.initializer;
      if (init && ts.isStringLiteral(init)) report(node, `attribute ${node.name.text}`, init.text);
      else if (init && ts.isJsxExpression(init) && init.expression) {
        for (const lit of literalsIn(init.expression)) report(lit, `attribute ${node.name.text}`, lit.text);
      }
    } else if (ts.isJsxExpression(node) && node.expression) {
      if (ts.isJsxElement(node.parent) || ts.isJsxFragment(node.parent)) {
        for (const lit of literalsIn(node.expression)) report(lit, "text", lit.text);
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return out;
}

describe("card 108: the scanner sees words inside expressions", () => {
  it("catches literals in ternaries, && and ||", () => {
    const code = `
      const a = <p>{ok ? "Hello there" : "Bye now"}</p>;
      const b = <p>{ok && "Some text"}</p>;
      const c = <p>{name || "Nobody here"}</p>;
      const d = <input title={ok ? "A tip" : t("k")} />;
      const fine = <p>{ok ? t("a") : t("b")}{ok && <b>{t("c")}</b>}{ok ? "" : "•"}</p>;`;
    const found = findings("x.tsx", code);
    expect(found.map((f) => f.replace(/^.*«|».*$/g, ""))).toEqual(["Hello there", "Bye now", "Some text", "Nobody here", "A tip"]);
  });
});

describe("card 108: no words in the markup", () => {
  it("scans the files of the new interface", () => {
    const names = Object.keys(sources).map((n) => n.replace(/^.*\/src\//, "").replace(/^(\.\.\/)+/, ""));
    expect(names.length).toBeGreaterThan(25);
    for (const must of ["App.tsx", "components/shell/SettingsScreen.tsx", "components/shell/RestSettings.tsx", "components/shell/SummaryView.tsx", "components/HelpSheet.tsx", "components/QueuePanel.tsx", "components/SendConsent.tsx", "components/ServiceSetup.tsx"]) {
      expect(names.some((n) => n.endsWith(must)), must).toBe(true);
    }
  });

  it("has no visible text written in the JSX", () => {
    const found = Object.entries(sources).flatMap(([file, text]) =>
      findings(file.replace(/^(\.\.\/)+/, ""), text),
    );
    expect(found).toEqual([]);
  });
});

type Tree = { [key: string]: string | Tree };
const catalogs = import.meta.glob<Tree>("../../locales/{en,ru,uk}/*.json", { eager: true, import: "default" });

function flatten(tree: Tree, prefix: string, out: Record<string, string>) {
  for (const [key, value] of Object.entries(tree)) {
    const path = `${prefix}.${key}`;
    if (typeof value === "string") out[path] = value;
    else flatten(value, path, out);
  }
}
function locale(lang: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [file, tree] of Object.entries(catalogs)) {
    const m = file.match(/\/(\w+)\/(\w+)\.json$/);
    if (m?.[1] === lang) flatten(tree, m[2], out);
  }
  return out;
}
const placeholders = (v: string) => [...v.matchAll(/\{\{\s*([^}]*?)\s*\}\}/g)].map((m) => m[1]).sort().join();

describe("card 108: en, ru and uk say the same things", () => {
  const en = locale("en");
  for (const lang of ["ru", "uk"]) {
    const other = locale(lang);
    it(`${lang} has the keys of en and no more, none empty`, () => {
      expect(Object.keys(en).length).toBeGreaterThan(500);
      expect(Object.keys(other).sort()).toEqual(Object.keys(en).sort());
      expect(Object.keys(other).filter((k) => other[k].trim() === "")).toEqual([]);
    });
    it(`${lang} has the {{…}} placeholders of en`, () => {
      expect(Object.keys(en).filter((k) => placeholders(other[k] ?? "") !== placeholders(en[k]))).toEqual([]);
    });
  }
});
