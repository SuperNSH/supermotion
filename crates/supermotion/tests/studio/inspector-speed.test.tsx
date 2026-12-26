import { expect, test, type App } from "nsh/test";

import { atRest, inspector, load, obey, select, shape, shown, state, tell, type Order } from "./inspector-driver.ts";

async function work(app: App, act: () => Promise<unknown>): Promise<{ ops: number; mountItems: number }> {
  const before = await atRest(app);
  await act();
  const after = await atRest(app);
  return { ops: after.ops - before.ops, mountItems: after.mountItems - before.mountItems };
}

async function obeying(app: App, ...orders: Order[]): Promise<{ ops: number; mountItems: number }> {
  await tell(app, ...orders);
  return work(app, () => app.press("label:Obey"));
}

const keys = [{ frame: 0, value: 0, easing: "linear" }, { frame: 59, value: 118, easing: "linear" }];
const seek = (frame: number): Order => ({ type: "SEEK", frame });
const ONE_IN_TWENTY_LAYERS = (1024 - 8) / 20;

test("selecting and scrubbing cost the same among 1024 layers as among 8", async () => {
  const costs: Record<number, Record<string, { ops: number; mountItems: number }>> = {};
  for (const count of [8, 1024]) {
    const app = await inspector();
    await obey(app, { do: "many", count }, select("l3"));
    const next = await obeying(app, select("l4"));
    const scrub = await work(app, () => app.drag("id:inspector-x", { x: 60 }));
    const several = await obeying(app, select("l4", "l5"));
    costs[count] = { next, scrub, several };
  }
  const grew = Object.entries(costs[1024]).flatMap(([act, { ops, mountItems }]) => [ops - costs[8][act].ops, mountItems - costs[8][act].mountItems]);
  expect(Math.max(...grew), JSON.stringify(costs)).toBeLessThan(ONE_IN_TWENTY_LAYERS);
});

test("a scrub rebuilds no control but the one it moves", async () => {
  const app = await inspector();
  await obey(app, load(shape("a")), select("a"));
  const short = await work(app, () => app.drag("id:inspector-x", { x: 40 }));
  const long = await work(app, () => app.drag("id:inspector-x", { x: 240 }));
  expect((long.mountItems - short.mountItems) / 20).toBeLessThan(3);
  expect((long.ops - short.ops) / 20).toBeLessThan(20);
});

test("a new frame wakes the values of animated properties and nothing else", async () => {
  const app = await inspector();
  const cost = async (...orders: Order[]): Promise<number> => {
    await obey(app, load(shape("still"), shape("moving", { keyframes: { x: keys } })), ...orders, seek(10));
    return (await obeying(app, seek(11))).ops;
  };
  const elsewhere = await cost({ type: "SET_TAB", tab: "problems" });
  const still = await cost({ type: "SET_TAB", tab: "inspector" }, select("still"));
  const moving = await cost(select("moving"));
  expect(shown(app, "inspector-x")).toBe("22");
  expect(still).toBe(elsewhere);
  expect([moving > still, moving - still < 24]).toEqual([true, true]);
});

test("a layer without keyframes on screen reads no frame at all", async () => {
  const app = await inspector();
  const reads = async (id: string): Promise<number> => {
    await obey(app, load(shape("still"), shape("moving", { keyframes: { x: keys } })), select(id), seek(10));
    const before = await state(app);
    await obey(app, seek(11));
    return (await state(app)).frameReads - before.frameReads;
  };
  const [still, moving] = [await reads("still"), await reads("moving")];
  expect([still, moving > 0 && moving <= 4], `${still} and ${moving} reads`).toEqual([0, true]);
});
