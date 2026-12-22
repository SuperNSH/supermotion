import { expect, test, type App } from "nsh/test";

import { addCue, mergeCues, removeCue, setCueSpan, setCueText, splitCue } from "../../../../tsx/native-studio-inspector-cues";
import { MAX_CUES } from "../../../../tsx/native-studio-model";
import type { Cue } from "../../../../tsx/text-motion";
import { choose, enter, inspector, layerOf, load, obey, select, shown, state, text, type Report } from "./inspector-driver.ts";

const cue = (from: number, to: number, words: string): Cue => ({ from, to, text: words });
const CUES = [cue(0, 18, "Welcome to the show"), cue(20, 38, "We build it"), cue(40, 58, "Headless")];

test("a cue is added in the gap at the playhead, after the cue under it, and nowhere when there is no room", () => {
  expect(addCue([], 5, 60, 40)).toEqual({ cues: [cue(5, 40, "New caption")], index: 0 });
  expect(addCue([cue(0, 10, "a"), cue(30, 40, "b")], 4, 60, 60)).toEqual({ cues: [cue(0, 10, "a"), cue(10, 30, "New caption"), cue(30, 40, "b")], index: 1 });
  expect(addCue([cue(0, 10, "a"), cue(10, 20, "b")], 4, 60, 60)).toBe(null);
  expect(addCue([], 60, 10, 60)).toBe(null);
  expect(addCue(Array.from({ length: MAX_CUES }, (_, at) => cue(at, at + 1, "x")), MAX_CUES + 5, 10, MAX_CUES + 99)).toBe(null);
});

test("a cue's edges stop at its neighbours and keep at least one frame, and its timed words stretch along", () => {
  expect(setCueSpan(CUES, 1, "from", 3)[1].from).toBe(18);
  expect(setCueSpan(CUES, 1, "to", 99)[1].to).toBe(40);
  expect(setCueSpan(CUES, 1, "from", 99)[1].from).toBe(37);
  const timed: Cue = { from: 10, to: 20, text: "a b", words: [{ from: 10, to: 15, text: "a" }, { from: 15, to: 20, text: "b" }] };
  expect(setCueSpan([timed], 0, "to", 30)[0].words).toEqual([{ from: 10, to: 20, text: "a" }, { from: 20, to: 30, text: "b" }]);
  expect(setCueText([timed], 0, "c")[0]).toEqual({ from: 10, to: 20, text: "c" });
});

test("a cue splits between its words at the playhead and merges back", () => {
  const halves = splitCue(CUES, 0, 9);
  expect(halves?.slice(0, 2)).toEqual([cue(0, 9, "Welcome to"), cue(9, 18, "the show")]);
  expect(halves === null ? null : mergeCues(halves, 0)).toEqual(CUES);
  expect([splitCue(CUES, 0, 0), splitCue(CUES, 0, 18), mergeCues(CUES, 2)]).toEqual([null, null, null]);
  expect(removeCue(CUES, 1)).toEqual([CUES[0], CUES[2]]);
});

const captions = (cues: Cue[]): Record<string, unknown> => ({ ...text("c", { from: 5, duration: 60 }), kind: "caption", text: undefined, cues });
const cuesOf = (report: Report): Cue[] => layerOf(report, "c").caption?.cues ?? [];

async function editor(cues: Cue[] = CUES): Promise<App> {
  const app = await inspector({ height: 1300 });
  await obey(app, load(captions(cues)), select("c"));
  return app;
}

test("pressing a cue moves the playhead to it, and the playhead moves the choice", async () => {
  const app = await editor();
  await app.press("label:Caption 2: We build it");
  expect([(await state(app)).frame, app.value("id:inspector-cue-text"), shown(app, "inspector-cue-from")]).toEqual([25, "We build it", "00:00.25"]);
  await obey(app, { type: "SEEK", frame: 47 });
  expect(app.value("id:inspector-cue-text")).toBe("Headless");
  await app.press("label:Caption 3: Headless");
  await app.keyboard.press("up");
  expect((await state(app)).frame).toBe(25);
});

test("a cue's text is one undo step, and its times take a timecode", async () => {
  const app = await editor();
  const before = await state(app);
  await app.press("label:Caption 1: Welcome to the show");
  await app.type("id:inspector-cue-text", " tonight");
  await enter(app, "inspector-cue-to", "0:00.20");
  const after = await state(app);
  expect([cuesOf(after)[0], after.undo]).toEqual([cue(0, 15, "Welcome to the show tonight"), before.undo + 2]);
});

test("cues split at the playhead, merge, go and come from a file, each in one undo step", async () => {
  const app = await editor();
  const before = await obey(app, { type: "SEEK", frame: 14 });
  await app.press("label:Split caption at the playhead");
  expect(cuesOf(await state(app)).map(({ text: words }) => words)).toEqual(["Welcome to", "the show", "We build it", "Headless"]);
  await app.press("label:Caption 1: Welcome to");
  await app.press("label:Merge with the next caption");
  await app.press("label:Delete caption");
  expect(cuesOf(await state(app))).toEqual(CUES.slice(1));
  await choose(app, "inspector-import-captions", "captions/intro.srt");
  await app.waitFor("text:2 captions imported");
  const after = await state(app);
  expect([cuesOf(after).map(({ text: words }) => words), after.undo]).toEqual([["Imported one", "Imported two"], before.undo + 4]);
});

test("a long list follows the playhead and the arrow keys", async () => {
  const app = await editor(Array.from({ length: 60 }, (_, at) => cue(at, at + 1, `Line ${at + 1}`)));
  const there = (line: number): boolean => app.layout(`label:Caption ${line}: Line ${line}`)?.clipped === false;
  expect([there(1), there(50)]).toEqual([true, false]);
  await obey(app, { type: "SEEK", frame: 54 });
  expect(there(50)).toBe(true);
  await app.press("label:Caption 50: Line 50");
  for (let step = 0; step < 6; step += 1) await app.keyboard.press("up");
  expect([there(44), (await state(app)).frame]).toEqual([true, 48]);
});

test("a full layer says there is no room for another caption", async () => {
  const app = await editor([cue(0, 60, "All of it")]);
  await app.press("label:Add caption");
  expect([app.shows("text:No room for a caption here"), cuesOf(await state(app)).length]).toEqual([true, 1]);
});
