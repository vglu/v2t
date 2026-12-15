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
