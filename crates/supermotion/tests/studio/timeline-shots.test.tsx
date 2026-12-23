import { open, test, type App } from "nsh/test";

const FOLDER = "/tmp/supermotion-timeline";

async function shot(app: App, name: string): Promise<void> {
  try {
    await app.screenshot(`${FOLDER}-${name}.png`);
  } catch (error) {
    if (!(error instanceof Error) || !/real platform/i.test(error.message)) throw error;
  }
}

async function rich(): Promise<App> {
  const app = await open("./timeline-rich.tsx", { width: 1280, height: 720, platform: "macos" });
  await app.press("label:Load rich");
  await app.drag("id:timeline-resize", { y: -230 });
  await app.press("label:Seek 100");
  const loaded = (): boolean => ["thumbnail media/logo.png", "film media/walk.mp4", "peaks media/song.mp3"].every((call) => app.accessibility("id:out-calls")?.name?.includes(call));
  await app.waitUntil(loaded);
  return app;
}

test("the timeline with media, a selection and marks", async () => {
  const app = await rich();
  await app.press("label:Marks 120 to 400");
  await app.press("id:clip-walk", { position: { x: 200, y: 8 } });
  await shot(app, "normal");
  await app.press("label:Tall");
  await app.press("label:Fold Intro");
  await shot(app, "tall");
  await app.press("label:Compact");
  await shot(app, "compact");
  await app.press("label:Tall");
  await app.press("label:Light");
  await app.press("id:clip-title", { position: { x: 100, y: 40 } });
  await shot(app, "light");
});

test("the keyframe lanes, a drag and the graph", async () => {
  const app = await rich();
  await app.press("label:Expand title");
  await app.press("label:Select every Position X keyframe");
  await shot(app, "keyframes");
  await app.press("label:Zoom in on the timeline");
  await app.press("label:Zoom in on the timeline");
  await app.press("label:Graph editor");
  await shot(app, "graph");
  await app.press("label:Graph: Speed");
  await shot(app, "graph-speed");
});
