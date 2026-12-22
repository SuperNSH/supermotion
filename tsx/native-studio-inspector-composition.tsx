import { Clipboard, List, Text, View, computed, signal, untracked, type JSX } from "nsh";

import type { CompositionEntry } from "./host";
import { reasonOf } from "./native-studio-inspector-files";
import { FieldSection } from "./native-studio-inspector-rows";
import type { InspectorSession } from "./native-studio-inspector-session";
import { framesOf } from "./native-studio-inspector-transform";
import { LABEL_INK, LabelPicker } from "./native-studio-inspector-label";
import { Button, ColorField, EmptyState, FIGURES, IconButton, NumberField, PropertyGrid, PropertyRow, RADIUS, Select, SPACE, Switch, TextField, toast, TYPE, UI, type RowExtras } from "./native-studio-kit";
import { documentProps, emptyValue, propFields, propsProblem, type PropNotes, type PropShape } from "./native-studio-props";
import { sameData, type StudioMarker } from "./native-studio-state";
import { timecode } from "./playback";

const SIZES = [
  { value: "1920x1080", label: "Landscape 16:9 · 1920 × 1080" },
  { value: "3840x2160", label: "Landscape 4K · 3840 × 2160" },
  { value: "1080x1920", label: "Vertical 9:16 · 1080 × 1920" },
  { value: "1080x1350", label: "Portrait 4:5 · 1080 × 1350" },
  { value: "1080x1080", label: "Square 1:1 · 1080 × 1080" },
  { value: "2560x1080", label: "Wide 21:9 · 2560 × 1080" },
] as const;
const MARKER_ROW = 30;
const MARKERS_SHOWN = 6;
const ITEM_INDENT = 10;
const DEFAULT_BACKGROUND = "#000000";

type Path = readonly (string | number)[];
type PropEditor = {
  session: InspectorSession;
  read: (path: Path) => unknown;
  write: (path: Path, value: unknown) => void;
};
type Draft = { path: string; value: unknown; message: string };

function at(value: unknown, path: Path): unknown {
  return path.reduce<unknown>((inner, key) => (typeof inner === "object" && inner !== null ? (inner as Record<string | number, unknown>)[key] : undefined), value);
}

function withAt(value: unknown, path: Path, next: unknown): unknown {
  const [key, ...rest] = path;
  if (key === undefined) return next;
  if (Array.isArray(value)) return value.map((item: unknown, index) => (index === key ? withAt(item, rest, next) : item));
  const record = typeof value === "object" && value !== null ? (value as Record<string, unknown>) : {};
  return { ...record, [key]: withAt(record[key], rest, next) };
}

function captionOf(name: string): string {
  const words = name.replace(/([a-z0-9])([A-Z])/g, "$1 $2").replace(/[_-]+/g, " ").toLowerCase();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function PropControl(props: { editor: PropEditor; path: Path; label: string; shape: PropShape & PropNotes; extras?: RowExtras }): JSX.Element {
  const { editor, path, label, shape, extras } = props;
  const id = `inspector-prop-${path.join("-")}`;
  const step = editor.session.step(label);
  const typing = editor.session.step(label, "typing");
  const value = computed(() => editor.read(path) ?? emptyValue(shape));
  const row = (control: JSX.Element): JSX.Element => (
    <PropertyRow label={label} tooltip={shape.description} {...extras}>
      {control}
    </PropertyRow>
  );
  switch (shape.type) {
    case "string":
      return row(<TextField label={label} testID={id} lines={shape.multiline === true ? (shape.rows ?? 3) : 1} value={() => String(value())} onBegin={typing.onBegin} onEnd={typing.onEnd} onChange={(next) => typing.run(() => editor.write(path, next))} />);
    case "number":
      return row(<NumberField label={label} testID={id} grow value={() => Number(value())} min={shape.min} max={shape.max} step={shape.integer === true ? 1 : undefined} decimals={shape.integer === true ? 0 : undefined} onBegin={step.onBegin} onEnd={step.onEnd} onChange={(next) => step.run(() => editor.write(path, next))} />);
    case "boolean":
      return row(<Switch label={label} testID={id} value={() => value() === true} onChange={(on) => editor.session.once(label, () => editor.write(path, on))} />);
    case "color":
      return row(<ColorField label={label} testID={id} alpha value={() => String(value())} onBegin={step.onBegin} onEnd={step.onEnd} onChange={(color) => step.run(() => editor.write(path, color))} />);
    case "enum":
      return row(<Select label={label} testID={id} options={shape.values.map((name) => ({ value: name, label: captionOf(name) }))} value={() => String(value())} onChange={(next) => editor.session.once(label, () => editor.write(path, next))} />);
    case "object":
      return (
        <View style={{ gap: SPACE.xs }}>
          {row(null)}
          <View style={{ paddingLeft: ITEM_INDENT, gap: SPACE.xs }}>
            {Object.entries(shape.fields).map(([name, field]) => (
              <PropControl editor={editor} path={[...path, name]} label={captionOf(name)} shape={field} />
            ))}
          </View>
        </View>
      );
    case "array":
      return <PropList editor={editor} path={path} label={label} shape={shape} extras={extras} />;
  }
}

function PropList(props: { editor: PropEditor; path: Path; label: string; shape: Extract<PropShape, { type: "array" }> & PropNotes; extras?: RowExtras }) {
  const { editor, path, label, shape } = props;
  const items = computed<readonly unknown[]>(() => {
    const value = editor.read(path);
    return Array.isArray(value) ? value : [];
  });
  const set = (next: readonly unknown[]): void => editor.session.once(label, () => editor.write(path, next));
  const places = computed<readonly number[]>((previous) => (previous?.length === items().length ? previous : items().map((_, index) => index)));
  const swap = (index: number): void => set(items().map((item, place) => (place === index ? items()[index - 1] : place === index - 1 ? items()[index] : item)));
  return (
    <View style={{ gap: SPACE.xs }}>
      <PropertyRow label={label} tooltip={shape.description} {...props.extras}>
        <Button label={`Add to ${label.toLowerCase()}`} icon="plus" size="sm" disabled={() => items().length >= (shape.maxItems ?? Infinity)} onPress={() => set([...items(), emptyValue(shape.items)])} />
      </PropertyRow>
      <View style={{ paddingLeft: ITEM_INDENT, gap: SPACE.xs }}>
        <Each of={places()} key={(index) => index}>
          {(place) => (
            <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xxs }}>
              <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}>
                <PropControl editor={editor} path={[...path, place()]} label={`${label} ${place() + 1}`} shape={shape.items} />
              </View>
              <IconButton label={`Move ${label.toLowerCase()} ${place() + 1} up`} icon="chevronUp" size="sm" disabled={() => place() === 0} onPress={() => swap(place())} />
              <IconButton label={`Remove ${label.toLowerCase()} ${place() + 1}`} icon="close" size="sm" disabled={() => items().length <= (shape.minItems ?? 0)} onPress={() => set(items().filter((_, index) => index !== place()))} />
            </View>
          )}
        </Each>
      </View>
    </View>
  );
}

function PropsForm(props: { session: InspectorSession; entry: CompositionEntry }) {
  const { session, entry } = props;
  const { store } = session;
  const fields = propFields(entry);
  const draft = signal<Draft | null>(null);
  const stored = computed(() => documentProps(store) ?? {});
  const defaults: Record<string, unknown> = { ...Object.fromEntries(fields.flatMap(({ name, shape }) => (shape.default === undefined ? [] : [[name, shape.default]]))), ...entry.defaultProps };
  const effective = computed<Record<string, unknown>>(() => ({ ...defaults, ...stored() }));
  const editor: PropEditor = {
    session,
    read: (path) => {
      const pending = draft();
      return pending?.path === path.join("/") ? pending.value : at(effective(), path);
    },
    write: (path, value) => {
      const [name] = path;
      const next = { ...untracked(stored), [name]: at(withAt(untracked(effective), path, value), [name]) };
      const message = propsProblem(entry, next);
      if (message === null) {
        draft.set(null);
        store.dispatch({ type: "SET_PROPS", props: next });
      } else draft.set({ path: path.join("/"), value, message });
    },
  };
  const reset = (name: string): void => {
    const { [name]: _dropped, ...rest } = stored();
    draft.set(null);
    session.once(`Reset ${captionOf(name).toLowerCase()}`, () => store.dispatch({ type: "SET_PROPS", props: Object.keys(rest).length === 0 ? null : rest }));
  };
  return (
    <View style={{ gap: SPACE.sm }}>
      <PropertyGrid>
        {fields.map((field) => (
          <If when={session.matches(field.name, field.shape.description, "props properties")}>
            {() => (
              <PropControl
                editor={editor}
                path={[field.name]}
                label={captionOf(field.name)}
                shape={{ ...field.shape, default: defaults[field.name] }}
                extras={{ changed: () => stored()[field.name] !== undefined && !sameData(stored()[field.name], defaults[field.name]), onReset: () => reset(field.name) }}
              />
            )}
          </If>
        ))}
      </PropertyGrid>
      <If when={draft()}>{(pending) => <Text testID="inspector-props-problem" style={{ ...TYPE.small, color: UI.danger }}>{`Not applied: ${pending().message}`}</Text>}</If>
    </View>
  );
}

function Fact(props: { label: string; children?: JSX.Element; value?: () => string }) {
  return (
    <PropertyRow label={props.label}>
      {props.value === undefined ? null : <Text style={{ ...TYPE.small, ...FIGURES, color: UI.text }}>{props.value()}</Text>}
      {props.children}
    </PropertyRow>
  );
}

function copySize(size: string): void {
  const [width, height] = size.split("x");
  const text = `width={${width}} height={${height}}`;
  Clipboard.writeText(text).then(
    () => toast({ title: "Size copied", message: `Paste ${text} into the <Composition> tag; the window follows when the file is saved.` }),
    (error: unknown) => toast({ title: "The size was not copied", message: reasonOf(error), tone: "danger" }),
  );
}

function CompositionFacts(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const comp = computed(() => store.comp() ?? { width: 0, height: 0, fps: 30, duration: 0 });
  const background = () => store.player.current()?.background ?? DEFAULT_BACKGROUND;
  return (
    <PropertyGrid>
      <Fact label="Size" value={() => `${comp().width} × ${comp().height}`} />
      <Fact label="Frame rate" value={() => `${comp().fps} fps`} />
      <Fact label="Duration" value={() => `${timecode(comp().duration, comp().fps)} · ${comp().duration} frames`} />
      <Fact label="Background" value={background}>
        <View style={{ width: 14, height: 14, borderRadius: RADIUS.sm, borderWidth: 1, borderColor: UI.lineStrong, backgroundColor: background() }} />
      </Fact>
      <PropertyRow label="Copy a size" tooltip="These settings live in the composition's <Composition> tag">
        <Select label="Copy a size for the Composition tag" testID="inspector-size-preset" placeholder="Choose a size" options={SIZES} value={null} onChange={copySize} />
      </PropertyRow>
    </PropertyGrid>
  );
}

function MarkerRow(props: { session: InspectorSession; marker: () => StudioMarker }) {
  const { session, marker } = props;
  const { store } = session;
  const fps = () => store.comp()?.fps ?? 30;
  const empty = signal(false);
  const typing = session.step("Marker name", "typing");
  const moving = session.step("Move marker");
  return (
    <View style={{ height: MARKER_ROW, flexDirection: "row", alignItems: "center", gap: SPACE.xs, paddingHorizontal: SPACE.xs }}>
      <IconButton label={() => `Go to ${marker().label}`} icon="marker" size="sm" color={() => LABEL_INK[marker().color ?? "none"]} onPress={() => store.dispatch({ type: "SEEK", frame: marker().frame })} />
      <NumberField label={`Time of ${marker().label}`} size="sm" width={66} decimals={0} min={0} value={() => marker().frame} format={(frame) => timecode(frame, fps())} parse={(text) => framesOf(text, fps())} onBegin={moving.onBegin} onEnd={moving.onEnd} onChange={(frame) => moving.run(() => store.dispatch({ type: "UPDATE_MARKER", frame: marker().frame, patch: { frame } }))} />
      <TextField
        label="Marker name"
        size="sm"
        value={() => (empty() ? "" : marker().label)}
        onBegin={typing.onBegin}
        onEnd={() => {
          empty.set(false);
          typing.onEnd?.();
        }}
        onChange={(label) => {
          empty.set(label === "");
          if (label !== "") typing.run(() => store.dispatch({ type: "UPDATE_MARKER", frame: marker().frame, patch: { label } }));
        }}
      />
      <LabelPicker label={`Color of ${marker().label}`} value={() => marker().color ?? null} onChange={(color) => session.act({ type: "UPDATE_MARKER", frame: marker().frame, patch: { color } })} />
      <IconButton label={() => `Delete ${marker().label}`} icon="trash" size="sm" onPress={() => session.act({ type: "DELETE_MARKER", frame: marker().frame })} />
    </View>
  );
}

function Markers(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const here = computed(() => store.markers().some((marker) => marker.frame === store.frame()));
  return (
    <View style={{ gap: SPACE.sm, paddingRight: SPACE.sm }}>
      <If when={store.markers().length > 0}>
        {() => (
          <View testID="inspector-markers" style={{ height: Math.min(MARKERS_SHOWN, store.markers().length) * MARKER_ROW + 2, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.line, overflow: "hidden" }}>
            <List each={store.markers()} keyExtractor={(_, index) => String(index)} estimatedItemSize={MARKER_ROW} style={{ flex: 1 }}>
              {(marker) => <MarkerRow session={session} marker={marker} />}
            </List>
          </View>
        )}
      </If>
      <View style={{ flexDirection: "row" }}>
        <Button label="Add marker at the playhead" icon="marker" size="sm" disabled={here} onPress={() => session.act({ type: "ADD_MARKER", frame: untracked(store.frame) })} />
      </View>
    </View>
  );
}

export function CompositionView(props: { session: InspectorSession }) {
  const { session } = props;
  const { player } = session.store;
  const entries = computed(() => {
    const entry = player.current();
    return entry === undefined ? [] : [entry];
  });
  const propsOf = (): boolean => propFields(player.current()).length > 0;
  return (
    <If when={entries().length > 0} else={<EmptyState icon="properties" title="No composition" message="Mount a <Composition> in the entry file to edit it here." />}>
      {() => (
        <>
          <FieldSection session={session} id="composition" title="Composition" rows={[]} words="size frame rate fps duration background preset" before={() => <CompositionFacts session={session} />} />
          <FieldSection
            session={session}
            id="props"
            title="Props"
            rows={[]}
            words={propFields(player.current()).map(({ name }) => name).join(" ")}
            when={propsOf}
            before={() => <Each of={entries()}>{(entry) => <PropsForm session={session} entry={entry()} />}</Each>}
          />
          <FieldSection session={session} id="markers" title="Markers" rows={[]} words="marker chapter" before={() => <Markers session={session} />} />
        </>
      )}
    </If>
  );
}
