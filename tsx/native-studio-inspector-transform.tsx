import { View, computed, untracked } from "nsh";

import { ANCHOR, HEIGHT, rowsOf, WIDTH, X, Y, type CustomSpec, type NumberSpec, type PairSpec } from "./native-studio-inspector-fields";
import { CommandButton, FieldSection, numberProps } from "./native-studio-inspector-rows";
import type { InspectorSession } from "./native-studio-inspector-session";
import { arrowKeys, focusKeys, focusRing, IconButton, NumberField, PropertyRow, RADIUS, Segmented, SPACE, UI } from "./native-studio-kit";
import { ALIGN_COMMANDS, DISTRIBUTE_COMMANDS, FLIP_COMMANDS, MATCH_COMMANDS, type InspectorCommand } from "./native-studio-inspector-commands";
import { clamp, isVisual, layerById, propAt, type KeyframeProp, type StudioAlignTarget, type StudioLayer, type StudioPoint } from "./native-studio-state";
import { timecode } from "./playback";

const ANCHOR_CELL = 9;
const ANCHOR_STOPS = [0, 0.5, 1] as const;
const ANCHOR_NAMES = [["Top left", "Top", "Top right"], ["Left", "Centre", "Right"], ["Bottom left", "Bottom", "Bottom right"]] as const;

type Edge = { place: "x" | "y"; size: "width" | "height" };
const ACROSS: Edge = { place: "x", size: "width" };
const DOWN: Edge = { place: "y", size: "height" };

function placeField(session: InspectorSession, field: NumberSpec, { place, size }: Edge): NumberSpec {
  const from = () => session.reference()[place];
  return {
    ...field,
    read: (layer, local) => propAt(layer, place, local) + from() * propAt(layer, size, local),
    edit: (layer, value, local) => ({ values: [[place, value - untracked(from) * propAt(layer, size, local)]] }),
  };
}

function resized(session: InspectorSession, layer: StudioLayer, { place, size }: Edge, value: number, local: number): [KeyframeProp, number][] {
  const held = untracked(session.reference)[place];
  const by = held * (propAt(layer, size, local) - value);
  return [[size, value], ...(by === 0 ? [] : [[place, propAt(layer, place, local) + by] as [KeyframeProp, number]])];
}

function sizeField(session: InspectorSession, field: NumberSpec, edge: Edge): NumberSpec {
  const other = edge === ACROSS ? DOWN : ACROSS;
  return {
    ...field,
    edit: (layer, value, local) => {
      const values = resized(session, layer, edge, value, local);
      if (untracked(session.ratioLocked)) values.push(...resized(session, layer, other, Math.max(1, (propAt(layer, other.size, local) * value) / propAt(layer, edge.size, local)), local));
      return { values };
    },
  };
}

function PointPicker(props: { label: string; testID: string; value: () => StudioPoint | null; disabled?: () => boolean; onChange: (point: StudioPoint) => void }) {
  const at = (axis: "x" | "y"): number => ANCHOR_STOPS.indexOf(props.value()?.[axis] as 0);
  const choose = (column: number, row: number): void => {
    if (props.disabled?.() !== true) props.onChange({ x: ANCHOR_STOPS[clamp(column, 0, 2)], y: ANCHOR_STOPS[clamp(row, 0, 2)] });
  };
  const keys = focusKeys(arrowKeys("both", (right, up) => choose(at("x") + right, at("y") - up)));
  return (
    <View
      testID={props.testID}
      role="radiogroup"
      focusable
      accessibilityLabel={props.label}
      accessibilityValue={{ text: ANCHOR_NAMES[at("y")]?.[at("x")] ?? "Custom" }}
      {...keys}
      style={{ width: ANCHOR_CELL * 3 + 5, height: ANCHOR_CELL * 3 + 5, padding: 1.5, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.fieldLine, backgroundColor: UI.field }}
      focusVisibleStyle={focusRing()}
    >
      {ANCHOR_NAMES.map((names, row) => (
        <View style={{ flexDirection: "row" }}>
          {names.map((name, column) => {
            const on = () => at("x") === column && at("y") === row;
            return (
              <View role="radio" focusable={false} accessibilityLabel={`${props.label} ${name.toLowerCase()}`} accessibilityState={{ checked: on() }} onPress={() => choose(column, row)} style={{ width: ANCHOR_CELL, height: ANCHOR_CELL, alignItems: "center", justifyContent: "center" }}>
                <View style={{ width: on() ? 6 : 3, height: on() ? 6 : 3, borderRadius: 1, backgroundColor: on() ? UI.accent : UI.textTertiary, pointerEvents: "none" }} />
              </View>
            );
          })}
        </View>
      ))}
    </View>
  );
}

export function TransformSection(props: { session: InspectorSession }) {
  const { session } = props;
  const place: PairSpec = { type: "pair", id: "position", label: "Position", section: "transform", prefixes: ["X", "Y"], fields: [placeField(session, X, ACROSS), placeField(session, Y, DOWN)] };
  const size: PairSpec = {
    type: "pair",
    id: "size",
    label: "Size",
    section: "transform",
    prefixes: ["W", "H"],
    fields: [sizeField(session, WIDTH, ACROSS), sizeField(session, HEIGHT, DOWN)],
    middle: () => <IconButton label="Keep proportions" testID="inspector-ratio" icon={session.ratioLocked() ? "link" : "unlink"} size="sm" selected={session.ratioLocked} onPress={() => session.ratioLocked.set(!session.ratioLocked())} />,
  };
  const pivot: PairSpec = {
    ...ANCHOR,
    middle: () => (
      <PointPicker
        label="Anchor"
        testID="inspector-anchor"
        value={computed(() => session.common((layer) => layer.anchor, ({ kind }) => isVisual(kind)))}
        disabled={session.locked}
        onChange={(point) => session.once("Anchor", () => session.patch({ anchor: point }, ({ kind }) => isVisual(kind)))}
      />
    ),
  };
  const reference: CustomSpec = {
    type: "custom",
    id: "reference",
    label: "Measure from",
    section: "transform",
    words: "flip mirror reference point",
    takes: ({ kind }) => isVisual(kind),
    render: () => (
      <PropertyRow label="Measure from" tooltip="Position and size are measured from this point; rotation and scale use the anchor" disabled={session.locked}>
        <PointPicker label="Measure from" testID="inspector-reference" value={session.reference} onChange={(point) => session.reference.set(point)} />
        <View style={{ flexGrow: 1 }} />
        {FLIP_COMMANDS.map((command) => (
          <CommandButton store={session.store} command={command} />
        ))}
      </PropertyRow>
    ),
  };
  const [first, second, ...others] = rowsOf("transform", [place, size, pivot]);
  return <FieldSection session={session} id="transform" title="Transform" rows={[first, second, reference, ...others]} />;
}

export function ArrangeSection(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const several = computed(() => store.selected().length > 1);
  const tool = (command: InspectorCommand) => <CommandButton store={store} command={command} />;
  return (
    <If when={session.traits().some(({ kind }) => isVisual(kind)) && session.matches("Align distribute match size arrange stage selection")}>
      {() => (
        <View style={{ paddingLeft: SPACE.lg, paddingRight: SPACE.sm, paddingVertical: SPACE.sm, gap: SPACE.xs, borderBottomWidth: 1, borderBottomColor: UI.line }}>
          <View style={{ flexDirection: "row", justifyContent: "space-between" }}>
            {ALIGN_COMMANDS.map(tool)}
            {DISTRIBUTE_COMMANDS.map(tool)}
          </View>
          <If when={several()}>
            {() => (
              <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.xs }}>
                <Segmented
                  label="Align to"
                  size="sm"
                  grow
                  options={[{ value: "selection", label: "To selection" }, { value: "stage", label: "To stage" }]}
                  value={session.alignTo}
                  onChange={(to: StudioAlignTarget) => session.alignTo.set(to)}
                />
                {MATCH_COMMANDS.map(tool)}
              </View>
            )}
          </If>
        </View>
      )}
    </If>
  );
}

const TIMECODE = /^\s*(\d+):(\d{1,2})(?:[.:;](\d{1,3}))?\s*$/;
const SECONDS = /^\s*(\d*[.,]?\d+)\s*s\s*$/;

export function framesOf(text: string, fps: number): number | null {
  const rate = Math.max(1, Math.round(fps));
  const clock = TIMECODE.exec(text);
  if (clock !== null) return (Number(clock[1]) * 60 + Number(clock[2])) * rate + Number(clock[3] ?? 0);
  const seconds = SECONDS.exec(text);
  return seconds === null ? null : Math.round(Number(seconds[1].replace(",", ".")) * fps);
}

function timeField(id: string, label: string, read: NumberSpec["read"], edit: NumberSpec["edit"], min: number): NumberSpec {
  return { type: "number", id, label, section: "timing", takes: () => true, read, edit, min, step: 1, decimals: 0 };
}

export function TimingSection(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const fps = () => store.comp()?.fps ?? 30;
  const room = (layer: StudioLayer): number => (layer.parent === null ? undefined : layerById(store.layers(), layer.parent))?.duration ?? store.comp()?.duration ?? 1;
  const start = (layer: StudioLayer): number => session.origin(layer) + layer.from;
  const fields: NumberSpec[] = [
    timeField("start", "Start", start, (layer, value) => ({ patch: { from: clamp(Math.round(value) - session.origin(layer), 0, room(layer) - 1) } }), 0),
    timeField("end", "End", (layer) => start(layer) + layer.duration, (layer, value) => ({ patch: { duration: Math.max(1, Math.round(value) - start(layer)) } }), 1),
    timeField("duration", "Duration", (layer) => layer.duration, (_, value) => ({ patch: { duration: Math.round(value) } }), 1),
  ];
  const shown = (value: number): string => (session.timecodes() ? timecode(value, fps()) : String(value));
  const rows = fields.map((field): CustomSpec => ({
    type: "custom",
    id: field.id,
    label: field.label,
    section: "timing",
    words: "time frames timecode seconds in out",
    takes: () => true,
    render: () => {
      const shared = numberProps(session, field, session.step(field.label));
      return (
        <PropertyRow label={field.label} disabled={session.locked}>
          <NumberField {...shared} grow unit={session.timecodes() ? undefined : "f"} format={shown} parse={(text) => framesOf(text, fps())} />
        </PropertyRow>
      );
    },
  }));
  return (
    <FieldSection
      session={session}
      id="timing"
      title="Timing"
      rows={rows}
      actions={<IconButton label="Show times as timecode" icon="speed" size="sm" selected={session.timecodes} onPress={() => session.timecodes.set(!session.timecodes())} />}
    />
  );
}
