import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Dialog } from "./Modal";

describe("Dialog: Tab trap (card 107)", () => {
  it("counts <summary> and a disabled field is not the last stop", () => {
    render(
      <Dialog title="T" onClose={() => {}} close="Close">
        <button type="button">first</button>
        <details>
          <summary>more</summary>
          <button type="button">hidden inside</button>
        </details>
        <input aria-label="off" disabled />
      </Dialog>,
    );
    const dialog = screen.getByRole("dialog");
    // The last real stop is the summary (the folded button and the disabled input are not stops).
    screen.getByText("more").focus();
    fireEvent.keyDown(dialog, { key: "Tab" });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close" }));
    // Shift+Tab from the first stop (the cross) goes to the summary, not to a disabled field.
    fireEvent.keyDown(dialog, { key: "Tab", shiftKey: true });
    expect(document.activeElement).toBe(screen.getByText("more"));
  });

  it("an element with tabindex=0 is a stop, tabindex=-1 is not", () => {
    render(
      <Dialog title="T" onClose={() => {}} close="Close">
        <button type="button">only</button>
        <pre tabIndex={0}>log</pre>
        <div tabIndex={-1}>skip</div>
      </Dialog>,
    );
    const dialog = screen.getByRole("dialog");
    screen.getByText("log").focus();
    fireEvent.keyDown(dialog, { key: "Tab" });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close" }));
  });
});
