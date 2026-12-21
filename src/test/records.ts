/** Card 95: the actions of a record are on its screen, opened from the feed. */
import { fireEvent, screen, within } from "@testing-library/react";

export function openRecord(text?: string) {
  const rows = screen.getAllByTestId("queue-row");
  const row = text ? rows.find((r) => r.textContent?.includes(text))! : rows[0];
  fireEvent.click(row.querySelector(".feed-item")!);
}

/** The "⋯" of the head of the feed (card 208): the mass actions are in it. */
export function openListMenu() {
  const menu = screen.getByRole("button", { name: "Actions with the list" });
  if (menu.getAttribute("aria-expanded") !== "true") fireEvent.click(menu);
}

/** "Clear finished" from the menu of the head. */
export function clearDone() {
  openListMenu();
  fireEvent.click(screen.getByRole("button", { name: "Clear finished" }));
}

/** "Clear the whole list…" and the yes to its question. */
export function clearAll() {
  openListMenu();
  fireEvent.click(screen.getByRole("button", { name: "Clear the whole list…" }));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Clear the list" }));
}
