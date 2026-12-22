/** The controls and the keys of the player of a record (card 151). */
import { useEffect, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { clock } from "../../lib/record/layout";
import { type Player, RATES } from "../../lib/record/player";

export function PlayerControls({ player, durationMs }: { player: Player; durationMs: number | null }) {
  const { t } = useTranslation("shell");
  const playing = useSyncExternalStore(player.subscribe, player.playing);
  const seconds = useSyncExternalStore(player.subscribe, () => Math.floor(player.time()));
  const length = useSyncExternalStore(player.subscribe, () =>
    Math.floor(player.duration() || (durationMs ?? 0) / 1000),
  );
  const rate = useSyncExternalStore(player.subscribe, player.rate);
  const position = `${clock(seconds * 1000)} / ${clock(length * 1000)}`;
  const button = (
    name: "play" | "pause" | "back" | "forward",
    icon: string,
    hint: "play_keys" | "back_keys" | "forward_keys",
    press: () => void,
  ) => (
    <button
      type="button"
      title={name === "back" || name === "forward" ? `${t(`player.${name}`)}. ${t(`player.${hint}`)}` : t(`player.${hint}`)}
      aria-label={t(`player.${name}`)}
      onClick={press}
    >
      <span aria-hidden="true">{icon}</span>
    </button>
  );

  return (
    <div className="rt-player" role="group" aria-label={t("player.label")}>
      {button("back", "↺", "back_keys", () => player.skip(-10))}
      {button(playing ? "pause" : "play", playing ? "❚❚" : "▶", "play_keys", player.toggle)}
      {button("forward", "↻", "forward_keys", () => player.skip(10))}
      <span className="rt-clock">{position}</span>
      <input
        type="range"
        className="rt-position"
        aria-label={t("player.position")}
        aria-valuetext={position}
        min={0}
        max={length}
        step={1}
        value={Math.min(seconds, length)}
        onChange={(event) => player.seek(Number(event.target.value))}
      />
      <select
        className="rt-rate"
        aria-label={t("player.speed")}
        value={rate}
        onChange={(event) => player.setRate(Number(event.target.value))}
      >
        {RATES.map((value) => (
          <option key={value} value={value}>
            {value}×
          </option>
        ))}
      </select>
    </div>
  );
}

/** A field keeps its own keys. */
const FIELD = 'input:not([type="range"]):not([type="checkbox"]), textarea, select, [contenteditable="true"]';
/** These move by the arrows themselves. */
const ARROWS = '[role="tab"], [role="radio"], [role="menuitem"], [role="option"]';

/** Space or K play and pause (Ctrl+Space also in a field), the arrows move by
 * 5 seconds, J and L by 10. Keys are read by their place, whatever the layout. */
export function usePlayerKeys(player: Player, on: boolean) {
  useEffect(() => {
    if (!on) return;
    function onKey(event: KeyboardEvent) {
      if (event.defaultPrevented || event.altKey || event.metaKey) return;
      // Under the settings screen or an open window the player is out of sight.
      if (document.querySelector('[data-view="settings"], [data-view="components"], [aria-modal="true"]')) return;
      const target = event.target instanceof Element ? event.target : document.body;
      const act = (run: () => void) => {
        event.preventDefault();
        run();
      };
      // A held key must not flip play and pause; seeking goes on with it.
      const toggle = () => {
        if (!event.repeat) player.toggle();
      };
      if (event.ctrlKey) {
        if (event.code === "Space") act(toggle);
        return;
      }
      if (event.shiftKey || target.closest(FIELD) || target.closest(ARROWS)) return;
      // Space presses a button or ticks a box; on a time of the text, where the
      // focus stays after a press, it pauses (Enter presses the time).
      const presses = target.closest("button:not(.rt-time), a, summary, input");
      if (event.code === "Space" && presses) return;
      if (event.code === "Space" || event.code === "KeyK") act(toggle);
      else if (event.code === "ArrowLeft") act(() => player.skip(-5));
      else if (event.code === "ArrowRight") act(() => player.skip(5));
      else if (event.code === "KeyJ") act(() => player.skip(-10));
      else if (event.code === "KeyL") act(() => player.skip(10));
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [player, on]);
}
