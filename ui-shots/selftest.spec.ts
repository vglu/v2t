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

test("a small target fails below 760px only", async ({ page }) => {
  const html = base('<button style="min-height:0;height:24px">Go</button>');
  expect(await problems(page, html, 375)).toContain("target");
  expect(await problems(page, html, 800)).toBe("");
});
