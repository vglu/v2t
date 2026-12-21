/** A button that opens a short list of actions under it (card 210).
 * One behaviour for "Copy ▾", "Save as ▾" and "⋯": Escape or a press elsewhere closes the
 * list, and the focus goes back to the button. */
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";

type Props = {
  /** Id of the list, for `aria-controls`. */
  id: string;
  /** What the button shows. */
  label: ReactNode;
  /** The button's name when `label` is only a sign. */
  ariaLabel?: string;
  /** The name of the list. */
  listLabel: string;
  /** Class of the box that holds the button and the list. */
  className?: string;
  /** Classes of the button itself. */
  buttonClassName?: string;
  /** Not opened while busy; the button keeps the focus. */
  busy?: boolean;
  /** The items; `close` closes the list and gives the focus back to the button. */
  children: (close: () => void) => ReactNode;
};

export function ActionMenu({
  id,
  label,
  ariaLabel,
  listLabel,
  className,
  buttonClassName,
  busy,
  children,
}: Props) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  // Which side the list lines up with when the window is too narrow for the usual one.
  const [atEnd, setAtEnd] = useState(false);

  useLayoutEffect(() => {
    // Measured from the usual place each time.
    if (!open) return setAtEnd(false);
    if (!list.current || !button.current) return;
    const own = list.current.getBoundingClientRect();
    setAtEnd(own.right > innerWidth && button.current.getBoundingClientRect().right >= own.width);
    // In a small window the page is moved, so that all of the list is seen.
    list.current.scrollIntoView?.({ block: "nearest" });
  }, [open]);

  // A press anywhere else closes the list.
  useEffect(() => {
    if (!open) return;
    const away = (event: PointerEvent) => {
      if (!box.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [open]);

  function close() {
    setOpen(false);
    button.current?.focus();
  }

  return (
    <div
      className={className ? `result-menu ${className}` : "result-menu"}
      ref={box}
      onKeyDown={(event) => {
        if (!open || event.key !== "Escape") return;
        event.stopPropagation();
        close();
      }}
    >
      <button
        ref={button}
        type="button"
        className={buttonClassName}
        aria-label={ariaLabel}
        aria-expanded={open}
        aria-controls={id}
        // `disabled` would drop the focus the list just gave back.
        aria-disabled={busy || undefined}
        onClick={() => {
          if (!busy) setOpen(!open);
        }}
      >
        {label}
      </button>
      {open ? (
        <div
          ref={list}
          className={atEnd ? "result-menu-list result-export-list result-menu-end" : "result-menu-list result-export-list"}
          id={id}
          role="group"
          aria-label={listLabel}
        >
          {children(close)}
        </div>
      ) : null}
    </div>
  );
}
