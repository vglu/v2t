import { act, fireEvent, screen } from "@testing-library/react";

/** The old window, now reached from the advanced part of the settings screen. */
export async function openOldSettings() {
  fireEvent.click(screen.getByTestId("open-preferences-header"));
  const more = screen.getByTestId("settings-advanced-toggle");
  if (more.getAttribute("aria-expanded") !== "true") fireEvent.click(more);
  fireEvent.click(screen.getByTestId("settings-open-old"));
  await act(() => new Promise<void>((r) => setTimeout(r, 30)));
}
