import { computed, View, type JSX } from "nsh";

import { fieldsIn, NO_COLOR, rowsOf, type AnyField, type ChoiceSpec, type ColorSpec, type Field, type NumberSpec, type PairSpec, type Rowed, type SwitchSpec } from "./native-studio-inspector-fields";
import type { InspectorCommand } from "./native-studio-inspector-commands";
import type { EditStep, InspectorSession, Takes } from "./native-studio-inspector-session";
import { Button, ColorField, IconButton, NumberField, NumberRow, PropertyGrid, PropertyRow, Section, Segmented, Select, setSectionOpen, SliderRow, SPACE, Switch, type KeyframeSlot, type NumberFieldProps, type RowExtras, type SelectOption } from "./native-studio-kit";
import { isColorProp, solidFill, type TrackProp } from "./native-studio-state";
import type { StudioStore } from "./native-studio-store";

type Row<F> = { session: InspectorSession; field: F };

const MAX_SWATCHES = 16;

export function CommandButton(props: { store: StudioStore; command: InspectorCommand; size?: "sm"; titled?: boolean }) {
  const { store, command, size } = props;
  const off = computed(() => !command.enabled(store));
  const shared = { label: command.title, icon: command.icon, size, disabled: off, onPress: () => command.run(store) };
  return props.titled === true ? <Button {...shared} /> : <IconButton {...shared} />;
}

export function keyframeSlot(session: InspectorSession, label: string, tracks: readonly TrackProp[], takes: Takes): KeyframeSlot | undefined {
  if (tracks.length === 0) return undefined;
  return {
    state: computed(() => session.keyState(tracks, takes)),
    onToggle: () => session.once(`${label} keyframe`, () => session.toggleKeys(tracks, takes)),
    onPrevious: () => session.seekKey(tracks, -1),
    onNext: () => session.seekKey(tracks, 1),
  };
}

function slotOf(session: InspectorSession, field: AnyField): KeyframeSlot | undefined {
  return keyframeSlot(session, field.label, field.track === undefined ? [] : [field.track], field.takes);
}

export function documentColors(session: InspectorSession): () => readonly string[] {
  return computed<readonly string[]>((previous) => {
    const seen = new Set<string>();
    for (const layer of session.store.layers()) {
      for (const color of [solidFill(layer.box?.fill), layer.box?.stroke, layer.text?.color, layer.text?.stroke]) if (typeof color === "string") seen.add(color);
      if (seen.size >= MAX_SWATCHES) break;
    }
    const next = [...seen].slice(0, MAX_SWATCHES);
    return previous !== undefined && previous.join() === next.join() ? previous : next;
  });
}

export function resetOf<V>(session: InspectorSession, field: Field<V>, value: () => V | null): Pick<RowExtras, "changed" | "onReset"> {
  const { initial } = field;
  if (initial === undefined) return {};
  return { changed: () => value() !== initial, onReset: () => session.once(`Reset ${field.label.toLowerCase()}`, () => session.set(field, initial)) };
}

const MEASURE = /^\s*(\d*\.?\d+)\s*[a-z%°]*\s*$/i;

function unitOf({ zero, unit = "" }: NumberSpec): Pick<NumberFieldProps, "unit" | "format" | "parse"> {
  if (zero === undefined) return { unit: unit === "" ? undefined : unit };
  return {
    format: (value) => (value === 0 ? zero : `${Math.round(value * 100) / 100} ${unit}`),
    parse: (text) => (text.trim().toLowerCase() === zero.toLowerCase() ? 0 : MEASURE.test(text) ? Number(MEASURE.exec(text)?.[1]) : null),
  };
}

export function numberProps(session: InspectorSession, field: NumberSpec, step: EditStep): NumberFieldProps {
  return {
    label: field.label,
    testID: `inspector-${field.id}`,
    value: session.value(field),
    min: field.min,
    max: field.max,
    step: field.step,
    factor: field.factor,
    ...unitOf(field),
    decimals: field.decimals,
    disabled: session.locked,
    scope: session.store.selection,
    onBegin: step.onBegin,
    onEnd: step.onEnd,
    onChange: (value) => step.run(() => session.set(field, value)),
    onEach: (map) => step.run(() => session.setEach(field, map)),
  };
}

function NumberFieldRow(props: Row<NumberSpec>) {
  const { session, field } = props;
  const shared = { ...numberProps(session, field, session.step(field.label)), caption: field.caption, defaultValue: field.initial, keyframe: slotOf(session, field) };
  if (field.slider === true) return <SliderRow {...shared} min={field.min ?? 0} max={field.max ?? 1} origin={field.origin} />;
  return <NumberRow {...shared} />;
}

export function PairRow(props: { session: InspectorSession; pair: PairSpec }) {
  const { session, pair } = props;
  const step = session.step(pair.label);
  const [first, second] = pair.fields;
  const tracks = pair.fields.flatMap(({ track }) => (track === undefined ? [] : [track]));
  const resets = pair.fields.filter(({ initial }) => initial !== undefined);
  const changed = computed(() => resets.some((field) => session.changed(field)));
  const keyframe = keyframeSlot(session, pair.label, tracks, first.takes);
  const tight = pair.middle !== undefined;
  const box = (field: NumberSpec, prefix: string) => ({ ...numberProps(session, field, step), unit: tight || field.unit === "px" ? undefined : field.unit, prefix, grow: true });
  const [left, right] = [box(first, pair.prefixes[0]), box(second, pair.prefixes[1])];
  return (
    <PropertyRow
      label={pair.label}
      caption={tight && first.unit === "%" ? `${pair.label} %` : undefined}
      disabled={session.locked}
      changed={changed}
      onReset={() => session.once(`Reset ${pair.label.toLowerCase()}`, () => session.reset(resets))}
      keyframe={keyframe}
    >
      <NumberField {...left} />
      {tight ? <View style={{ marginHorizontal: -SPACE.xs }}>{pair.middle?.()}</View> : null}
      <NumberField {...right} />
    </PropertyRow>
  );
}

function ChoiceRow(props: Row<ChoiceSpec>) {
  const { session, field } = props;
  const value = session.value(field);
  const extras = resetOf(session, field, value);
  const choose = (next: string): void => session.once(field.label, () => session.set(field, next));
  return (
    <PropertyRow label={field.label} caption={field.caption} disabled={session.locked} {...extras}>
      {field.segmented === true ? (
        <Segmented label={field.label} testID={`inspector-${field.id}`} grow options={field.options} value={value} disabled={session.locked} onChange={choose} />
      ) : (
        <Select label={field.label} testID={`inspector-${field.id}`} options={field.options as readonly SelectOption<string>[]} value={value} disabled={session.locked} onChange={choose} />
      )}
    </PropertyRow>
  );
}

function SwitchRow(props: Row<SwitchSpec>) {
  const { session, field } = props;
  const value = session.value(field);
  const extras = resetOf(session, field, value);
  return (
    <PropertyRow label={field.label} caption={field.caption} disabled={session.locked} {...extras}>
      <Switch label={field.label} testID={`inspector-${field.id}`} value={() => value() === true} disabled={session.locked} onChange={(on) => session.once(field.label, () => session.set(field, on))} />
    </PropertyRow>
  );
}

function ColorRow(props: Row<ColorSpec>) {
  const { session, field } = props;
  const value = session.value(field);
  const step = session.step(field.label);
  const absent = computed(() => value() === NO_COLOR);
  const { add, track } = field;
  const keyframe = slotOf(session, field);
  const swatches = documentColors(session);
  const extras = add === undefined || !isColorProp(track) ? resetOf(session, field, value) : { changed: () => value() !== NO_COLOR, onReset: () => session.once(`Remove ${field.label.toLowerCase()}`, () => session.clearColor(track, field.takes)) };
  return (
    <PropertyRow label={field.label} caption={field.caption} disabled={session.locked} keyframe={keyframe} {...extras}>
      <If
        when={absent()}
        else={<ColorField label={field.label} testID={`inspector-${field.id}`} value={value} alpha swatches={swatches} disabled={session.locked} onBegin={step.onBegin} onEnd={step.onEnd} onChange={(color) => step.run(() => session.set(field, color))} />}
      >
        <Button label={`Add ${field.label.toLowerCase()}`} icon="plus" size="sm" disabled={session.locked} onPress={() => session.once(field.label, () => session.edit(add ?? (() => null), field.takes))} />
      </If>
    </PropertyRow>
  );
}

export function FieldRow(props: Row<Rowed>): JSX.Element {
  const { session, field } = props;
  switch (field.type) {
    case "pair":
      return <PairRow session={session} pair={field} />;
    case "custom":
      return field.render();
    case "number":
      return <NumberFieldRow session={session} field={field} />;
    case "choice":
      return <ChoiceRow session={session} field={field} />;
    case "switch":
      return <SwitchRow session={session} field={field} />;
    case "color":
      return <ColorRow session={session} field={field} />;
  }
}

export function FieldRows(props: { session: InspectorSession; rows: readonly Rowed[]; title: string }) {
  const { session } = props;
  return (
    <>
      {props.rows.map((row) => (
        <If when={session.shows(row, props.title)}>{() => <FieldRow session={session} field={row} />}</If>
      ))}
    </>
  );
}

export type SectionProps = {
  session: InspectorSession;
  id: string;
  title: string;
  rows?: readonly Rowed[];
  words?: string;
  when?: () => boolean;
  actions?: JSX.Element;
  before?: () => JSX.Element;
  after?: () => JSX.Element;
  defaultOpen?: boolean;
  toggle?: { value: () => boolean | null; onChange: (on: boolean) => void };
};

export function FieldSection(props: SectionProps) {
  const { session } = props;
  const rows = props.rows ?? rowsOf(props.id);
  const fields = rows.flatMap(fieldsIn);
  const custom = props.before !== undefined || props.after !== undefined || props.toggle !== undefined;
  const any = computed(() => rows.some((row) => session.shows(row, props.title)));
  const own = computed(() => (props.when?.() ?? true) && (any() || (custom && session.matches(props.title, props.words))));
  const changed = computed(() => fields.some((field) => session.changed(field)));
  return (
    <If when={own()}>
      {() => (
        <Section
          id={`inspector-${props.id}`}
          title={props.title}
          defaultOpen={props.defaultOpen}
          expanded={() => session.query() !== ""}
          actions={
            <>
              <If when={changed() && !session.locked()}>{() => <IconButton label={`Reset ${props.title}`} icon="reset" size="sm" onPress={() => session.once(`Reset ${props.title.toLowerCase()}`, () => session.reset(fields))} />}</If>
              {props.actions}
              {props.toggle === undefined ? null : <Switch label={props.title} testID={`inspector-${props.id}-on`} value={() => props.toggle?.value() === true} disabled={session.locked} onChange={(on) => {
                setSectionOpen(`inspector-${props.id}`, on);
                props.toggle?.onChange(on);
              }} />}
            </>
          }
        >
          {props.before?.()}
          <PropertyGrid keyframes>
            <FieldRows session={session} rows={rows} title={props.title} />
          </PropertyGrid>
          {props.after?.()}
        </Section>
      )}
    </If>
  );
}
