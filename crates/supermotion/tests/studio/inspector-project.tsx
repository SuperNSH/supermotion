import { mount, signal, Text, View, type JSX } from "nsh";
import { Button } from "nsh/base";
import { AbsoluteFill, Composition, Sequence } from "../../../../tsx/index.tsx";

import "../../../../tsx/preview.ts";
import { setPreviewView } from "../../../../tsx/host";
import { StudioSidebar } from "../../../../tsx/native-studio-inspector";
import { UI } from "../../../../tsx/native-studio-kit";
import { createStudioStore, type StudioStore } from "../../../../tsx/native-studio-store";
import { CompositionStage } from "../../../../tsx/player.tsx";
import { previewState } from "../../../../tsx/preview.ts";

const PATHS = { entry: "/tmp/nsp-inspector/scene.tsx", sidecar: "/tmp/nsp-inspector/scene.studio.json" };
const BROKEN = JSON.stringify({ format: 1, compositions: { main: { layers: [{ id: "l_1", kind: "sticker" }] } } });
const LONG_FAILURE = `supermotion: ERR_MOTION_INVALID: ${PATHS.entry} registers no composition named main; the sidecar ${PATHS.sidecar} names it, so point the entry at the composition's module or rename the composition the sidecar animates`;

const failSaves = signal(false);
const saved = signal("");
let settleRead: (() => void) | null = null;

function openAt(paths: typeof PATHS | undefined, options: Parameters<typeof createStudioStore>[1]): StudioStore {
  const global = globalThis as { __superMotionStudioPaths?: unknown };
  global.__superMotionStudioPaths = paths;
  return createStudioStore(previewState, options);
}

const plain = openAt(undefined, {
  load: false,
  write: async (_path, body) => {
    if (failSaves()) throw new Error("disk full");
    const { main } = JSON.parse(body).compositions as Record<string, { layers: { text?: string }[] }>;
    saved.set(`${plain.mp4Status()}:${(main?.layers ?? []).map((layer) => layer.text ?? "-").join(",")}`);
  },
});
const shown = signal<StudioStore>(plain);
const broken = (read: () => Promise<string>) => openAt(PATHS, { read, write: async () => {} });

const STAGES: Record<string, () => void> = {
  "Set export paths": () => ((globalThis as { __superMotionStudioPaths?: unknown }).__superMotionStudioPaths = PATHS),
  "Fail saves": () => failSaves.set(true),
  "Long mp4 failure": () => shown.set({ ...plain, mp4Status: () => "error", mp4Message: () => LONG_FAILURE }),
  "Break the sidecar": () => shown.set(broken(async () => BROKEN)),
  "Hold a broken sidecar read": () => shown.set(broken(() => new Promise((resolve) => (settleRead = () => resolve(BROKEN))))),
  "Settle the held sidecar read": () => settleRead?.(),
  Undo: () => plain.dispatch({ type: "UNDO" }),
};

function report(): string {
  const store = shown();
  const { frame, loop, safeAreas, grid, undoStack } = store.state();
  return JSON.stringify({
    layers: store.layers().map(({ id, visible, locked, text }) => ({ id, visible, locked, text: text?.text ?? null })),
    selection: store.selection(),
    undo: undoStack.length,
    tab: store.activeTab(),
    load: store.loadStatus(),
    save: store.saveStatus(),
    mp4: store.mp4Status(),
    saved: saved(),
    frame,
    loop,
    safeAreas,
    grid,
  });
}

setPreviewView(() => (
  <View style={{ flex: 1, flexDirection: "row", backgroundColor: UI.base }}>
    <View style={{ flexGrow: 1, flexShrink: 1, padding: 8, gap: 4 }}>
      {Object.entries(STAGES).map(
        ([label, run]): JSX.Element => (
          <Button accessibilityLabel={label} onPress={run} style={{ height: 24 }}>
            <Text>{label}</Text>
          </Button>
        ),
      )}
      <View style={{ height: 90 }}>
        <Each of={previewState.entries()}>{(entry) => <CompositionStage entry={entry()} frame={previewState.frame} />}</Each>
      </View>
      <Text testID="report" style={{ color: UI.textTertiary, fontSize: 9, numberOfLines: 2 }}>{report()}</Text>
    </View>
    <Each of={[shown()]}>{(store) => <StudioSidebar store={store()} />}</Each>
  </View>
));

function Scene() {
  return (
    <AbsoluteFill>
      <Sequence from={20} durationInFrames={20} name="scene-two">
        <AbsoluteFill />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="main" width={320} height={180} fps={30} durationInFrames={60} component={Scene} />);
