import { keymap, mount, signal, Text, untracked, View } from "nsh";
import { Button } from "nsh/base";
import { AbsoluteFill, Composition, Schema, Sequence } from "../../../../tsx/index.tsx";

import "../../../../tsx/preview.ts";
import { setPreviewView } from "../../../../tsx/host";
import type { HostMediaFile } from "../../../../tsx/native-studio-host";
import { appOf } from "../../../../tsx/native-studio-app";
import { RightPanel } from "../../../../tsx/native-studio-side-panels";
import { setInspectorHost } from "../../../../tsx/native-studio-inspector-files";
import { inspectorSession } from "../../../../tsx/native-studio-inspector-session";
import { openStyles } from "../../../../tsx/native-studio-inspector-presets";
import { stagedEntries } from "../../../../tsx/native-studio-props";
import { studioTheme, TextField, ToastHost, UI, type ThemeName } from "../../../../tsx/native-studio-kit";
import { CompositionStage } from "../../../../tsx/player.tsx";
import { previewState } from "../../../../tsx/preview.ts";
import type { StudioAction } from "../../../../tsx/native-studio-state";
import { createStudioStore, type StudioStore } from "../../../../tsx/native-studio-store";

type Order = StudioAction | { do: "theme"; name: ThemeName } | { do: "many"; count: number } | { do: "play"; frames: number } | { do: "styles"; text: string } | { do: "hold" | "move"; x: number };

const base = createStudioStore(previewState, { load: false });
let frameReads = 0;
const store: StudioStore = {
  ...base,
  frame: () => {
    frameReads += 1;
    return base.frame();
  },
};
const report = signal("{}");
const script = signal("");
const FILES: HostMediaFile[] = [
  { path: "media/skyline.png", kind: "image", bytes: 10, modified: 1 },
  { path: "media/portrait.png", kind: "image", bytes: 10, modified: 1 },
  { path: "media/walk.mp4", kind: "video", bytes: 10, modified: 1 },
  { path: "media/theme.wav", kind: "audio", bytes: 10, modified: 1 },
  { path: "captions/intro.srt", kind: "captions", bytes: 10, modified: 1 },
];
let stylesFile: string | null = null;

setInspectorHost(store, {
  mediaVersion: () => 0,
  listMedia: () => Promise.resolve(FILES),
  probe: () => Promise.resolve({ kind: "audio", seconds: 4 }),
  waveform: ({ buckets }) => Promise.resolve(Array.from({ length: buckets }, (_, index) => (index === 7 ? 0.25 : 0.1))),
  captions: () => Promise.resolve([{ from: 0, to: 20, text: "Imported one" }, { from: 24, to: 50, text: "Imported two" }]),
});
const styleFiles = { read: () => Promise.resolve(stylesFile), write: (text: string) => Promise.resolve(void (stylesFile = text)) };
openStyles(store, styleFiles);

function manyLayers(count: number): Record<string, unknown>[] {
  return Array.from({ length: count }, (_, index) => ({ id: `l${index}`, name: `Layer ${index}`, kind: "shape", from: 0, duration: 60, x: index % 300, y: index % 170, width: 40, height: 30, fill: "#4f8cff" }));
}

const held = inspectorSession(store).step("Held");

function obey(order: Order): void {
  if (!("do" in order)) store.dispatch(order);
  else if (order.do === "theme") studioTheme.set(order.name);
  else if (order.do === "many") store.dispatch({ type: "LOAD_SIDECAR", json: { format: 2, compositions: { main: { layers: manyLayers(order.count), markers: [] } } } });
  else if (order.do === "hold" || order.do === "move") {
    if (order.do === "hold") held.onBegin?.();
    held.run(() => inspectorSession(store).patch({ x: order.x }));
  } else if (order.do === "styles") {
    stylesFile = order.text;
    openStyles(store, styleFiles);
  } else for (let step = 0; step < order.frames; step += 1) previewState.frame.set(untracked(previewState.frame) + 1);
}

function summary(): string {
  const { documents, activeCompId, frame, selectedIds, undoStack, playing } = untracked(store.state);
  const document = documents[activeCompId ?? ""];
  const chosen = new Set(selectedIds);
  return JSON.stringify({
    layers: document?.layers.filter((layer) => chosen.has(layer.id) || document.layers.length < 20),
    markers: document?.markers,
    props: document?.props ?? null,
    frame,
    playing,
    selection: selectedIds,
    undo: undoStack.length,
    last: untracked(store.history).labels[0] ?? null,
    styles: stylesFile,
    frameReads,
  });
}

function obeyScript(): void {
  const orders = JSON.parse(script() === "" ? "[]" : script()) as Order[];
  script.set("");
  for (const order of orders) obey(order);
  report.set(summary());
}

keymap.bind("mod+j", obeyScript, { when: "always", forFocus: true, overFocused: true });

const props = Schema.object({
  title: Schema.string({ maxLength: 12, default: "Hello", description: "Shown in the middle" }),
  note: Schema.optional(Schema.textarea({ rows: 2 })),
  accentColor: Schema.color({ default: "#7aa2ff" }),
  rows: Schema.number({ min: 1, max: 6, integer: true, default: 3 }),
  tone: Schema.enum(["calm", "bold"], { default: "calm" }),
  captions: Schema.boolean({ default: true }),
  tags: Schema.array(Schema.string({ maxLength: 8 }), { maxItems: 3, default: ["one", "two"] }),
  speaker: Schema.object({ name: Schema.string({ default: "Ada" }), age: Schema.number({ default: 36 }) }, { default: { name: "Ada", age: 36 } }),
});

function Scene(scene: ReturnType<typeof props.parse>) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1220" }}>
      <Text testID="scene-title" style={{ color: scene.accentColor }}>{scene.title}</Text>
      <Sequence from={20} durationInFrames={20} name="scene-two">
        <AbsoluteFill />
      </Sequence>
    </AbsoluteFill>
  );
}

setPreviewView(() => {
  const stages = stagedEntries(store);
  return (
    <View style={{ flex: 1, flexDirection: "row", backgroundColor: UI.base }}>
      <View style={{ flexGrow: 1, flexShrink: 1, padding: 8, gap: 8 }}>
        <View style={{ height: 180 }}>
          <Each of={stages()}>{(entry) => <CompositionStage entry={entry()} frame={previewState.frame} />}</Each>
        </View>
        <View style={{ flexDirection: "row", height: 28 }}>
          <TextField label="Orders" testID="orders" value={script} onChange={(text) => script.set(text)} />
        </View>
        <Button
          accessibilityLabel="Obey"
          onPress={obeyScript}
          style={{ height: 28 }}
        >
          <Text>Obey</Text>
        </Button>
        <Text testID="report" style={{ color: UI.textTertiary, fontSize: 9, numberOfLines: 2 }}>{report()}</Text>
      </View>
      <RightPanel app={appOf(store)} style={{ width: 304, borderLeftWidth: 1, borderLeftColor: UI.line }} />
      <ToastHost />
    </View>
  );
});

mount(() => (
  <>
    <Composition id="main" width={320} height={180} fps={30} durationInFrames={60} background="#0b1220" schema={props} component={Scene} />
    <Composition id="plain" width={1080} height={1920} fps={24} durationInFrames={48} defaultProps={{ caption: "Plain", size: 4 }} component={() => <AbsoluteFill />} />
  </>
));
