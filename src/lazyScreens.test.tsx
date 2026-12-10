/** Card 128: screens that load from their own chunk. */
import { act, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
// With the extension: past the test alias of `./lazyScreens` (vite.config.ts).
import { LazyBoundary, preloadable } from "./lazyScreens.tsx";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

function Page({ title }: { title: string }) {
  return <h2 tabIndex={-1}>{title}</h2>;
}

describe("preloadable screens", () => {
  it("shows an announced loading state until the chunk is in, then the screen", async () => {
    const chunk = deferred<typeof Page>();
    const Screen = preloadable(() => chunk.promise);
    render(
      <LazyBoundary>
        <Screen title="Settings" />
      </LazyBoundary>,
    );
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent("Opening…");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).not.toHaveAttribute("tabindex");

    await act(async () => chunk.resolve(Page));
    expect(await screen.findByRole("heading", { name: "Settings" })).toBeInTheDocument();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("renders at once, without the loading state, once preloaded", async () => {
    let calls = 0;
    const Screen = preloadable(async () => {
      calls += 1;
      return Page;
    });
    await Screen.preload();
    await Screen.preload();
    render(
      <LazyBoundary>
        <Screen title="Help" />
      </LazyBoundary>,
    );
    expect(screen.getByRole("heading", { name: "Help" })).toBeInTheDocument();
    expect(screen.queryByTestId("screen-loading")).toBeNull();
    expect(calls).toBe(1);
  });

  it("tries the chunk again after a failed load", async () => {
    let calls = 0;
    const Screen = preloadable(async () => {
      calls += 1;
      if (calls === 1) throw new Error("offline");
      return Page;
    });
    await expect(Screen.preload()).rejects.toThrow("offline");
    await Screen.preload();
    expect(calls).toBe(2);
  });
});
