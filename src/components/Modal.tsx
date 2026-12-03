import { type ReactNode, useEffect, useId, useRef } from "react";

const FOCUSABLE = "button:not(:disabled), [href], input, select, textarea";

/** Keep Tab inside `root`. */
export function trapTab(event: KeyboardEvent | React.KeyboardEvent, root: HTMLElement) {
  if (event.key !== "Tab") return;
  const all = Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE));
  if (all.length === 0) return;
  const first = all[0];
  const last = all[all.length - 1];
  const active = document.activeElement;
  if (event.shiftKey ? active === first || active === root : active === last) {
    event.preventDefault();
    (event.shiftKey ? last : first).focus();
  }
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

/** A question over the window: Escape cancels, focus stays inside and returns. */
export function Modal({ title, children, confirm, cancel, onConfirm, onCancel }: Props) {
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    box.current?.focus();
    return () => before?.focus?.();
  }, []);

  return (
    <div className="modal-scrim" onClick={onCancel}>
      <div
        ref={box}
        className="modal"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            onCancel();
          } else if (box.current) trapTab(e, box.current);
        }}
      >
        <h2 id={titleId}>{title}</h2>
        {children}
        <div className="modal-actions">
          <button type="button" onClick={onCancel}>
            {cancel}
          </button>
          <button type="button" className="primary" onClick={onConfirm}>
            {confirm}
          </button>
        </div>
      </div>
    </div>
  );
}
