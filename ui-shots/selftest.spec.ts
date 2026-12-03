/** The harness tests itself: a page broken on purpose must fail every check. */
import { expect, test, type Page } from "@playwright/test";
import { checkFocus, checkLayout } from "./checks";

const base = (body: string, css = "") => `<!doctype html><style>
  body { margin: 0; font: 14px/1.4 sans-serif; color: #111; background: #fff; }
  button { font: inherit; color: #111; background: #fff; min-width: 48px; min-height: 48px; }
  ${css}</style>${body}`;

async function problems(page: Page, html: string, width = 800): Promise<string> {
  await page.setViewportSize({ width, height: 600 });
  await page.setContent(html);
  return [...(await checkLayout(page)), ...(await checkFocus(page))].join("\n");
}

test("a healthy page has no problems", async ({ page }) => {
  expect(await problems(page, base("<p>Readable text</p><button>Go</button>"), 375)).toBe("");
});

test("horizontal overflow fails", async ({ page }) => {
  const found = await problems(page, base('<div style="width:1200px">wide</div>'));
  expect(found).toContain("overflow");
});

test("text cut off without an ellipsis fails", async ({ page }) => {
  const found = await problems(
    page,
    base('<div style="width:60px;overflow:hidden;white-space:nowrap">a very long label indeed</div>'),
  );
  expect(found).toContain("clipped");
});

test("10px text fails", async ({ page }) => {
  expect(await problems(page, base('<p style="font-size:10px">tiny</p>'))).toContain("small-text");
});

test("low contrast fails, also through a translucent layer and in a placeholder", async ({ page }) => {
  expect(await problems(page, base('<p style="color:#aaa">pale</p>'))).toContain("contrast");
  expect(
    await problems(page, base('<div style="background:rgba(0,0,0,.6)"><p>dim</p></div>')),
  ).toContain("contrast");
  expect(
    await problems(
      page,
      base('<input placeholder="hint" style="min-height:48px">', "input::placeholder{color:#ccc}"),
    ),
  ).toContain("contrast");
});

test("a control without a visible focus ring fails", async ({ page }) => {
  const found = await problems(page, base("<button>Go</button>", "button:focus{outline:none}"));
  expect(found).toContain("focus");
});

test("a permanent shadow is not a focus ring", async ({ page }) => {
  const css = "button{box-shadow:0 0 6px #900}button:focus{outline:none}";
  expect(await problems(page, base("<button>Go</button>", css))).toContain("focus");
});

test("a focus mark made of a changed border, background or shadow passes", async ({ page }) => {
  for (const mark of ["border-color:#00c", "background:#ddf", "box-shadow:0 0 0 3px #00c"]) {
    const css = `button:focus{outline:none;${mark}}`;
    expect(await problems(page, base("<button>Go</button>", css)), mark).toBe("");
  }
});

test("small or pale text in ::before and ::after fails", async ({ page }) => {
  const small = await problems(page, base("<p>Text</p>", "p::before{content:'new ';font-size:9px}"));
  expect(small).toContain("small-text");
  expect(small).toContain("::before");
  const pale = await problems(page, base("<p>Text</p>", "p::after{content:' old';color:#bbb}"));
  expect(pale).toContain("contrast");
  expect(pale).toContain("::after");
});

test("small or pale SVG text fails, also when the picture is scaled down", async ({ page }) => {
  const svg = (size: string, text: string) =>
    base(`<svg ${size} viewBox="0 0 200 50">${text}</svg>`);
  const full = 'width="200" height="50"';
  expect(await problems(page, svg(full, '<text x="5" y="30" font-size="14">fine</text>'))).toBe("");
  expect(await problems(page, svg(full, '<text x="5" y="30" font-size="9">tiny</text>'))).toContain(
    "small-text",
  );
  expect(
    await problems(page, svg('width="100" height="25"', '<text x="5" y="30" font-size="14">shrunk</text>')),
  ).toContain("small-text");
  expect(
    await problems(page, svg(full, '<text x="5" y="30" font-size="14" fill="#bbb">pale</text>')),
  ).toContain("contrast");
});

test("text running over a neighbouring text fails", async ({ page }) => {
  const found = await problems(page, base('<p style="margin:0">first</p><p style="margin:-14px 0 0">second</p>'));
  expect(found).toContain("overlap");
});

test("tightly set lines and text scrolled out of view are not an overlap", async ({ page }) => {
  const html = base(
    '<p style="font-size:40px;line-height:1.1;width:200px">one <b>two three four five</b> six</p>' +
      '<div style="height:20px;overflow:hidden"><p style="margin:0">kept</p><p style="margin:0">hidden</p></div>' +
      '<p style="margin:0">below</p>',
  );
  expect(await problems(page, html)).toBe("");
});

test("a small target fails below 760px only", async ({ page }) => {
  const html = base('<button style="min-height:0;height:24px">Go</button>');
  expect(await problems(page, html, 375)).toContain("target");
  expect(await problems(page, html, 800)).toBe("");
});
