import { expect, open, type App, type MenuEntry } from "nsh/test";

export type Point = { x: number; y: number };
export type Shot = {
  layers: Record<string, { name: string; kind: string; x: number; y: number; width: number; height: number; scaleX: number; scaleY: number; rotation: number; src: string | null; mask: { x: number; y: number; width: number; height: number; feather: number } | null; box: { radius: number; corners: { topLeft?: number; topRight?: number; bottomRight?: number; bottomLeft?: number } | null } | null; text: { text: string; maxWidth: number | null } | null; crop: { x: number; y: number } | null; keyframes: Record<string, { frame: number; value: number }[]>; caption?: { cues: { text: string }[] } | null; [key: string]: unknown }>;
  order: string[];
  selection: string[];
  tool: string;
  undo: number;
  group: string | null;
  zoom: number | "fit";
  pan: Point;
  playing: boolean;
  frame: number;
  guides: { x: number[]; y: number[] };
  asked: { frame: number; scale: number; layers: number }[];
  renders: { rows: number; places: number };
  settings: Record<string, unknown>;
};

export const wide = (more: object = {}): object => ({ from: 0, duration: 60, ...more });

const LEFT = 80;
const TOP = 40;
const BETWEEN_CLICKS = 600;

export const shape = (id: string, x: number, y: number, width: number, height: number, more: object = {}): object => ({ id, kind: "shape", shape: "rect", name: id, from: 0, duration: 60, x, y, width, height, fill: "#3366ff", ...more });

export async function stageApp(layers: object[] = [], more: object = {}): Promise<App> {
  const app = await open("./stage-view.tsx", { width: 800, height: 520, platform: "macos", clock: {} });
  await app.host.send("do", [
    { type: "LOAD_SIDECAR", json: { format: 2, compositions: { main: { layers, markers: [], ...more } } } },
    { type: "SET_ZOOM", zoom: 1 },
  ]);
  return app;
}

export const look = (app: App): Shot => JSON.parse(app.accessibility("id:state")?.name ?? "{}") as Shot;

export const onStage = (x: number, y: number): Point => ({ x: LEFT + x, y: TOP + y });

const press = (app: App, x: number, y: number): Promise<void> => app.press("id:stage", { position: onStage(x, y) });

export async function click(app: App, x: number, y: number): Promise<void> {
  await app.wait(BETWEEN_CLICKS);
  await press(app, x, y);
}

export async function doubleClick(app: App, x: number, y: number): Promise<void> {
  await click(app, x, y);
  await press(app, x, y);
}

export async function holding(app: App, keys: string, run: () => Promise<void>): Promise<void> {
  await app.keyboard.down(keys);
  try {
    await run();
  } finally {
    await app.keyboard.up(keys);
  }
}

export const boxOf = (app: App, id: string): number[] => {
  const { x, y, width, height } = look(app).layers[id];
  return [x, y, width, height].map((value) => Math.round(value * 100) / 100);
};

export const run = (app: App, id: string): Promise<void> => app.host.send("run", id);

export const labels = (entries: MenuEntry[] | null): string[] => (entries ?? []).map((entry) => entry.label);

export function placed(app: App): void {
  const [stage, frame] = [app.layout("id:stage"), app.layout("id:stage-frame")];
  expect([frame!.x - stage!.x, frame!.y - stage!.y, frame!.width]).toEqual([LEFT, TOP, 640]);
}

export type Held = { shift?: boolean; alt?: boolean; command?: boolean; hold?: boolean };

async function withKeys(app: App, keys: Held, run: () => Promise<void>): Promise<void> {
  const held = [keys.shift === true ? "shift" : "", keys.alt === true ? "alt" : "", keys.command === true ? "mod" : ""].filter((key) => key !== "").join("+");
  if (held === "") await run();
  else await holding(app, held, run);
}

export async function sweep(app: App, from: [number, number], to: [number, number], keys: Held = {}): Promise<void> {
  await app.host.send("at", { x: from[0], y: from[1] });
  const by = { x: to[0] - from[0], y: to[1] - from[1] };
  await withKeys(app, keys, () => (keys.hold === true ? app.dragAndHold("id:at", by) : app.drag("id:at", by)));
}

export const point = async (app: App, x: number, y: number): Promise<void> => {
  await app.host.send("at", { x, y });
  await app.hover("id:at");
};

export const contextMenu = async (app: App, x: number, y: number): Promise<void> => {
  await app.host.send("at", { x, y });
  await app.rightClick("id:at");
};
