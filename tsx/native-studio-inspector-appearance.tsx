import { View, computed } from "nsh";

import { colorOf, DEFAULT_SHADOW, FILTER_FIELDS, narrowed, NO_COLOR, rowsOf, type ColorSpec, type NumberSpec, type Traits } from "./native-studio-inspector-fields";
import { documentColors, FieldRow, FieldSection, keyframeSlot } from "./native-studio-inspector-rows";
import { hasTrack, trackPatch, traitsOf, type InspectorSession } from "./native-studio-inspector-session";
import { ColorField, GradientEditor, IconButton, PropertyGrid, PropertyRow, Segmented, Select, SPACE, type Gradient } from "./native-studio-kit";
import { DEFAULT_FILTERS, DEFAULT_MASK, isGradient, isVisual, sameData, takesBox, type StudioFill, type StudioFilters, type StudioGradient, type StudioLayer, type StudioLayerPatch } from "./native-studio-state";

type FillKind = "none" | "color" | "gradient";

const DEFAULT_FILL = "#86aaff";
const GRADIENT_END = "#0b1220";
const FILTER_LABEL_WIDTH = 62;

const filled = ({ kind, shape }: Traits): boolean => kind === "badge" || (kind === "shape" && shape !== "line" && shape !== "arrow");
const gradients = ({ kind, shape }: Traits): boolean => kind === "badge" || shape === "rect";
const visual = ({ kind }: Traits): boolean => isVisual(kind);

export const FILL: ColorSpec = {
  type: "color",
  id: "fill",
  label: "Fill",
  section: "fill",
  track: "fill",
  takes: filled,
  read: (layer, local) => colorOf(layer, "fill", local),
  edit: (_, value) => ({ values: [["fill", value]] }),
};

function fillKind(layer: StudioLayer): FillKind {
  if (hasTrack(layer, "fill")) return "color";
  const fill = layer.box?.fill ?? null;
  return fill === null ? "none" : isGradient(fill) ? "gradient" : "color";
}

function gradientOf(fill: StudioFill | undefined): StudioGradient | null {
  return isGradient(fill) ? fill : null;
}

function asFill(layer: StudioLayer, kind: FillKind, last: StudioFill | undefined): StudioFill {
  const fill = layer.box?.fill ?? last ?? null;
  const gradient = gradientOf(fill);
  if (kind === "none") return null;
  if (kind === "color") return gradient?.stops[0]?.color ?? (typeof fill === "string" ? fill : DEFAULT_FILL);
  return gradient ?? { angle: 90, stops: [{ at: 0, color: typeof fill === "string" ? fill : DEFAULT_FILL }, { at: 1, color: GRADIENT_END }] };
}

export function FillSection(props: { session: InspectorSession }) {
  const { session } = props;
  const kind = computed(() => session.common(fillKind, filled));
  const color = session.value(FILL);
  const gradient = computed<StudioGradient | null>((previous) => {
    const layer = session.store.selected().find((candidate) => filled(traitsOf(candidate)) && fillKind(candidate) === "gradient");
    const next = gradientOf(layer?.box?.fill);
    return previous !== undefined && sameData(previous, next) ? previous : next;
  });
  const step = session.step("Fill");
  const keyframe = keyframeSlot(session, "Fill", ["fill"], filled);
  const swatches = documentColors(session);
  const choose = (next: FillKind): void =>
    session.once("Fill", () =>
      session.patch((layer) => {
        if (next === "gradient" && !gradients(traitsOf(layer))) return null;
        const last = session.lastFills.get(layer.id);
        if (layer.box?.fill !== null && layer.box?.fill !== undefined) session.lastFills.set(layer.id, layer.box.fill);
        return { ...trackPatch(layer, "fill", []), box: { fill: asFill(layer, next, last) } };
      }, filled),
    );
  const options = computed(() => [
    { value: "none" as const, label: "None" },
    { value: "color" as const, label: "Color" },
    ...(session.traits().some(gradients) ? [{ value: "gradient" as const, label: "Gradient" }] : []),
  ]);
  return (
    <FieldSection
      session={session}
      id="fill"
      title="Fill"
      rows={[]}
      words="background colour color gradient none"
      when={() => session.traits().some(filled)}
      before={() => (
        <PropertyGrid keyframes>
          <PropertyRow label="Type" disabled={session.locked}>
            {() => <Segmented label="Fill type" testID="inspector-fill-type" size="sm" grow options={options()} value={kind} disabled={session.locked} onChange={choose} />}
          </PropertyRow>
          <If when={kind() === "color" || (kind() === null && color() !== null && color() !== NO_COLOR)}>
            {() => (
              <PropertyRow label="Color" disabled={session.locked} keyframe={keyframe}>
                <ColorField label="Fill" testID="inspector-fill" value={color} alpha swatches={swatches} disabled={session.locked} onBegin={step.onBegin} onEnd={step.onEnd} onChange={(next) => step.run(() => session.set(FILL, next))} />
              </PropertyRow>
            )}
          </If>
        </PropertyGrid>
      )}
      after={() => (
        <If when={gradient()}>
          {(value) => (
            <View style={{ paddingTop: SPACE.xs, paddingRight: SPACE.sm }}>
              <GradientEditor
                label="Fill gradient"
                testID="inspector-gradient"
                value={value as () => Gradient}
                swatches={swatches}
                disabled={session.locked}
                onBegin={step.onBegin}
                onEnd={step.onEnd}
                onChange={(next) => step.run(() => session.patch((layer) => (fillKind(layer) === "gradient" ? { box: { fill: next } } : null), gradients))}
              />
            </View>
          )}
        </If>
      )}
    />
  );
}

export function BorderSection(props: { session: InspectorSession }) {
  const { session } = props;
  const boxed = ({ kind }: Traits): boolean => takesBox(kind);
  return (
    <>
      <FieldSection session={session} id="border" title="Border" rows={narrowed(rowsOf("border"), boxed)} />
      <FieldSection session={session} id="outline" title="Outline" rows={narrowed(rowsOf("border"), (traits) => !boxed(traits))} />
    </>
  );
}

export function BlurSection(props: { session: InspectorSession }) {
  const { session } = props;
  return <FieldSection session={session} id="blur" title="Blur" />;
}

export function ShadowSection(props: { session: InspectorSession }) {
  const { session } = props;
  return (
    <FieldSection
      session={session}
      id="shadow"
      title="Shadow"
      words="drop glow"
      defaultOpen={false}
      when={() => session.traits().some(visual)}
      toggle={{
        value: () => session.common((layer) => layer.shadow !== null, visual),
        onChange: (on) => session.once("Shadow", () => session.patch((layer) => (on === (layer.shadow !== null) ? null : { shadow: on ? { ...DEFAULT_SHADOW } : null }), visual)),
      }}
    />
  );
}

type Look = { value: string; label: string; filters: Partial<StudioFilters> };

export const FILTER_LOOKS: readonly Look[] = [
  { value: "none", label: "No filter", filters: {} },
  { value: "vivid", label: "Vivid", filters: { contrast: 1.15, saturate: 1.45 } },
  { value: "warm", label: "Warm", filters: { sepia: 0.28, saturate: 1.2, brightness: 1.03 } },
  { value: "cool", label: "Cool", filters: { hue: 14, saturate: 0.9, contrast: 1.05 } },
  { value: "faded", label: "Faded", filters: { contrast: 0.82, saturate: 0.75, brightness: 1.08 } },
  { value: "noir", label: "Black and white", filters: { grayscale: 1, contrast: 1.25 } },
  { value: "sepia", label: "Sepia", filters: { sepia: 0.85, contrast: 0.95 } },
  { value: "night", label: "Night", filters: { brightness: 0.65, saturate: 0.7, hue: 16 } },
  { value: "negative", label: "Negative", filters: { invert: 1 } },
];

function withoutFilterTracks(layer: StudioLayer): StudioLayerPatch {
  const kept = Object.fromEntries(Object.entries(layer.keyframes).filter(([prop]) => !FILTER_FIELDS.some((field) => field.track === prop)));
  return Object.keys(kept).length === Object.keys(layer.keyframes).length ? {} : { keyframes: kept };
}

export function FiltersSection(props: { session: InspectorSession }) {
  const { session } = props;
  const { store } = session;
  const muted = (field: NumberSpec): boolean => store.selected().some((layer) => session.mutedFilters()[`${layer.id}/${field.id}`] !== undefined);
  const active = (field: NumberSpec): boolean => session.addedFilters().includes(field.id) || muted(field) || session.changed(field) || (field.track !== undefined && session.isAnimated(field.track));
  const shown = computed<readonly NumberSpec[]>((previous) => {
    const next = session.traits().some(visual) ? FILTER_FIELDS.filter(active) : [];
    return previous !== undefined && sameData(previous.map(({ id }) => id), next.map(({ id }) => id)) ? previous : next;
  });
  const look = computed(() => {
    const filters = session.common((layer) => layer.filters ?? DEFAULT_FILTERS, visual);
    return filters === null ? null : (FILTER_LOOKS.find((candidate) => sameData({ ...DEFAULT_FILTERS, ...candidate.filters }, filters))?.value ?? null);
  });
  const forget = (field: NumberSpec): void => {
    session.addedFilters.update((all) => all.filter((id) => id !== field.id));
    session.mutedFilters.update((all) => Object.fromEntries(Object.entries(all).filter(([key]) => !store.selected().some((layer) => key === `${layer.id}/${field.id}`))));
  };
  const mute = (field: NumberSpec): void => {
    const values = { ...session.mutedFilters() };
    const off = muted(field);
    session.once(`${field.label} filter`, () =>
      session.edit((layer, local) => {
        const key = `${layer.id}/${field.id}`;
        const value = off ? (values[key] ?? field.read(layer, local)) : (field.initial ?? 0);
        if (off) delete values[key];
        else values[key] = field.read(layer, local);
        return field.edit(layer, value, local);
      }, field.takes),
    );
    session.mutedFilters.set(values);
  };
  const remove = (field: NumberSpec): void => {
    session.once(`Remove ${field.label.toLowerCase()}`, () => {
      const { track } = field;
      if (track !== undefined) session.patch((layer) => (hasTrack(layer, track) ? trackPatch(layer, track, []) : null), field.takes);
      session.set(field, field.initial ?? 0);
    });
    forget(field);
  };
  return (
    <FieldSection
      session={session}
      id="filters"
      title="Filters"
      rows={[]}
      words={`look effect preset ${FILTER_FIELDS.map((field) => field.label).join(" ")}`}
      when={() => session.traits().some(visual)}
      defaultOpen={false}
      before={() => (
        <>
          <View style={{ flexDirection: "row", gap: SPACE.xs, paddingRight: SPACE.sm }}>
            <Select
              label="Filter preset"
              testID="inspector-look"
              placeholder="Custom look"
              options={FILTER_LOOKS}
              value={look}
              disabled={session.locked}
              onChange={(value) => {
                const chosen = FILTER_LOOKS.find((candidate) => candidate.value === value);
                session.addedFilters.set([]);
                session.mutedFilters.set({});
                session.once("Filter preset", () => session.patch((layer) => ({ ...withoutFilterTracks(layer), filters: { ...DEFAULT_FILTERS, ...chosen?.filters } }), visual));
              }}
            />
            <Select
              label="Add a filter"
              testID="inspector-add-filter"
              placeholder="Add filter"
              searchable={false}
              options={() => FILTER_FIELDS.filter((field) => !shown().includes(field)).map((field) => ({ value: field.id, label: field.label }))}
              value={null}
              disabled={() => session.locked() || shown().length === FILTER_FIELDS.length}
              onChange={(id) => session.addedFilters.update((all) => [...all, id])}
            />
          </View>
          <PropertyGrid keyframes labelWidth={FILTER_LABEL_WIDTH}>
            <Each of={shown()} key={(field) => field.id}>
              {(field) => (
                <View style={{ flexDirection: "row", alignItems: "center", marginLeft: -SPACE.sm }}>
                  <IconButton
                    label={() => `${muted(field()) ? "Turn on" : "Turn off"} ${field().label.toLowerCase()}`}
                    icon={() => (muted(field()) ? "eyeOff" : "eye")}
                    size="sm"
                    disabled={() => session.locked() || (field().track !== undefined && session.isAnimated(field().track ?? "hue"))}
                    onPress={() => mute(field())}
                  />
                  <View style={{ flexGrow: 1, flexShrink: 1, minWidth: 0 }}>
                    <FieldRow session={session} field={field()} />
                  </View>
                  <IconButton label={() => `Remove ${field().label.toLowerCase()}`} icon="close" size="sm" disabled={session.locked} onPress={() => remove(field())} />
                </View>
              )}
            </Each>
          </PropertyGrid>
        </>
      )}
    />
  );
}

export function MaskSection(props: { session: InspectorSession }) {
  const { session } = props;
  return (
    <FieldSection
      session={session}
      id="mask"
      title="Mask"
      words="crop clip"
      when={() => session.traits().some(visual)}
      defaultOpen={false}
      toggle={{
        value: () => session.common((layer) => layer.mask !== null, visual),
        onChange: (on) => session.once("Mask", () => session.patch((layer) => (on === (layer.mask !== null) ? null : { mask: on ? { ...DEFAULT_MASK } : null }), visual)),
      }}
    />
  );
}
