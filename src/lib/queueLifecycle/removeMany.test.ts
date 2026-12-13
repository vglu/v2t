/** Card 139: removing a whole job takes every record of it. */
import { expect, it } from "vitest";
import { browserPayload, harness, row, settings, tick } from "./testPorts";

async function inAppRun() {
  const h = harness();
  await h.seed(row("a"), row("b"), row("c"));
  void h.queue.start(
    { ...settings, transcribeConcurrency: 1, acquireConcurrency: 3 },
    { canDownloadUrls: true },
  );
  await tick();
  for (const call of h.acquire) {
    call.resolve({ kind: "browserPrepared", payload: browserPayload(call.job.id) });
  }
  await tick();
  await tick();
  return h;
}

it("removes all rows during a run with in-app recognition and frees their files", async () => {
  const h = await inAppRun();

  expect(await h.queue.removeMany(["a", "b", "c"])).toEqual([]);

  expect(h.items()).toEqual([]);
  // The one being transcribed is freed when its stage answers.
  expect(h.release.map((c) => c.itemId).sort()).toEqual(["b", "c"]);
  h.transcribe[0].resolve({ kind: "cancelled", holding: "kept" });
  await tick();
  await tick();
  expect(h.release.map((c) => c.itemId).sort()).toEqual(["a", "b", "c"]);
});

it("removes rows whose slot is still being released after a stop", async () => {
  const h = await inAppRun();
  h.auto.releaseSlot = false;
  h.queue.stopItems(["b", "c"]);

  const removing = h.queue.removeMany(["a", "b", "c"]);
  // Each release is answered as it is asked for.
  for (let i = 0; i < 6; i += 1) {
    await tick();
    for (const call of h.releaseSlot) call.resolve();
  }

  expect(await removing).toEqual([]);
  expect(h.items()).toEqual([]);
});
