import { host, mount, signal, Text, View } from "nsh";
import { AbsoluteFill, Composition } from "../../../../tsx/index.tsx";

import "../../../../tsx/preview.ts";
import { previewState } from "../../../../tsx/preview.ts";
import { setPreviewView } from "../../../../tsx/host";
import { StudioHostError } from "../../../../tsx/native-studio-host";
import { createStudioStore } from "../../../../tsx/native-studio-store";
import { useExactView } from "../../../../tsx/native-studio-stage-exact";
import { timelineOf } from "../../../../tsx/native-studio-timeline-model";
import { rowRenders } from "../../../../tsx/native-studio-stage-layers";
import { runStageCommand, StudioStage } from "../../../../tsx/native-studio-stage";
import { guidesOf, measurePicture, stageSettings, type StageSettings } from "../../../../tsx/native-studio-stage-view";
import type { StudioAction } from "../../../../tsx/native-studio-state";

type Asked = { frame: number; scale: number; layers: number };
type Waiting = { answer: (url: string) => void; refuse: (error: Error) => void };

const PIXEL = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
const store = createStudioStore(previewState, { load: false });
const settings = stageSettings(store);
const asked = signal<Asked[]>([]);
const sources = signal(0);
const renders = signal({ rows: 0, places: 0 });
const lead = signal(20);
const fault = signal<StudioHostError | null>(null);
const at = signal({ x: 0, y: 0 });
const waiting: Waiting[] = [];

const renderer = {
  sourcesVersion: sources,
  sourceError: fault,
  probe: async () => ({ kind: "image", width: 200, height: 100, duration: 0, hasAudio: false }),
  frame: (request: { frame: number; scale: number; document: { layers?: unknown[] } }, options?: { signal?: AbortSignal }) => {
    asked.set([...asked(), { frame: request.frame, scale: request.scale, layers: request.document.layers?.length ?? 0 }]);
    return new Promise((resolve, reject) => {
      waiting.push({ answer: (url) => resolve({ image: "", url, width: 1, height: 1 }), refuse: reject });
      options?.signal?.addEventListener("abort", () => reject(new StudioHostError("ERR_STALE", "stale")));
    });
  },
};

host.on("do", (data) => (data as StudioAction[]).forEach((action) => store.dispatch(action)));
host.on("at", (point) => at.set(point as { x: number; y: number }));
host.on("measured", (data) => {
  const { src, width, height } = data as { src: string; width: number; height: number };
  measurePicture(store, src, { width, height });
});
host.on("run", (id) => void runStageCommand(store, id as string));
host.on("set", (data) => {
  for (const [name, value] of Object.entries(data as Partial<Record<keyof StageSettings, unknown>>)) (settings[name as keyof StageSettings] as { set: (value: unknown) => void }).set(value);
});
host.on("answer", () => waiting.splice(0).forEach((item) => item.answer(PIXEL)));
host.on("refuse", (place) => waiting.splice(0).forEach((item) => item.refuse(new StudioHostError("ERR_SOURCE", "unexpected token", place as { file: string; line: number; column: number }))));
host.on("fault", (place) => fault.set(place === null ? null : new StudioHostError("ERR_SOURCE", "missing import", place as { file: string; line: number; column: number })));
host.on("sources", () => sources.set(sources() + 1));
host.on("play", (frames) => {
  for (let step = 0; step < (frames as number); step += 1) previewState.frame.set(previewState.frame() + 1);
});
host.on("count", () => Object.assign(rowRenders, { rows: 0, places: 0 }));
host.on("lead", (height) => lead.set(height as number));
host.on("solo", (id) => timelineOf(store).toggle(timelineOf(store).soloed, id as string));
host.on("report", () => renders.set({ ...rowRenders }));

const layers = () => Object.fromEntries(store.layers().map((layer) => [layer.id, layer]));
const readout = () =>
  JSON.stringify({
    layers: layers(),
    order: store.layers().map((layer) => layer.id),
    selection: store.selection(),
    tool: store.tool(),
    undo: store.ui().undoStack.length,
    group: store.ui().enteredGroup,
    zoom: store.zoom(),
    pan: store.pan(),
    playing: store.playing(),
    frame: store.player.frame(),
    guides: guidesOf(store),
    asked: asked(),
    renders: renders(),
    settings: Object.fromEntries(Object.entries(settings).map(([name, value]) => [name, (value as () => unknown)()])),
  });

function Harness() {
  const exact = useExactView(store, () => renderer as never);
  host.on("load", () => exact.pictures().forEach(exact.loaded));
  return (
    <View style={{ flex: 1 }}>
      <View style={{ flexDirection: "row", height: lead() }}>
        <View testID="chip-image" dragValue={{ kind: "media", path: "media/card.png", mediaKind: "image" }} style={{ width: 40, height: 20 }} />
        <View testID="chip-audio" dragValue={{ kind: "media", path: "media/bed.wav", mediaKind: "audio" }} style={{ width: 40, height: 20 }} />
      </View>
      <StudioStage store={store} host={renderer as never} exact={exact} style={{ height: 440 }} />
      <Text testID="state" style={{ numberOfLines: 1, height: 20 }}>{readout()}</Text>
    </View>
  );
}

setPreviewView(() => <Harness />);

mount(() => (
  <Composition id="main" width={640} height={360} fps={30} durationInFrames={60} component={() => (
    <AbsoluteFill style={{ backgroundColor: "#0b1220" }}>
      <View testID="at" style={{ position: "absolute", left: at().x - 1, top: at().y - 1, width: 2, height: 2 }} />
    </AbsoluteFill>
  )} />
));
