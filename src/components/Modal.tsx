import { type ReactNode, useEffect, useId, useRef } from "react";

const FOCUSABLE = [
  "button:not(:disabled)",
  "[href]",
  'input:not(:disabled):not([type="hidden"])',
  "select:not(:disabled)",
  "textarea:not(:disabled)",
  "summary",
  '[tabindex]:not([tabindex="-1"])',
].join(", ");

/** Keep Tab inside `root`. */
export function trapTab(event: KeyboardEvent | React.KeyboardEvent, root: HTMLElement) {
  if (event.key !== "Tab") return;
  const all = Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    // What is inside a folded <details> (but its <summary>) cannot take the focus.
    (el) => el.tagName === "SUMMARY" || !el.closest("details:not([open])"),
  );
  if (all.length === 0) return;
  const first = all[0];
  const last = all[all.length - 1];
  const active = document.activeElement;
  if (event.shiftKey ? active === first || active === root : active === last) {
    event.preventDefault();
    (event.shiftKey ? last : first).focus();
  }
}

type DialogProps = {
  title: string;
  children: ReactNode;
  /** Escape, the cross and a click outside. */
  onClose: () => void;
  /** Name of the cross; without it there is no cross. */
  close?: string;
  /** Id of the text that says what the window is about. */
  describedBy?: string;
};

/** A window over the window: focus starts on it, stays inside and returns. */
export function Dialog({ title, children, onClose, close, describedBy }: DialogProps) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    box.current?.focus();
    return () => before?.focus?.();
  }, []);

  return (
    <div className="modal-scrim" onClick={onClose}>
      <div
        ref={box}
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={describedBy}
        tabIndex={-1}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            onClose();
          } else if (box.current) trapTab(e, box.current);
        }}
      >
        {close ? (
          <button type="button" className="modal-close" aria-label={close} onClick={onClose}>
            <span aria-hidden="true">×</span>
          </button>
        ) : null}
        <h2 id={titleId}>{title}</h2>
        {children}
      </div>
    </div>
  );
}

type Props = {
  title: string;
  children?: ReactNode;
  /** The one main action. */
  confirm: string;
  cancel: string;
  onConfirm: () => void;
  onCancel: () => void;
};

/** A question over the window: Escape cancels. */
export function Modal({ title, children, confirm, cancel, onConfirm, onCancel }: Props) {
  return (
    <Dialog title={title} onClose={onCancel}>
      {children}
      <div className="modal-actions">
        <button type="button" onClick={onCancel}>
          {cancel}
        </button>
        <button type="button" className="primary" onClick={onConfirm}>
          {confirm}
        </button>
      </div>
    </Dialog>
  );
}
