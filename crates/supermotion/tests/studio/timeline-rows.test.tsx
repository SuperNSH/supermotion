import { expect, test } from "nsh/test";

import * as S from "../../../../tsx/native-studio-state.ts";
import * as Rows from "../../../../tsx/native-studio-timeline-rows.ts";
import { StudioHostError } from "../../../../tsx/native-studio-host.ts";
import * as Media from "../../../../tsx/native-studio-timeline-media.ts";

function layer(id: string, rest: Partial<S.StudioLayer> = {}): S.StudioLayer {
  return { ...S.defaultLayer(rest.kind ?? "shape", "rect", 30), id, name: id, ...rest };
}

const TREE = [layer("a"), layer("deep", { parent: "in", from: 2 }), layer("in", { kind: "group", parent: "g", from: 5 }), layer("b", { parent: "g" }), layer("g", { kind: "group", from: 10, locked: true }), layer("c")];
const NONE: ReadonlySet<string> = new Set();
const SEQUENCES: Rows.BaseSpan[] = [{ from: 0, end: null, depth: 1 }];
const input = (rest: Partial<Rows.RowInput> = {}): Rows.RowInput => ({ layers: TREE, sequences: SEQUENCES, size: "compact", folded: NONE, expanded: NONE, ...rest });
const keys = (rows: readonly Rows.Row[]): string => rows.map((row) => row.key).join(" ");

test("rows run from the front layer to the back, each group above its layers, the composition last", () => {
  const rows = Rows.buildRows(input());
  expect(keys(rows)).toBe("c g b in deep a sequence-0 comp");
  const deep = rows[4] as Rows.LayerRow;
  expect([deep.depth, deep.origin, deep.locked]).toEqual([2, 15, true]);
  expect([rows[1].top, rows[1].height, Rows.rowsHeight(rows)]).toEqual([25, 24, 8 * 25 - 1]);
});

test("a folded group hides everything in it", () => {
  expect(keys(Rows.buildRows(input({ folded: new Set(["g"]) })))).toBe("c g a sequence-0 comp");
  expect(keys(Rows.buildRows(input({ folded: new Set(["in"]) })))).toBe("c g b in a sequence-0 comp");
});

test("an expanded layer adds a row per animated property, numbers before colours", () => {
  const keyed = layer("a", { keyframes: { opacity: [{ frame: 0, value: 1, easing: "linear" }], x: [{ frame: 0, value: 1, easing: "linear" }] }, colorKeyframes: { fill: [{ frame: 0, value: "#ffffff", easing: "linear" }] } });
  expect(keys(Rows.buildRows(input({ layers: [keyed], sequences: [], expanded: new Set(["a"]) })))).toBe("a a/x a/opacity a/fill comp");
});

test("a change to one layer keeps every other row the same object", () => {
  const rows = Rows.buildRows(input());
  const moved = TREE.map((item) => (item.id === "a" ? { ...item, from: 9 } : item));
  const next = Rows.buildRows(input({ layers: moved }), rows);
  expect(next.filter((row, index) => row !== rows[index]).map((row) => row.key)).toEqual(["a"]);
  expect(Rows.buildRows(input({ layers: moved }), next)).toBe(next);
});

test("only the rows in the window are given out, and a point finds its row", () => {
  const many = Array.from({ length: 1024 }, (_, index) => layer(`l${index}`));
  const rows = Rows.buildRows(input({ layers: many }));
  expect(keys(Rows.rowsWithin(rows, 1000, 1070))).toBe("l983 l982 l981");
  expect([Rows.rowAt(rows, 1001)?.key, Rows.rowAt(rows, -1), Rows.rowAt(rows, 1e9)]).toEqual(["l983", null, null]);
});

test("a drop goes in front of, behind or into what is under the pointer", () => {
  const rows = Rows.buildRows(input());
  const at = (y: number, moving = new Set(["c"])): unknown => {
    const place = Rows.dropPlace(rows, TREE, y, moving);
    return place === null ? null : [place.parent, place.index, place.y, place.into];
  };
  const top = (key: string): number => rows.find((row) => row.key === key)?.top ?? -1;
  expect(at(top("a") + 2)).toEqual([null, 1, top("a"), null]);
  expect(at(top("a") + 20)).toEqual([null, 0, top("sequence-0"), null]);
  expect(at(top("g") + 2)).toEqual([null, 2, top("g"), null]);
  expect(at(top("g") + 12)).toEqual(["g", 2, top("b"), "g"]);
  expect(at(top("b") + 20)).toEqual(["g", 1, top("in"), null]);
  expect(at(1e6)).toEqual([null, 0, top("sequence-0"), null]);
  expect(at(top("c") + 2)).toBeNull();
});

const SPAN: Media.StripSpan = { time: 2, perPx: 0.01, width: 300, offset: 0, loopFrom: 0, loopLength: null };

test("strips are asked for in fixed chunks, so a scroll reuses what is loaded", () => {
  const film = Media.filmChunks("a.mp4", SPAN, 40, 48);
  expect(film.map(({ from, to, count }) => [from, to, count])).toEqual([[0, 4, 16], [4, 8, 16]]);
  expect(Media.filmChunks("a.mp4", { ...SPAN, time: 2.3 }, 40, 48).map(({ key }) => key)).toEqual(film.map(({ key }) => key));
  const peaks = Media.peakChunks("a.mp4", SPAN);
  expect([Media.peakRate(SPAN), peaks.map(({ from, to, count }) => [from, to, count])]).toEqual([64, [[0, 8, 512]]]);
});

test("a looped source starts again after its end", () => {
  const looped = { ...SPAN, time: 1, loopFrom: 1, loopLength: 2 };
  expect([0, 100, 199, 200, 350].map((x) => Math.round(Media.sourceTime(looped, x) * 100) / 100)).toEqual([1, 2, 2.99, 1, 2.5]);
});

test("strips load a few at a time and once each, one that left the view is dropped, and a lost ffmpeg is named", async () => {
  const asked: number[] = [];
  let running = 0;
  let most = 0;
  let tools = true;
  const cache = new Media.StripCache();
  const host = {
    filmstrip: async ({ from }: { from: number }) => {
      if (!tools) throw new StudioHostError("ERR_HOST_NO_FFMPEG", "no ffmpeg");
      asked.push(from);
      running += 1;
      most = Math.max(most, running);
      await new Promise((done) => setTimeout(done, 0));
      running -= 1;
      return { image: "a", url: "file:///a.png", columns: 16, width: 10, height: 10 };
    },
  };
  cache.host.set(host as never);
  const chunk = (from: number) => ({ key: `film/a/48/4/${from}`, from, to: from + 4, count: 16 });
  const want = (list: number[]): void => cache.want(host, list.map((from) => cache.filmAsk("a", chunk(from), 48)));
  want([0, 4, 8]);
  want([4, 8, 12, 16, 20, 24]);
  const settled = async (from: number): Promise<Media.StripState<unknown>> => {
    while (cache.film("a", chunk(from), 48).status === "loading") await new Promise((done) => setTimeout(done, 1));
    return cache.film("a", chunk(from), 48);
  };
  for (const from of [4, 8, 12, 16, 20, 24]) expect((await settled(from)).status).toBe("ready");
  expect([asked.join(), most]).toEqual(["4,8,12,16,20,24", 4]);
  tools = false;
  want([4, 8, 28]);
  expect(await settled(28)).toEqual({ status: "failed", code: "ERR_HOST_NO_FFMPEG" });
  expect(asked.length, "what is loaded stays").toBe(6);
});
