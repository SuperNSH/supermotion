import { mount, signal, Text, untracked, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "../../../../tsx/index.tsx";

import "../../../../tsx/preview.ts";
import { previewState } from "../../../../tsx/preview.ts";
import { setPreviewView } from "../../../../tsx/host";
import { NativeStudio } from "../../../../tsx/native-studio";
import { appOf } from "../../../../tsx/native-studio-app";
import type { StudioFiles } from "../../../../tsx/native-studio-files";
import { StudioHost, StudioHostError, type HostChild } from "../../../../tsx/native-studio-host";
import type { RenderChild } from "../../../../tsx/native-studio-render-queue";
import { stageSettings } from "../../../../tsx/native-studio-stage-view";
import { createStudioStore, documentsText, setStudioHost } from "../../../../tsx/native-studio-store";
import { StudioButton } from "./button";
import { sweepActions, sweepReport } from "./sweep";

type Request = { id: number; method: string; params: Record<string, unknown> };
type Exit = (result: { code: number | null }) => void;

const SIDECAR = "/project/scene.studio.json";
const MEDIA = [
  { path: "assets/city.mp4", kind: "video", bytes: 48_000_000, modified: 3 },
  { path: "assets/logo.png", kind: "image", bytes: 20_480, modified: 5 },
  { path: "assets/music.wav", kind: "audio", bytes: 9_000_000, modified: 1 },
  { path: "assets/talk.srt", kind: "captions", bytes: 900, modified: 2 },
];

const files = new Map<string, { text: string; at: number }>();
const clock = { now: 1_700_000_000_000 };
const disk: StudioFiles = {
  read: async (path) => {
    const file = files.get(path);
    if (file === undefined) throw Object.assign(new Error(`no ${path}`), { code: "ENOENT" });
    return file.text;
  },
  write: async (path, text) => {
    clock.now += 1;
    files.set(path, { text, at: clock.now });
    written.set(untracked(written) + 1);
  },
  modified: async (path) => files.get(path)?.at ?? null,
  names: async (directory) => [...files.keys()].filter((path) => path.startsWith(`${directory}/`)).map((path) => path.slice(directory.length + 1)),
  remove: async (path) => {
    files.delete(path);
    written.set(untracked(written) + 1);
  },
};

const written = signal(0);
const media = signal<{ path: string; kind: string; bytes: number; modified: number }[]>(MEDIA);
const asked = signal<string[]>([]);
const refusing = signal(false);
let tornCaptions = false;
const renders = signal<{ args: string[]; ended: boolean }[]>([]);
let child: { say: (message: object) => void; exit: Exit } | null = null;
let render: { say: (message: object) => void; exit: Exit } | null = null;
let findings: object[] = [];
let ffmpeg = true;

(globalThis as { __superMotionStudioPaths?: unknown }).__superMotionStudioPaths = { entry: "/project/scene.tsx", sidecar: SIDECAR };

function answer(request: Request): object {
  const path = String(request.params.path);
  switch (request.method) {
    case "hello":
      return { version: "1", ffmpeg, root: "/project" };
    case "listMedia":
      return { files: untracked(media) };
    case "probe":
      return path.endsWith(".srt") ? { kind: "captions" } : path.endsWith(".wav") ? { kind: "audio", seconds: 8 } : path.endsWith(".mp4") ? { kind: "video", width: 1920, height: 1080, seconds: 5, fps: 30, hasAudio: true } : { kind: "image", width: 100, height: 50 };
    case "captions":
      if (tornCaptions) throw new Error("line 3 has no time");
      return { cues: [{ from: 0, to: 20, text: "Hello" }, { from: 20, to: 45, text: "World" }] };
    case "importParts":
    case "importFile": {
      const imported = `assets/${String(request.params.name)}`;
      media.set([...untracked(media), { path: imported, kind: "image", bytes: 10, modified: 9 }]);
      return { path: imported };
    }
    case "check":
      return { findings };
    case "waveform":
      return { peaks: Array.from({ length: Number(request.params.buckets) }, () => 0.5) };
    case "filmstrip":
      return { image: "strip.png", columns: 4, width: 160, height: 90 };
    default:
      return { image: "thumb.png" };
  }
}

const host = new StudioHost("/project/scene.tsx", {
  spawn: async () => {
    if (untracked(refusing)) throw new StudioHostError("ERR_HOST_CRASHED", "no such program");
    let out: (text: string) => void = () => {};
    let exit: Exit = () => {};
    const made: HostChild = {
      on: (event: string, handler: unknown) => {
        if (event === "stdout") out = handler as typeof out;
        if (event === "exit") exit = handler as Exit;
      },
      write: (text) => {
        const request = JSON.parse(text) as Request;
        asked.set([...untracked(asked), request.method]);
        void Promise.resolve()
          .then(() => ({ result: answer({ ...request, params: request.params ?? {} }) }))
          .catch((error: Error) => ({ error: { code: "ERR_HOST_FAILED", message: error.message } }))
          .then((reply) => out(JSON.stringify({ id: request.id, ...reply })));
      },
      end: () => {},
      kill: () => {},
    };
    child = { say: (message) => out(JSON.stringify(message)), exit: (result) => exit(result) };
    return made;
  },
  writeFile: async () => {},
  writeBytes: async () => {},
  after: (_milliseconds, run) => {
    run();
    return () => {};
  },
});

const store = createStudioStore(previewState, { read: disk.read, write: disk.write });
setStudioHost(store, host);
const app = appOf(store, {
  files: disk,
  safety: { now: () => clock.now, every: () => () => {}, after: () => () => {} },
  runner: {
    makeDirectory: async () => {},
    spawn: async (args) => {
      let out: (text: string) => void = () => {};
      let exit: Exit = () => {};
      const at = untracked(renders).length;
      renders.set([...untracked(renders), { args, ended: false }]);
      const made: RenderChild = {
        on: (event: string, handler: unknown) => {
          if (event === "stdout") out = handler as typeof out;
          if (event === "exit") exit = handler as Exit;
        },
        end: () => {
          renders.set(untracked(renders).map((entry, index) => (index === at ? { ...entry, ended: true } : entry)));
          exit({ code: 130 });
        },
        kill: () => exit({ code: 137 }),
      };
      render = { say: (message) => out(JSON.stringify(message)), exit: (result) => exit(result) };
      return made;
    },
  },
});

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1220", alignItems: "center", justifyContent: "center" }}>
      <Text style={{ color: "#f8fafc", fontSize: 40 }}>{`scene ${frame()}`}</Text>
    </AbsoluteFill>
  );
}

const layersOnDisk = (): string => {
  const text = files.get(SIDECAR)?.text;
  if (text === undefined) return "none";
  try {
    return String((JSON.parse(text) as { compositions: { main: { layers: unknown[] } } }).compositions.main.layers.length);
  } catch {
    return "unreadable";
  }
};
const theirs = (): string => documentsText(store, { ...untracked(store.ui).documents, main: { layers: [], markers: [{ frame: 9, label: "theirs" }] } });
const ACTIONS: Record<string, () => void> = {
  "render: half way": () => render?.say({ type: "progress", stage: "render", frame: 29, done: 30, total: 60, painted: 30, held: 0, fps: 120.4, eta: 12 }),
  "render: done": () => render?.exit({ code: 0 }),
  "render: fail": () => {
    render?.say({ type: "error", code: "ERR_MEDIA_FFMPEG_NOT_FOUND", message: "ffmpeg not found" });
    render?.exit({ code: 1 });
  },
  "host: crash for good": () => {
    refusing.set(true);
    child?.exit({ code: 101 });
    void app.media.refresh();
  },
  "host: starts without ffmpeg": () => {
    ffmpeg = false;
    child?.exit({ code: 101 });
    void app.media.refresh();
  },
  "host: torn captions": () => (tornCaptions = true),
  "host: works again": () => refusing.set(false),
  "host: source error": () => child?.say({ event: "sources", version: 2, error: { code: "ERR_HOST_FAILED", message: "Unexpected token", file: "scene.tsx", line: 12, column: 3 } }),
  "host: findings": () => (findings = [{ code: "text-clipped", severity: "error", message: "The text is cut off", frame: 12, node: "layer-1", fix: "Make the box wider" }]),
  "disk: changed by another": () => {
    clock.now += 1;
    files.set(SIDECAR, { text: theirs(), at: clock.now });
    void app.safety.checkFile();
  },
  "disk: file breaks": () => {
    clock.now += 1;
    files.set(SIDECAR, { text: "{ broken", at: clock.now });
    written.set(untracked(written) + 1);
    void app.safety.reload();
  },
  "media: lose the logo": () => {
    media.set(untracked(media).filter((file) => file.path !== "assets/logo.png"));
    child?.say({ event: "media" });
  },
  "20 layers": () => {
    for (let index = 0; index < 20; index++) store.dispatch({ type: "ADD_LAYER", kind: "shape" });
  },
  "open 300 layers": () => {
    const layers = Array.from({ length: 300 }, (_, index) => ({ id: `many-${index}`, name: `Shape ${index}`, kind: "shape", from: 0, duration: 60, x: (index % 20) * 16, y: Math.floor(index / 20) * 12, width: 14, height: 10, fill: "#4f8cff" }));
    store.dispatch({ type: "LOAD_SIDECAR", json: { format: 1, compositions: { main: { layers } } } });
  },
  ...sweepActions(store),
  "300 layers": () => {
    for (let index = 0; index < 300; index++) store.dispatch({ type: "ADD_LAYER", kind: "shape" });
  },
};

function Harness() {
  const cell = (id: string, value: () => string) => (
    <Text testID={id} style={{ fontSize: 9, numberOfLines: 1, maxWidth: 220 }}>
      {value()}
    </Text>
  );
  return (
    <View style={{ flex: 1 }}>
      <NativeStudio state={previewState} store={store} />
      <View testID="harness" style={{ flexDirection: "row", flexWrap: "wrap", gap: 2, height: 60, overflow: "hidden" }}>
        {Object.keys(ACTIONS).map((label) => (
          <StudioButton label={label} onPress={() => ACTIONS[label]()} width={12}>
            .
          </StudioButton>
        ))}
        {cell("at-layers", () => JSON.stringify(store.layers().slice(0, 4).map(({ id, kind, name, src, from, duration, x, y, width, height }) => ({ id, kind, name, src, from, duration, x, y, width, height }))))}
        {cell("at-count", () => String(store.layers().length))}
        {cell("at-steps", () => store.history().labels.join("|"))}
        {cell("at-selection", () => store.selection().join(","))}
        {cell("at-frame", () => String(store.frame()))}
        {cell("at-markers", () => JSON.stringify(store.markers()))}
        {cell("at-entrances", () => JSON.stringify(store.layers().map((layer) => layer.transitionIn?.duration ?? null)))}
        {cell("at-looks", () => JSON.stringify(store.layers().map((layer) => [layer.transitionIn?.kind ?? null, layer.transitionOut?.kind ?? null, layer.filters?.sepia ?? null])))}
        {cell("at-renders", () => JSON.stringify(renders()))}
        {cell("at-files", () => (written(), [...files.keys()].join("|")))}
        {cell("at-sidecar", () => (written(), layersOnDisk()))}
        {cell("at-sweep", sweepReport)}
        {cell("at-mode", () => stageSettings(store).mode()?.kind ?? "none")}
        {cell("at-asked", () => asked().join(","))}
      </View>
    </View>
  );
}

setPreviewView(() => <Harness />);

mount(() => (
  <>
    <Composition id="main" width={320} height={180} fps={30} durationInFrames={60} component={Scene} />
    <Composition id="square" width={200} height={200} fps={30} durationInFrames={90} component={Scene} />
  </>
));
