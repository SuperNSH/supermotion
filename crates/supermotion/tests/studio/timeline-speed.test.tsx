import { expect, test, type App } from "nsh/test";

import { clips, drag, hold, px, read, rich } from "./timeline-driver.ts";

type Work = { ops: number; mountItems: number; layouts: number; textMeasures: number };

async function work(app: App, act: () => Promise<void>): Promise<Work> {
  const before = app.workCounts();
  await act();
  const after = app.workCounts();
  return { ops: after.ops - before.ops, mountItems: after.mountItems - before.mountItems, layouts: after.layouts - before.layouts, textMeasures: after.textMeasures - before.textMeasures };
}

const rowsMounted = (app: App): number => Array.from({ length: 1024 }, (_, index) => app.count(`id:lane-l${index}`)).reduce((sum, count) => sum + count, 0);

test("only the rows in view mount, however many layers there are", async () => {
  for (const document of ["Load 300", "Load 1024"]) {
    const app = await rich(document);
    expect(rowsMounted(app), document).toBeLessThan(20);
    await app.wheel("id:tracks", { y: 5000 });
    expect([rowsMounted(app) < 20, rowsMounted(app) > 8], document).toEqual([true, true]);
  }
});

test("a new frame touches the playhead and the timecode, not the rows", async () => {
  const [small, large] = [await rich("Load rich"), await rich("Load 1024")];
  for (const app of [small, large]) {
    await app.wait(400);
    await app.press("label:Next frame of 1");
    const step = await work(app, () => app.press("label:Next frame of 1"));
    expect([step.ops < 8, step.mountItems]).toEqual([true, 3]);
  }
});

test("a pointer move in a drag costs the same for 300 layers as for 1024, and rebuilds one row", async () => {
  const costs: Work[] = [];
  for (const document of ["Load 300", "Load 1024"]) {
    const app = await rich(document);
    await app.wheel("id:tracks", { y: 100000 });
    const before = clips(app).l1;
    const far = await work(app, () => drag(app, "id:clip-l1", { frames: 200 / px(app), keys: "shift" }));
    expect([clips(app).l1 !== before, read(app, "undo")]).toEqual([true, "1"]);
    costs.push(far);
  }
  const moves = 20;
  expect(costs[1].ops).toBeLessThan(costs[0].ops * 1.2);
  expect([costs[1].ops / moves < 130, costs[1].mountItems / moves < 12]).toEqual([true, true]);
});
