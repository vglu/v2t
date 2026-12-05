import type { ShownStatus } from "./processing";

/** A warning triangle: something was asked for and is not all there. */
const SHORT = "M10 3l7.500 13.500h-15zM10 8.500v3.500M10 14.300h.01";

/** Shapes differ as well as colours: a state never rests on colour alone. */
const PATHS: Record<ShownStatus, string> = {
  text_only: SHORT,
  incomplete: SHORT,
  waits_consent: SHORT,
  no_speech: SHORT,
  pending: "M10 3.5a6.5 6.5 0 100 13 6.500 6.500 0 000-13z",
  waiting: "M5 10h.01M10 10h.01M15 10h.01",
  running: "M3 8v4M7.500 4v12M12.500 6v8M17 8.500v3",
  done: "M4 10.500l4 4 8-9",
  error: "M10 3.500v8M10 15.500h.01",
  unsupported: "M5 5l10 10M15 5L5 15",
  cancelled: "M7 4.500v11M13 4.500v11",
};

export function StatusMark({ status }: { status: ShownStatus }) {
  return (
    <svg
      className={`status-mark${status === "waiting" ? " status-mark--dots" : ""}`}
      width="20"
      height="20"
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={PATHS[status]} />
    </svg>
  );
}

const amp = (i: number) =>
  Math.abs(Math.sin(i * 0.61) * 0.55 + Math.sin(i * 0.23 + 1) * 0.35 + Math.sin(i * 1.7) * 0.16);

/** The voice turning into lines of a page (C2). */
export function Wave() {
  return (
    <svg className="wave" viewBox="0 0 640 80" preserveAspectRatio="none" aria-hidden="true">
      {Array.from({ length: 38 }, (_, i) => {
        const height = Math.max(4, (12 + amp(i) * 62) * (i < 28 ? 1 : 1 - (i - 27) / 12));
        return (
          <rect
            key={i}
            className="wave-bar"
            x={i * 8.4 + 1}
            y={40 - height / 2}
            width="4"
            height={height}
            rx="2"
            style={{ animationDelay: `-${(i * 0.13).toFixed(2)}s` }}
          />
        );
      })}
      {[
        [336, 17, 200],
        [336, 37, 292],
        [336, 57, 236],
        [546, 17, 70],
      ].map(([x, y, width]) => (
        <rect key={`${x}-${y}`} className="wave-line" x={x} y={y} width={width} height="6" rx="3" />
      ))}
    </svg>
  );
}
