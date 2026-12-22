import { Text, computed, signal, untracked } from "nsh";

import { rowsOf, type CustomSpec, type NumberSpec, type PairSpec, type Traits } from "./native-studio-inspector-fields";
import { reasonOf, useProjectFiles, type ProjectFiles } from "./native-studio-inspector-files";
import { FieldSection } from "./native-studio-inspector-rows";
import type { InspectorSession } from "./native-studio-inspector-session";
import { Button, PropertyRow, Select, toast, TYPE, UI } from "./native-studio-kit";
import { cap, DEFAULT_MASK, sameData, type StudioKind, type StudioLayer, type StudioLayerPatch } from "./native-studio-state";
import { KIND_CAPTIONS } from "./native-studio-inspector-words";

type SourcedKind = "image" | "video" | "audio";
type Side = "left" | "right" | "top" | "bottom";

const PEAK_BUCKETS = 2048;
const LOUDEST_PEAK = 10 ** (-1 / 20);
const MIN_CROPPED = 0.01;

const sourced = ({ kind }: { kind: StudioKind }): boolean => kind === "image" || kind === "video" || kind === "audio";
const pictured = ({ kind }: Traits): boolean => kind === "image" || kind === "video";

export function insetOf(layer: StudioLayer, side: Side): number {
  const { x, y, width, height } = layer.mask ?? DEFAULT_MASK;
  return { left: x, right: 1 - x - width, top: y, bottom: 1 - y - height }[side];
}

export function croppedTo(layer: StudioLayer, side: Side, inset: number): StudioLayerPatch {
  const sides = { left: insetOf(layer, "left"), right: insetOf(layer, "right"), top: insetOf(layer, "top"), bottom: insetOf(layer, "bottom") };
  const opposite = { left: sides.right, right: sides.left, top: sides.bottom, bottom: sides.top }[side];
  sides[side] = Math.min(inset, 1 - opposite - MIN_CROPPED);
  const mask = { ...(layer.mask ?? DEFAULT_MASK), x: sides.left, y: sides.top, width: 1 - sides.left - sides.right, height: 1 - sides.top - sides.bottom };
  return { mask: sameData(mask, DEFAULT_MASK) ? null : mask };
}

function cropField(side: Side): NumberSpec {
  return {
    type: "number",
    id: `crop-${side}`,
    label: `Crop ${side}`,
    section: "media",
    words: "trim edges",
    takes: pictured,
    read: (layer) => insetOf(layer, side),
    edit: (layer, value) => ({ patch: croppedTo(layer, side, value) }),
    min: 0,
    max: 1 - MIN_CROPPED,
    step: 0.01,
    factor: 100,
    unit: "%",
    initial: 0,
  };
}

const CROP: readonly PairSpec[] = [
  { type: "pair", id: "crop-x", label: "Crop sides", section: "media", prefixes: ["L", "R"], fields: [cropField("left"), cropField("right")] },
  { type: "pair", id: "crop-y", label: "Crop ends", section: "media", prefixes: ["T", "B"], fields: [cropField("top"), cropField("bottom")] },
];

function FileRow(props: { session: InspectorSession; files: ProjectFiles }) {
  const { session, files } = props;
  const kind = computed(() => session.common((layer) => layer.kind, sourced) as SourcedKind | null);
  const src = computed(() => session.common((layer) => layer.src ?? "", sourced));
  const options = computed(() => {
    const known = kind() === null ? [] : files.of(kind() as SourcedKind);
    const own = src();
    const all = own === null || own === "" || known.includes(own) ? known : [own, ...known];
    return all.map((path) => ({ value: path, label: path }));
  });
  const replace = (path: string): void =>
    session.once("Replace media", () => {
      for (const layer of untracked(session.editable)) if (layer.kind === kind()) session.store.dispatch({ type: "REPLACE_MEDIA", id: layer.id, src: path });
    });
  return (
    <PropertyRow label="File" tooltip="Choose another file of the project" disabled={session.locked}>
      <Select label="File" testID="inspector-file" searchable options={options} value={src} placeholder={src() === "" ? "No file" : "Mixed"} disabled={() => session.locked() || kind() === null} onChange={replace} />
    </PropertyRow>
  );
}

function NormalizeRow(props: { session: InspectorSession; files: ProjectFiles }) {
  const { session, files } = props;
  const busy = signal(false);
  const run = async (): Promise<void> => {
    const { host } = files;
    if (host === null) return;
    const layers = untracked(session.editable).filter((layer) => layer.media !== null && layer.src !== null);
    const gains = new Map<string, number>();
    for (const layer of layers) {
      const path = layer.src ?? "";
      const { seconds = 0 } = await host.probe(path);
      const peaks = await host.waveform({ path, from: 0, to: seconds, buckets: PEAK_BUCKETS });
      const peak = Math.max(0, ...peaks);
      if (peak > 0) gains.set(layer.id, LOUDEST_PEAK / peak);
    }
    session.once("Normalize volume", () => session.edit((layer) => (gains.has(layer.id) ? { values: [["volume", gains.get(layer.id) ?? 1]] } : null)));
  };
  return (
    <PropertyRow label="Peak" tooltip="Set the volume so that the loudest peak is at -1 dB" disabled={session.locked}>
      <Button
        label="Normalize to -1 dB"
        testID="inspector-normalize"
        size="sm"
        busy={busy}
        disabled={() => session.locked() || busy() || files.host === null}
        onPress={() => {
          busy.set(true);
          run().catch((error: unknown) => toast({ title: "The sound could not be measured", message: reasonOf(error), tone: "danger" })).finally(() => busy.set(false));
        }}
      />
    </PropertyRow>
  );
}

function MediaContent(props: { session: InspectorSession }) {
  const { session } = props;
  const files = useProjectFiles(session.store);
  const title = computed(() => {
    const kinds = session.traits().filter(sourced).map(({ kind }) => kind);
    return kinds.length === 1 && kinds[0] !== "audio" ? KIND_CAPTIONS[kinds[0]] : "Source";
  });
  const file: CustomSpec = { type: "custom", id: "file", label: "File", section: "media", words: "replace source src path", takes: sourced, render: () => <FileRow session={session} files={files} /> };
  const normalize: CustomSpec = { type: "custom", id: "normalize", label: "Peak", section: "audio", words: "normalize loudness volume", takes: ({ kind }) => kind === "audio" || kind === "video", render: () => <NormalizeRow session={session} files={files} /> };
  const [volume, ...audio] = rowsOf("audio");
  return (
    <>
      {() => <FieldSection session={session} id="media" title={title()} rows={[file, ...rowsOf("media"), ...CROP]} after={() => <If when={files.error()}>{(message) => <Text style={{ ...TYPE.small, color: UI.textTertiary }}>{`The project's files could not be read: ${cap(message())}`}</Text>}</If>} />}
      <FieldSection session={session} id="audio" title="Audio" rows={[volume, normalize, ...audio]} />
    </>
  );
}

export function MediaSections(props: { session: InspectorSession }) {
  const { session } = props;
  const shown = computed(() => session.traits().some(sourced));
  return <If when={shown()}>{() => <MediaContent session={session} />}</If>;
}
