/** Card 205: the lines about what a run still needs name no program: «a component is needed». */
import { describe, expect, it } from "vitest";

type Tree = { [key: string]: string | Tree };
const files = import.meta.glob<Tree>("./*/shell.json", { eager: true, import: "default" });
const readiness = import.meta.glob<Tree>("./*/readiness.json", { eager: true, import: "default" });

const NOT_ALLOWED = /ffmpeg|yt-dlp|\bmodel/i;
const leaves = (tree: Tree): string[] =>
  Object.values(tree).flatMap((v) => (typeof v === "string" ? [v] : leaves(v)));

describe("the words of what is lacking", () => {
  it.each(Object.entries(files))("%s: need and fix lines have no program names", (path, shell) => {
    const add = (shell as { add: { not_ready: Tree; fix: Tree } }).add;
    for (const text of [...leaves(add.not_ready), ...leaves(add.fix)]) expect(text, path).not.toMatch(NOT_ALLOWED);
    const mark = (shell as unknown as { setup: { components_mark: string } }).setup?.components_mark;
    expect(mark, path).toBeTruthy();
    expect(mark, path).not.toMatch(NOT_ALLOWED);
  });

  it.each(Object.entries(readiness))("%s: the download state names no program", (path, tree) => {
    for (const text of leaves((tree as unknown as { simple: Tree }).simple)) expect(text, path).not.toMatch(NOT_ALLOWED);
  });
});

describe("the names of the components (card 215)", () => {
  it.each(Object.entries(readiness))("%s: no name has a program or a model in it", (path, tree) => {
    const names = (tree as unknown as { component_name: Tree }).component_name;
    expect(leaves(names).length, path).toBeGreaterThanOrEqual(8);
    for (const text of leaves(names)) expect(text, path).not.toMatch(NOT_ALLOWED);
  });
});
