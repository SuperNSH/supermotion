import { open, type App, type WorkCounts } from "nsh/test";

import type { StudioAction, StudioLayer, StudioMarker } from "../../../../tsx/native-studio-state";

export type Report = {
  layers: StudioLayer[];
  markers: StudioMarker[];
  props: Record<string, unknown> | null;
  frame: number;
  playing: boolean;
  selection: string[];
  undo: number;
  last: string | null;
  styles: string | null;
  frameReads: number;
};
export type Order = StudioAction | { do: string; [key: string]: unknown };

export async function inspector(size: { width?: number; height?: number } = {}): Promise<App> {
  return open("./inspector-panel.tsx", { width: size.width ?? 700, height: size.height ?? 900, platform: "macos" });
}

export async function tell(app: App, ...orders: Order[]): Promise<void> {
  await app.type("id:orders", JSON.stringify(orders));
}

export async function obey(app: App, ...orders: Order[]): Promise<Report> {
  if (orders.length > 0) await tell(app, ...orders);
  await app.press("label:Obey");
  return JSON.parse(app.accessibility("id:report")?.name ?? "{}") as Report;
}

export const state = (app: App): Promise<Report> => obey(app);

export async function atRest(app: App): Promise<WorkCounts> {
  let last = app.workCounts();
  for (let look = 0; look < 80; look++) {
    await app.wait(250);
    const now = app.workCounts();
    if (JSON.stringify(now) === JSON.stringify(last)) return now;
    last = now;
  }
  throw new Error("the window was still working after 20 s");
}

export function layerOf(report: Report, id = "layer-1"): StudioLayer {
  const layer = report.layers.find((item) => item.id === id);
  if (layer === undefined) throw new Error(`no layer ${id} in the report`);
  return layer;
}

export async function enter(app: App, id: string, text: string): Promise<void> {
  await app.press(`id:${id}`);
  await app.clear(`id:${id}-input`);
  await app.type(`id:${id}-input`, text);
  await app.submit(`id:${id}-input`);
}

export const shown = (app: App, id: string): string | null | undefined => app.accessibility(`id:${id}`)?.value;

export const load = (...layers: Record<string, unknown>[]): Order => ({ type: "LOAD_SIDECAR", json: { format: 2, compositions: { main: { layers, markers: [] } } } });
export const select = (...ids: string[]): Order => ({ type: "SELECT_LAYERS", ids });

const BOX = { from: 0, duration: 60, x: 40, y: 30, width: 100, height: 60 };
export const text = (id: string, rest: Record<string, unknown> = {}): Record<string, unknown> => ({ ...BOX, id, name: id, kind: "text", text: "Make it move", ...rest });
export const shape = (id: string, rest: Record<string, unknown> = {}): Record<string, unknown> => ({ ...BOX, id, name: id, kind: "shape", fill: "#ff0000", ...rest });

export async function choose(app: App, id: string, option: string): Promise<void> {
  await app.press(`id:${id}`);
  const nth = app.count(`text:${option}`) > 1 ? " >> nth=1" : "";
  await app.press(`text:${option}${nth}`);
}

export async function shot(app: App, path: string): Promise<void> {
  try {
    await app.screenshot(path);
  } catch (error) {
    if (!(error instanceof Error) || !/real platform/i.test(error.message)) throw error;
  }
}
