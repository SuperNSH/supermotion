import { mount, signal, Text, untracked, View } from "nsh";
import { Button, Input } from "nsh/base";

import "../../../../tsx/preview.ts";
import { AbsoluteFill, Composition } from "../../../../tsx/index.tsx";
import { setPreviewView } from "../../../../tsx/host";
import { StudioHostError } from "../../../../tsx/native-studio-host.ts";
import { defaultLayer, type StudioDocument, type StudioKind, type StudioLayer } from "../../../../tsx/native-studio-state.ts";
import { createStudioStore, type StudioStore } from "../../../../tsx/native-studio-store.ts";
import { StudioTimeline } from "../../../../tsx/native-studio-timeline.tsx";
import { studioTimelineCommands } from "../../../../tsx/native-studio-timeline-commands.ts";
import { timelineOf, timelineRowSize, type MediaHost } from "../../../../tsx/native-studio-timeline-model.ts";
import { bindCommands, studioTheme } from "../../../../tsx/native-studio-kit.tsx";
import { previewState } from "../../../../tsx/preview.ts";

const FRAMES = 600;
const TILE = { width: 171, height: 96 };

function sheet(from: number, to: number, count: number): string {
  const tiles = Array.from({ length: count }, (_, index) => {
    const time = from + ((index + 0.5) * (to - from)) / count;
    const hue = Math.round(200 + time * 9) % 360;
    const x = index * TILE.width;
    return `<rect x="${x}" width="171" height="96" fill="hsl(${hue},45%,38%)"/><circle cx="${x + 30 + ((time * 14) % 110)}" cy="52" r="20" fill="hsl(${(hue + 40) % 360},70%,72%)"/><rect x="${x}" y="76" width="171" height="20" fill="hsl(${hue},40%,22%)"/>`;
  });
  return `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="${count * TILE.width}" height="96">${tiles.join("")}</svg>`)}`;
}

const asked = signal<string[]>([]);
const FILES: Record<string, { seconds?: number; hasAudio?: boolean }> = { "media/walk.mp4": { seconds: 14, hasAudio: true }, "media/silent.mp4": { seconds: 6, hasAudio: false }, "media/song.mp3": { seconds: 40, hasAudio: true }, "media/logo.png": {} };

function known(path: string): void {
  if (FILES[path] === undefined) throw new StudioHostError("ERR_HOST_NOT_FOUND", `no ${path}`);
}

const host: MediaHost = {
  status: () => ({ state: "ready", message: null, ffmpeg: true }),
  mediaVersion: () => 0,
  probe: async (path) => {
    asked.set([...untracked(asked), `probe ${path}`]);
    known(path);
    const kind = path.endsWith(".mp3") ? "audio" : path.endsWith(".png") ? "image" : "video";
    return { kind, ...(kind === "audio" ? {} : { width: 1920, height: 1080 }), ...FILES[path] };
  },
  thumbnail: async (path) => {
    asked.set([...untracked(asked), `thumbnail ${path}`]);
    known(path);
    return { image: path, url: sheet(3, 4, 1) };
  },
  filmstrip: async ({ path, from, to, count }) => {
    asked.set([...untracked(asked), `film ${path} ${from}-${to}`]);
    known(path);
    return { image: path, url: sheet(from, to, count), columns: count, ...TILE };
  },
  waveform: async ({ path, from, to, buckets }) => {
    asked.set([...untracked(asked), `peaks ${path} ${from}-${to}`]);
    known(path);
    return Array.from({ length: buckets }, (_, index) => {
      const time = from + ((index + 0.5) * (to - from)) / buckets;
      return Math.min(1, Math.abs(Math.sin(time * 7) * Math.sin(time * 1.3) * 0.8) + 0.12 * Math.abs(Math.sin(time * 91)));
    });
  },
  captions: async () => [{ from: 0, to: 30, text: "One" }, { from: 40, to: 90, text: "Two" }],
};

let made = 0;
function layer(kind: StudioKind, id: string, from: number, duration: number, rest: Partial<StudioLayer> = {}): StudioLayer {
  made += 1;
  return { ...defaultLayer(kind, "rect", 30), id, name: id[0].toUpperCase() + id.slice(1), from, duration, ...rest };
}

function media(id: string, kind: "video" | "audio", src: string, from: number, duration: number, patch: Partial<NonNullable<StudioLayer["media"]>> = {}, rest: Partial<StudioLayer> = {}): StudioLayer {
  const base = layer(kind, id, from, duration, { src, ...rest });
  return { ...base, media: { ...(base.media as NonNullable<StudioLayer["media"]>), ...patch } };
}

function rich(): StudioDocument {
  const caption = layer("caption", "captions", 60, 300);
  const title = layer("text", "title", 40, 150, {
    label: "blue",
    transitionIn: { kind: "fade", duration: 20, delay: 0, easing: "easeOut" },
    transitionOut: { kind: "slideUp", duration: 16, delay: 0, easing: "easeIn" },
    keyframes: { x: [{ frame: 0, value: 100, easing: "easeOut" }, { frame: 60, value: 420, easing: "cubic-bezier(0.65, 0, 0.35, 1)" }, { frame: 120, value: 260, easing: "linear" }], opacity: [{ frame: 0, value: 0, easing: "easeInOut" }, { frame: 30, value: 1, easing: "linear" }] },
    colorKeyframes: { color: [{ frame: 10, value: "#ffcc00", easing: "linear" }, { frame: 90, value: "#33aaff", easing: "linear" }] },
  });
  return {
    layers: [
      media("song", "audio", "media/song.mp3", 0, 600, { volume: 0.8, fadeIn: 45, fadeOut: 60 }),
      media("walk", "video", "media/walk.mp4", 0, 240, { trim: 1 }),
      media("city", "video", "media/walk.mp4", 240, 180, { trim: 6, rate: 1.5 }),
      media("lost", "video", "media/lost.mp4", 440, 120),
      layer("image", "logo", 420, 180, { src: "media/logo.png" }),
      layer("shape", "card", 0, 90, { parent: "intro" }),
      layer("badge", "tag", 20, 60, { parent: "intro" }),
      layer("group", "intro", 200, 160, { label: "green" }),
      title,
      { ...caption, caption: { ...(caption.caption as NonNullable<StudioLayer["caption"]>), cues: [{ from: 0, to: 60, text: "Every edit is one step" }, { from: 66, to: 130, text: "Drag, trim and slip" }, { from: 140, to: 290, text: "And undo takes it back" }] } },
    ],
    markers: [{ frame: 90, label: "Marker 1" }, { frame: 300, label: "Chorus", color: "violet" }],
  };
}

function many(count: number): StudioDocument {
  const kinds: StudioKind[] = ["text", "shape", "badge"];
  return { layers: Array.from({ length: count }, (_, index) => layer(kinds[index % 3], `l${index}`, (index * 37) % 500, 60 + ((index * 13) % 40), { keyframes: { x: [{ frame: 0, value: 0, easing: "linear" }, { frame: 20, value: 9, easing: "linear" }] } })), markers: [] };
}

function clip({ id, from, duration, parent }: StudioLayer): string {
  return `${id}:${from}+${duration}${parent === null ? "" : `@${parent}`}`;
}

function describe(store: StudioStore): Record<string, () => string> {
  return {
    clips: () => store.layers().map(clip).join(" "),
    selection: () => store.selection().join(","),
    keys: () => store.ui().selectedKeyframes.map(({ id, prop, frame }) => `${id}/${prop}/${frame}`).join(","),
    undo: () => String(store.state().undoStack.length),
    frame: () => String(store.frame()),
    marks: () => `${store.ui().inFrame ?? ""}-${store.ui().outFrame ?? ""}`,
    markers: () => store.markers().map((marker) => `${marker.frame}:${marker.label}`).join(","),
    chosen: () => JSON.stringify(store.selected().map(({ name, src, label, visible, locked, opacity, media: sound, transitionIn, transitionOut, keyframes }) => ({ name, src, label, visible, locked, opacity, media: sound, transitionIn, transitionOut, keyframes }))),
    calls: () => asked().join("|"),
    view: () => `${timelineOf(store).view().start},${timelineOf(store).view().span}`,
    solo: () => store.layers().filter((item) => timelineOf(store).audible(item)).map(({ id }) => id).join(","),
  };
}

function Harness() {
  const store = createStudioStore(previewState, { load: false });
  const tl = timelineOf(store);
  const load = (document: StudioDocument): void => store.dispatch({ type: "LOAD_SIDECAR", format: 2, documents: { main: document } });
  const buttons: Record<string, () => void> = {
    "Load rich": () => load(rich()),
    "Load 300": () => load(many(300)),
    "Load 1024": () => load(many(1024)),
    Undo: () => store.dispatch({ type: "UNDO" }),
    Tall: () => timelineRowSize.set("tall"),
    Compact: () => timelineRowSize.set("compact"),
    "Expand title": () => tl.toggle(tl.expanded, "title"),
    "Slip tool": () => store.dispatch({ type: "SELECT_TOOL", tool: "slip" }),
    "Razor tool": () => store.dispatch({ type: "SELECT_TOOL", tool: "razor" }),
    "Seek 100": () => store.dispatch({ type: "SEEK", frame: 100 }),
    "Next frame of 1": () => store.dispatch({ type: "SEEK", frame: store.frame() + 1 }),
    "Reverse walk": () => store.dispatch({ type: "SET_MEDIA", id: "walk", patch: { reverse: true } }),
    "Delay title": () => store.dispatch({ type: "SET_TRANSITION", id: "title", edge: "in", transition: { kind: "fade", duration: 20, delay: 12, easing: "easeOut" } }),
    "Lock walk": () => store.dispatch({ type: "TOGGLE_LOCK", id: "walk" }),
    "Marks 120 to 400": () => store.dispatch({ type: "SET_MARKS", inFrame: 120, outFrame: 400 }),
    Light: () => studioTheme.set("light"),
  };
  const look = (text: string): void => {
    const [frame, span] = text.split(",").map(Number);
    if (frame > 0 && span > 9) tl.show({ start: frame - span / 2, span });
  };
  bindCommands(studioTimelineCommands(store).filter((command) => command.shortcut !== undefined));
  const drag = (label: string, value: object) => (
    <View testID={label} dragValue={value} style={{ width: 90, height: 22, backgroundColor: "#444444" }}>
      <Text style={{ fontSize: 10, color: "#ffffff" }}>{label}</Text>
    </View>
  );
  return (
    <View style={{ flex: 1, padding: 8, gap: 6, justifyContent: "flex-end", backgroundColor: "#101011" }}>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 4 }}>
        {Object.entries(buttons).map(([label, run]) => (
          <Button accessibilityLabel={label} onPress={run} style={{ height: 22, paddingHorizontal: 6, backgroundColor: "#333333" }}>
            <Text style={{ fontSize: 10, color: "#ffffff" }}>{label}</Text>
          </Button>
        ))}
        {drag("drag-video", { kind: "media", path: "media/silent.mp4", mediaKind: "video" })}
        {drag("drag-captions", { kind: "media", path: "media/words.srt", mediaKind: "captions" })}
        {drag("drag-wipe", { kind: "transition", transition: "wipe", duration: 15 })}
        {drag("drag-fade", { kind: "effect", patch: { opacity: 0.5 } })}
        {drag("drag-other", { kind: "other" })}
        <Input testID="look" accessibilityLabel="Centre a frame" onChange={(e) => look(e.value)} style={{ width: 80, height: 22 }} />
      </View>
      {Object.entries(describe(store)).map(([id, read]) => (
        <Text testID={`out-${id}`} style={{ fontSize: 1, height: 1, opacity: 0, numberOfLines: 1 }}>{read()}</Text>
      ))}
      <StudioTimeline store={store} host={host} />
    </View>
  );
}

setPreviewView(() => <Harness />);

mount(() => <Composition id="main" width={1920} height={1080} fps={30} durationInFrames={FRAMES} component={() => <AbsoluteFill />} />);
