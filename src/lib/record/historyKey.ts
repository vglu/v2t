type Press = Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "metaKey" | "altKey" | "shiftKey">;

/** Ctrl+Z, Ctrl+Y, Ctrl+Shift+Z: by the latin letter of the layout, by the
 * place of the key where the layout has no latin letters. */
export function historyKey(event: Press): "undo" | "redo" | null {
  if (event.altKey || !(event.ctrlKey || event.metaKey)) return null;
  const letter = /^[a-z]$/i.test(event.key)
    ? event.key.toLowerCase()
    : event.code === "KeyZ"
      ? "z"
      : event.code === "KeyY"
        ? "y"
        : "";
  if (letter === "y") return "redo";
  if (letter === "z") return event.shiftKey ? "redo" : "undo";
  return null;
}
