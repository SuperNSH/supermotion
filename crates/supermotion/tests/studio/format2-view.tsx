import { mount, signal, Text, View } from "nsh";
import { AbsoluteFill, Composition } from "../../../../tsx/index.tsx";

import "../../../../tsx/preview.ts";
import { previewState } from "../../../../tsx/preview.ts";
import { setPreviewView } from "../../../../tsx/host";
import { NativeStudio } from "../../../../tsx/native-studio";
import { createStudioStore, type StudioStore } from "../../../../tsx/native-studio-store";
import { StudioButton } from "../../../../tsx/native-studio-ui";
import groups from "../fixtures/studio/format2-groups.studio.json";
import layers from "../fixtures/studio/format2-layers.studio.json";
import media from "../fixtures/studio/format2-media.studio.json";
import text from "../fixtures/studio/format2-text.studio.json";

type FileLayer = { id: string; name: string; parent?: string };

const everyKind = Object.entries({ groups, layers, media, text }).flatMap(([file, sidecar]) =>
  (sidecar.compositions.main.layers as FileLayer[]).map((layer) => ({ ...layer, id: `${file}-${layer.id}`, name: `${file} ${layer.name}`, ...(layer.parent === undefined ? {} : { parent: `${file}-${layer.parent}` }) })),
);

const store = createStudioStore(previewState, { load: false });
const reads = new Map<string, number>();

const counted: StudioStore = Object.fromEntries(
  Object.entries(store).map(([name, member]) => {
    if (typeof member !== "function" || name === "dispatch" || name === "state") return [name, member];
    const read = member as (...args: unknown[]) => unknown;
    return [name, (...args: unknown[]) => {
      reads.set(name, (reads.get(name) ?? 0) + 1);
      return read(...args);
    }];
  }),
) as StudioStore;

const reported = signal("");

setPreviewView(() => (
  <View style={{ flex: 1 }}>
    <NativeStudio state={previewState} store={counted} />
    <View style={{ flexDirection: "row", gap: 6 }}>
      <StudioButton label="Load every kind" onPress={() => store.dispatch({ type: "LOAD_SIDECAR", json: { format: 2, compositions: { main: { layers: everyKind, markers: [] } } } })}>load</StudioButton>
      <StudioButton label="Start counting" onPress={() => reads.clear()}>count</StudioButton>
      <StudioButton label="Play ten frames" onPress={() => { for (let frame = 21; frame <= 30; frame += 1) previewState.frame.set(frame); }}>play</StudioButton>
      <StudioButton label="Report the reads" onPress={() => reported.set(JSON.stringify(Object.fromEntries(reads)))}>report</StudioButton>
      <Text testID="reads">{reported()}</Text>
      <Text testID="picked">{store.selection().join(",")}</Text>
      {["groups-dot", "groups-outer", "media-clip", "media-music", "text-karaoke"].map((id) => (
        <StudioButton label={`Select ${id}`} onPress={() => store.dispatch({ type: "SELECT_LAYER", id })}>{id}</StudioButton>
      ))}
    </View>
  </View>
));

mount(() => <Composition id="main" width={640} height={360} fps={30} durationInFrames={60} component={() => <AbsoluteFill style={{ backgroundColor: "#0b1220" }} />} />);
