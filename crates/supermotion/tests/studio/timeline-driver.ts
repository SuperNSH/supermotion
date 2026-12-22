import { open, type App } from "nsh/test";

const SCROLLBAR_ROOM = 8;

export type Move = { frames?: number; down?: number; keys?: string };

export const read = (app: App, id: string): string => app.accessibility(`id:out-${id}`)?.name ?? "";
export const clips = (app: App): Record<string, string> => Object.fromEntries(read(app, "clips").split(" ").map((item) => item.split(":")));
export const order = (app: App): string => Object.keys(clips(app)).join(" ");
export const chosen = (app: App): Record<string, any>[] => JSON.parse(read(app, "chosen"));

export async function rich(document = "Load rich"): Promise<App> {
  const app = await open("./timeline-rich.tsx", { width: 1280, height: 1000, platform: "macos", clock: {} });
  await app.press(`label:${document}`);
  await app.drag("id:timeline-resize", { y: -300 });
  return app;
}

export function view(app: App): { start: number; span: number } {
  const [start, span] = read(app, "view").split(",").map(Number);
  return { start, span };
}

export function px(app: App): number {
  return ((app.layout("id:ruler")?.width ?? 0) - SCROLLBAR_ROOM) / view(app).span;
}

export async function look(app: App, frame: number, span: number): Promise<void> {
  await app.clear("id:look");
  await app.type("id:look", `${frame},${span}`);
}

export async function click(app: App, row: string, frame: number, options: { down?: number; keys?: string } = {}): Promise<void> {
  const surface = app.count("id:graph") === 1 ? "id:graph" : "id:tracks";
  const [tracks, box] = [app.layout(surface), app.layout(`id:${row}`)];
  if (!tracks || !box) throw new Error(`no row ${row}`);
  if (options.keys !== undefined) await app.keyboard.down(options.keys);
  await app.press(surface, { position: { x: (frame - view(app).start) * px(app), y: box.y - tracks.y + (options.down ?? box.height / 2) } });
  if (options.keys !== undefined) await app.keyboard.up(options.keys);
}

export async function hold(app: App, selector: string, { frames = 0, down = 0 }: Move): Promise<void> {
  await app.dragAndHold(selector, { x: frames * px(app), y: down });
}

export async function drag(app: App, selector: string, move: Move): Promise<void> {
  if (move.keys !== undefined) await app.keyboard.down(move.keys);
  await hold(app, selector, move);
  await app.drop();
  if (move.keys !== undefined) await app.keyboard.up(move.keys);
}
