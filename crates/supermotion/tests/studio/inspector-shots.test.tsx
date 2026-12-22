import { expect, test, type App } from "nsh/test";

import { inspector, obey, shot, type Order } from "./inspector-driver.ts";

const OUT = "/tmp/supermotion-inspector";
const base = { from: 0, duration: 60, x: 40, y: 30, width: 160, height: 60 };
const text = { ...base, id: "t", name: "Headline", kind: "text", text: "Make it move" };

const load = (...layers: Record<string, unknown>[]): Order => ({ type: "LOAD_SIDECAR", json: { format: 2, compositions: { main: { layers, markers: [{ frame: 12, label: "Intro", color: "green" }] } } } });

const shape = { ...base, id: "s", name: "Panel", kind: "shape", shape: "rect", fill: { angle: 45, stops: [{ at: 0, color: "#4f8cff" }, { at: 1, color: "#f5b541" }] }, stroke: "#ffffff", strokeWidth: 2, shadow: { color: "#00000080", x: 0, y: 4, blur: 12 }, filters: { brightness: 1.2, saturate: 0.5 }, mask: { shape: "ellipse", x: 0, y: 0, width: 1, height: 1, feather: 10 } };
const badge = { ...base, id: "b", name: "New", kind: "badge", text: "NEW", fill: "#34d399", y: 100 };
const image = { ...base, id: "i", name: "Skyline", kind: "image", src: "media/skyline.png" };
const video = { ...base, id: "v", name: "Walk", kind: "video", src: "media/walk.mp4" };
const audio = { id: "a", name: "Theme", kind: "audio", from: 0, duration: 60, src: "media/theme.wav" };
const cues = [{ from: 0, to: 18, text: "Welcome to the show" }, { from: 20, to: 38, text: "We build it in TSX" }, { from: 40, to: 58, text: "and render it headless" }];
const caption = { ...base, id: "c", name: "Subtitles", kind: "caption", cues };
const keys = [{ frame: 0, value: 10, easing: "linear" }, { frame: 20, value: 90, easing: "easeOut" }, { frame: 45, value: 40, easing: "spring" }];
const moving = { ...text, keyframes: { x: keys, opacity: [{ frame: 0, value: 0, easing: "linear" }, { frame: 12, value: 1, easing: "linear" }] }, transitionIn: { kind: "slideUp", duration: 12, easing: "easeOut" }, textAnimation: { in: { kind: "rise", unit: "word", duration: 10, stagger: 3, easing: "easeOut" } } };
const group = { ...base, id: "g", name: "Lower third", kind: "group" };
const select = (...ids: string[]): Order => ({ type: "SELECT_LAYERS", ids });
const tab = (name: string): Order => ({ type: "SET_TAB", tab: name } as Order);

const press = (...ids: string[]) => async (app: App): Promise<void> => {
  for (const id of ids) await app.press(id);
};

const SCENES: [name: string, orders: Order[], height?: number, steps?: (app: App) => Promise<void>][] = [
  ["composition", [load(text)]],
  ["text", [load(text), select("t")], 1500],
  ["shape", [load(shape), select("s")], 1900],
  ["several", [load(shape, badge, { ...text, fontSize: 30 }), select("s", "b", "t")], 1900],
  ["image", [load(image), select("i")], 1500],
  ["video", [load(video), select("v")], 1700],
  ["audio", [load(audio), select("a")], 700],
  ["captions", [load(caption), select("c"), { type: "SEEK", frame: 24 }], 1300],
  ["group", [load({ ...text, parent: "g" }, group), select("g")], 1100],
  ["motion", [load(moving), select("t"), tab("animate"), { type: "SEEK", frame: 20 }], 1200],
  ["motion-several", [load(moving, badge), select("t", "b"), tab("animate")], 1100],
  ["layers", [load(shape, badge, { ...text, parent: "g", label: "violet" }, group, { ...image, visible: false }, { ...video, locked: true }), select("b"), tab("layers")], 700],
  ["project", [load(shape), tab("project")], 900],
  ["locked", [load({ ...shape, locked: true }), select("s")], 1000],
  ["curve", [load(moving), select("t"), tab("animate")], 1200, press("id:section-inspector-loop", "label:Edit in easing curve")],
  ["effects", [load(shape), select("s")], 2300, press("id:section-inspector-filters", "id:section-inspector-mask", "id:section-inspector-shadow")],
  ["fonts", [load(text), select("t")], 1000, press("id:inspector-font-family")],
  ["color", [load(badge), select("b")], 1000, press("id:inspector-fill")],
  ["presets", [load(text), select("t")], 1700, press("id:section-inspector-presets", "label:Save as preset")],
  ["search", [load(shape), select("s")], 600, (app) => app.type("id:inspector-search", "radius")],
];

for (const [name, orders, height, steps] of SCENES) {
  for (const theme of ["dark", "light"]) {
    test(`${name} in ${theme}`, async () => {
      const app = await inspector({ height: height ?? 1000 });
      const seen = await obey(app, { do: "theme", name: theme }, ...orders);
      expect(seen.layers.length, "the scene loaded").toBeGreaterThan(0);
      await steps?.(app);
      await shot(app, `${OUT}-${name}-${theme}.png`);
    });
  }
}
