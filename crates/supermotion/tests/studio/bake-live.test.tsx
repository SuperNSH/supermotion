import { expect, open, test } from "nsh/test";

const shows = (app: Awaited<ReturnType<typeof open>>, part: string) => app.texts().some((text) => text.includes(part));
const spec = (count: number) => `{"pile":{"kind":"physics","count":${count}}}`;

test("a live composition draws nothing baked until the bake is answered", async () => {
  const app = await open("./bake-live.tsx", { width: 800, height: 600, platform: "macos" });
  await app.waitUntil(() => shows(app, "ready false"), { timeout: 3000 });
  expect(app.shows("text:ready false frames 0 events 0 drawn 0")).toBe(true);
  expect(app.shows(`text:asked 30 10 ${spec(4)}`)).toBe(true);
  await app.press("text:answer");
  expect(app.shows("text:ready true frames 10 events 1 drawn k1")).toBe(true);
});

test("a live composition bakes the props and length calculateMetadata gave", async () => {
  const app = await open("./bake-live.tsx", { width: 800, height: 600, platform: "macos" });
  await app.press("text:calculated");
  await app.waitUntil(() => shows(app, `asked 30 20 ${spec(9)}`), { timeout: 3000 });
  expect(shows(app, "cancelled 1"), "leaving a composition drops its request").toBe(true);
});

test("a live composition shows why its bake failed", async () => {
  const app = await open("./bake-live.tsx", { width: 800, height: 600, platform: "macos" });
  await app.waitUntil(() => shows(app, "ready false"), { timeout: 3000 });
  await app.press("text:refuse");
  expect(shows(app, 'unknown kind "fluid"')).toBe(true);
  await app.press("text:function");
  expect(shows(app, 'bake "pile": count is a function; a bake takes plain data only')).toBe(true);
  await app.press("text:misnamed");
  expect(shows(app, 'useBake: no bake named "pil"; this composition declares "pile"')).toBe(true);
});

test("a failed calculateMetadata shows its notice and bakes nothing", async () => {
  const app = await open("./bake-live.tsx", { width: 800, height: 600, platform: "macos" });
  await app.waitUntil(() => shows(app, "ready false"), { timeout: 3000 });
  for (const id of ["broken", "broken-static"]) {
    await app.press(`text:${id}`);
    const notice = `calculateMetadata of "${id}" failed: the data file is missing`;
    await app.waitUntil(() => shows(app, notice) || shows(app, `bakes of "${id}" failed`), { timeout: 3000 });
    expect(shows(app, notice), id).toBe(true);
  }
  expect(shows(app, spec(7))).toBe(false);
});
