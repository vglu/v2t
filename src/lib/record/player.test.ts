import { describe, expect, it } from "vitest";
import { createPlayer } from "./player";

describe("the player after a phrase was cut (card 156)", () => {
  it("tells what is heard by the new phrases", () => {
    const phrase = (id: number, startMs: number) =>
      ({ id, startMs, endMs: startMs + 1_000, kind: "speech", text: "", speakerId: null }) as const;
    const player = createPlayer([phrase(1, 0)]);
    const media = document.createElement("audio");
    media.play = () => Promise.resolve();
    media.pause = () => {};
    player.attach(media);
    player.seek(5);
    expect(player.phrase()).toBe(1);
    player.setPhrases([phrase(1, 0), phrase(2, 4_000)]);
    expect(player.phrase()).toBe(2);
  });
});

describe("listening to a speaker (card 157)", () => {
  function setup() {
    const player = createPlayer([]);
    const media = document.createElement("audio");
    let paused = true;
    let pauses = 0;
    Object.defineProperty(media, "paused", { get: () => paused });
    Object.defineProperty(media, "duration", { get: () => 100 });
    media.play = () => {
      paused = false;
      return Promise.resolve();
    };
    media.pause = () => {
      paused = true;
      pauses += 1;
    };
    player.attach(media);
    const at = (seconds: number) => {
      media.currentTime = seconds;
      media.dispatchEvent(new Event("timeupdate"));
    };
    return { player, media, at, pauses: () => pauses, paused: () => paused };
  }
  const clips = [
    { id: 1, startMs: 10_000, endMs: 12_000 },
    { id: 2, startMs: 40_000, endMs: 42_000 },
  ];

  it("plays the clips one after the other and then stops", () => {
    const { player, media, at, paused } = setup();
    player.playClips(clips);
    expect(media.currentTime).toBeCloseTo(9.5);
    expect(paused()).toBe(false);
    at(11);
    expect(media.currentTime).toBe(11);
    at(12.1);
    expect(media.currentTime).toBeCloseTo(39.5);
    expect(player.phrase()).toBe(2);
    at(42.2);
    expect(paused()).toBe(true);
    at(60);
    expect(media.currentTime).toBe(60);
  });

  it("ends when the person pauses or goes to another place", () => {
    const { player, media, at, paused } = setup();
    player.playClips(clips);
    player.toggle();
    expect(paused()).toBe(true);
    player.toggle();
    at(12.5);
    // Not carried on to the second clip.
    expect(media.currentTime).toBe(12.5);

    player.playClips(clips);
    player.seek(70);
    at(72);
    expect(media.currentTime).toBe(72);
    expect(paused()).toBe(false);
  });
});
