import { expect, test, type App } from "nsh/test";

import { inspector, load, obey, select, shape, shown, state, type Order } from "./inspector-driver.ts";

async function work(app: App, act: () => Promise<unknown>): Promise<{ ops: number; mountItems: number }> {
  const before = app.workCounts();
  await act();
  const after = app.workCounts();
  return { ops: after.ops - before.ops, mountItems: after.mountItems - before.mountItems };
}

const keys = [{ frame: 0, value: 0, easing: "linear" }, { frame: 59, value: 118, easing: "linear" }];
const seek = (frame: number): Order => ({ type: "SEEK", frame });

test("selecting and scrubbing cost the same among 1024 layers as among 8", async () => {
  const costs: Record<number, unknown> = {};
  for (const count of [8, 1024]) {
    const app = await inspector();
    await obey(app, { do: "many", count }, select("l3"));
    const next = await work(app, () => obey(app, select("l4")));
    const scrub = await work(app, () => app.drag("id:inspector-x", { x: 60 }));
    const several = await work(app, () => obey(app, select("l4", "l5")));
    costs[count] = { next, scrub, several };
  }
  expect(costs[1024]).toEqual(costs[8]);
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
    return (await work(app, () => obey(app, seek(11)))).ops;
  };
  const elsewhere = await cost({ type: "SET_TAB", tab: "project" });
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

test("the Layers tab builds only the rows in view", async () => {
  const app = await inspector();
  const few = await work(app, () => obey(app, { do: "many", count: 200 }, { type: "SET_TAB", tab: "layers" }));
  const other = await inspector();
  const many = await work(other, () => obey(other, { do: "many", count: 1024 }, { type: "SET_TAB", tab: "layers" }));
  expect(many.mountItems - few.mountItems).toBeLessThan(20);
});
