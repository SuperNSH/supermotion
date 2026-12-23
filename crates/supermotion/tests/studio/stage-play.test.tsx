import { expect, test } from "nsh/test";
import { contrast } from "./contrast";
import { whyMissing } from "../../../../tsx/native-studio-stage-media";
import { look, shape, stageApp, sweep, wide } from "./stage-drive";

const MANY = Array.from({ length: 300 }, (_, index) => shape(`s${index}`, (index % 20) * 32, Math.floor(index / 20) * 24, 28, 20));

test("dragging one of 300 layers places that layer alone and rebuilds no row", async () => {
  const app = await stageApp(MANY);
  await app.host.send("count");
  await sweep(app, [40, 34], [90, 60], { command: true });
  await app.host.send("report");
  const { rows, places } = look(app).renders;
  expect([rows, places > 0, places < 40, look(app).undo]).toEqual([0, true, true, 1]);
});

test("a playing frame wakes only the layers that move in it", async () => {
  const still = MANY.slice(0, 299);
  const app = await stageApp([...still, shape("mover", 0, 0, 20, 20, { keyframes: { x: [{ frame: 0, value: 0, easing: "linear" }, { frame: 50, value: 500, easing: "linear" }] } })]);
  await app.host.send("count");
  await app.host.send("play", 10);
  await app.host.send("report");
  expect(look(app).renders).toEqual({ rows: 0, places: 10 });
});

test("quarter resolution redraws every fourth frame while playing", async () => {
  const app = await stageApp([shape("mover", 0, 0, 20, 20, { keyframes: { x: [{ frame: 0, value: 0, easing: "linear" }, { frame: 50, value: 500, easing: "linear" }] } })]);
  const left = (): number => Math.round(app.layout("id:overlay-mover")!.x - app.layout("id:stage-frame")!.x);
  await app.host.send("set", { quality: 0.25 });
  await app.host.send("do", [{ type: "SEEK", frame: 6 }]);
  expect(left(), "a paused stage shows its own frame").toBe(60);
  app.clock.pause();
  await app.host.send("do", [{ type: "PLAY" }]);
  await app.host.send("play", 1);
  expect([look(app).frame, left()]).toEqual([7, 40]);
  await app.host.send("play", 1);
  expect([look(app).frame, left()]).toEqual([8, 80]);
});

test("sound layers play at the playhead with their volume and speed, and stop with the player", async () => {
  const app = await stageApp([
    wide({ id: "bed", kind: "audio", name: "bed", src: "media/bed.wav", volume: 0.5, rate: 1.5 }),
    wide({ id: "off", kind: "audio", name: "off", src: "media/off.wav", from: 40, duration: 20 }),
  ]);
  expect(app.audio()).toEqual([]);
  app.clock.pause();
  await app.host.send("do", [{ type: "SEEK", frame: 10 }, { type: "PLAY" }]);
  const calls = app.audio().filter((call) => call.src.includes("bed"));
  expect([calls.some((call) => call.command === "resume"), calls.some((call) => call.rate === 1.5), calls.some((call) => call.volume === 0.5), app.audio().some((call) => call.src.includes("off"))]).toEqual([true, true, true, false]);
  expect(calls.find((call) => call.command === "seek")?.position).toBe(0.5);
  await app.host.send("do", [{ type: "PAUSE" }]);
  expect(app.audio().filter((call) => call.src.includes("bed")).at(-1)?.command).toBe("pause");
});

test("a soloed layer is the only one heard, and a muted layer is silent", async () => {
  const app = await stageApp([
    wide({ id: "bed", kind: "audio", name: "bed", src: "media/bed.wav" }),
    wide({ id: "voice", kind: "audio", name: "voice", src: "media/voice.wav" }),
    wide({ id: "off", kind: "audio", name: "off", src: "media/off.wav", muted: true }),
    wide({ id: "clip", kind: "video", name: "clip", src: "media/clip.mp4", x: 0, y: 0, width: 64, height: 36 }),
  ]);
  const volume = (name: string): number | null | undefined => app.audio().filter((call) => call.src.includes(name) && call.volume !== undefined && call.volume !== null).at(-1)?.volume;
  app.clock.pause();
  await app.host.send("do", [{ type: "SEEK", frame: 10 }, { type: "PLAY" }]);
  expect([volume("bed"), volume("voice"), volume("off") ?? 0]).toEqual([1, 1, 0]);
  await app.host.send("solo", "voice");
  expect([volume("bed"), volume("voice")]).toEqual([0, 1]);
  await app.host.send("solo", "voice");
  expect(volume("bed")).toBe(1);
});

test("the preview follows a fade in", async () => {
  const app = await stageApp([wide({ id: "bed", kind: "audio", name: "bed", src: "media/bed.wav", fadeIn: 20 })]);
  app.clock.pause();
  await app.host.send("do", [{ type: "SEEK", frame: 10 }, { type: "PLAY" }]);
  const volumes = (): number[] => app.audio().flatMap((call) => (call.volume === undefined || call.volume === null ? [] : [call.volume]));
  const at10 = volumes().at(-1)!;
  await app.host.send("play", 5);
  const at15 = volumes().at(-1)!;
  expect([at10 > 0.3 && at10 < 0.7, at15 > at10, at15 < 1]).toEqual([true, true, true]);
});

test("a file that cannot be read shows a placeholder with its name", async () => {
  const app = await stageApp([wide({ id: "pic", kind: "image", name: "pic", src: "media/gone.png", x: 100, y: 100, width: 200, height: 160 })]);
  await app.failImages("asset:/media/gone.png");
  expect([app.count("id:overlay-missing-pic"), app.texts().includes("Media missing"), app.texts().includes("gone.png")]).toEqual([1, true, true]);
  expect(app.shows("text:The file is not where the project expects it. Relink it in the Media panel.")).toBe(true);
  const surface = app.viewStyle("id:overlay-missing-pic")!.backgroundColor!;
  for (const words of app.texts().slice(app.texts().indexOf("Media missing"), app.texts().indexOf("gone.png") + 2)) {
    const { color, fontSize } = app.spanStyle(`id:overlay-missing-pic >> text:${words} >> nth=0`);
    expect([contrast(color, surface) >= 4.5, fontSize >= 12], `${words}: ${color} at ${fontSize}`).toEqual([true, true]);
  }
});

test("a missing file is named in plain words, and any other failure keeps its own", () => {
  expect(whyMissing("The requested URL was not found on this server.")).toBe(whyMissing("failed to load asset:/a.png"));
  expect(whyMissing("the codec av01 is not supported")).toBe("the codec av01 is not supported");
});

test("static clips enter, fade and leave cleanly across single steps, backward seeks and long jumps", async () => {
  const app = await stageApp([
    { ...shape("plain", 20, 20, 40, 40), from: 10, duration: 20 },
    { ...shape("fading", 80, 20, 40, 40), from: 15, duration: 30, transitionIn: { kind: "fade", duration: 10, delay: 0, easing: "linear" }, transitionOut: { kind: "fade", duration: 10, delay: 0, easing: "linear" } },
  ]);
  const seen = (): [number, number] => [app.count("id:overlay-plain"), app.count("id:overlay-fading")];
  expect(seen()).toEqual([0, 0]);
  await app.host.send("do", [{ type: "SEEK", frame: 10 }]);
  expect(seen()).toEqual([1, 0]);
  await app.host.send("do", [{ type: "SEEK", frame: 20 }]);
  expect(seen()).toEqual([1, 1]);
  const midOpacity = app.viewStyle("id:overlay-fading")?.opacity ?? 0;
  expect(midOpacity > 0.3 && midOpacity < 0.7).toBe(true);
  await app.host.send("do", [{ type: "SEEK", frame: 40 }]);
  expect(seen()).toEqual([0, 1]);
  await app.host.send("do", [{ type: "SEEK", frame: 50 }]);
  expect(seen()).toEqual([0, 0]);
  await app.host.send("do", [{ type: "SEEK", frame: 12 }]);
  expect(seen()).toEqual([1, 0]);
  await app.host.send("do", [{ type: "SEEK", frame: 5 }]);
  expect(seen()).toEqual([0, 0]);
});
