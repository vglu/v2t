/** Card 95: the actions of a record are on its screen, opened from the feed. */
import { fireEvent, screen, within } from "@testing-library/react";

export function openRecord(text?: string) {
  const rows = screen.getAllByTestId("queue-row");
  const row = text ? rows.find((r) => r.textContent?.includes(text))! : rows[0];
  fireEvent.click(within(row).getByRole("button"));
}

/** "Clear all" and the yes to its question. */
export function clearAll() {
  fireEvent.click(screen.getByRole("button", { name: "Remove all" }));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Remove all" }));
}
