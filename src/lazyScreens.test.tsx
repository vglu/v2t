/** Card 128: screens that load from their own chunk. */
import { act, fireEvent, render, screen } from "@testing-library/react";
import { useEffect } from "react";
import { describe, expect, it, vi } from "vitest";
// With the extension: past the test alias of `./lazyScreens` (vite.config.ts).
import { LazyBoundary, preloadable, withLazyNamespaces } from "./lazyScreens.tsx";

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

  it("keeps a screen opened before its chunk came in, across later redraws (card 131)", async () => {
    let mounts = 0;
    function Counted({ title }: { title: string }) {
      useEffect(() => {
        mounts += 1;
      }, []);
      return <h2>{title}</h2>;
    }
    const chunk = deferred<typeof Counted>();
    const Screen = preloadable(() => chunk.promise);
    const view = render(
      <LazyBoundary>
        <Screen title="One" />
      </LazyBoundary>,
    );
    await act(async () => chunk.resolve(Counted));
    expect(await screen.findByRole("heading", { name: "One" })).toBeInTheDocument();
    view.rerender(
      <LazyBoundary>
        <Screen title="Two" />
      </LazyBoundary>,
    );
    expect(screen.getByRole("heading", { name: "Two" })).toBeInTheDocument();
    expect(mounts).toBe(1);
  });

  it("says when a chunk did not load and opens the screen on a retry (card 131)", async () => {
    let calls = 0;
    const Screen = preloadable(async () => {
      calls += 1;
      if (calls === 1) throw new Error("offline");
      return Page;
    });
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    render(
      <main>
        <p>queue</p>
        <LazyBoundary>
          <Screen title="Settings" />
        </LazyBoundary>
      </main>,
    );
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not open this screen.");
    expect(alert).not.toHaveAttribute("tabindex");
    expect(document.activeElement).toBe(document.body);
    expect(screen.getByText("queue")).toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    });
    expect(await screen.findByRole("heading", { name: "Settings" })).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(calls).toBe(2);
    spy.mockRestore();
  });
});

describe("the catalogs of a lazy screen (card 131)", () => {
  it("counts a load that left a catalog missing as a failure", async () => {
    await expect(
      withLazyNamespaces(Promise.resolve(Page), async () => undefined, () => false),
    ).rejects.toThrow();
    await expect(
      withLazyNamespaces(Promise.resolve(Page), async () => undefined, () => true),
    ).resolves.toBe(Page);
  });
});
