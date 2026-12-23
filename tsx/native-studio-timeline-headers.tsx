import { Text, View, keymap, signal, type ViewStyle } from "nsh";
import { Button as Pressable, Input } from "nsh/base";

import { isColorProp, type StudioLabel, type StudioLayer } from "./native-studio-model";
import { trackOf, type TrackProp } from "./native-studio-reducer";
import { toneOf } from "./native-studio-timeline-art";
import { stepKey, toggleKeyAt, toggleKeyLanes, toggleMuted, valueAt } from "./native-studio-timeline-commands";
import { keysOf, pressHeader, type Pointer } from "./native-studio-timeline-input";
import { layerMenu, popup } from "./native-studio-timeline-menus";
import type { Timeline } from "./native-studio-timeline-model";
import { animatedProps, hasAnimatedProps, type LayerRow, type PropRow, type Row, type SequenceRow } from "./native-studio-timeline-rows";
import { FIGURES, Icon, IconButton, KIND_ICONS, KeyframeToggle, TRACKS, TYPE, focusRing, typingIn, UI } from "./native-studio-kit";
import type { StudioStore } from "./native-studio-store";

export function labelPaint(label: StudioLabel): string {
  return label === "red" ? UI.danger : TRACKS[label === "yellow" ? "amber" : label].line;
}

const PROP_TITLES: Record<TrackProp, string> = {
  x: "Position X", y: "Position Y", scale: "Scale", rotation: "Rotation", opacity: "Opacity", width: "Width", height: "Height", scaleX: "Scale X", scaleY: "Scale Y",
  blur: "Blur", radius: "Corner radius", strokeWidth: "Stroke width", fontSize: "Font size", letterSpacing: "Letter spacing", volume: "Volume",
  brightness: "Brightness", contrast: "Contrast", saturate: "Saturation", hue: "Hue",
  radiusTopLeft: "Top left radius", radiusTopRight: "Top right radius", radiusBottomRight: "Bottom right radius", radiusBottomLeft: "Bottom left radius",
  framingX: "Picture X", framingY: "Picture Y", framingZoom: "Picture zoom", fill: "Fill colour", stroke: "Stroke colour", color: "Text colour",
};
const INDENT = 12;
const ROW_STYLE: ViewStyle = { position: "absolute", left: 0, right: 0, flexDirection: "row", alignItems: "center", paddingRight: 4, gap: 2 };

export function propTitle(prop: TrackProp): string {
  return PROP_TITLES[prop];
}

export function readout(value: number | string): string {
  if (typeof value === "string") return value.toUpperCase();
  const short = Math.round(value * 100) / 100;
  return short === 0 ? "0" : String(short);
}

export function LayerEye(props: { store: StudioStore; layer: () => StudioLayer; testPrefix?: string }) {
  const layer = props.layer;
  const toggle = (): void => {
    props.store.endGesture();
    props.store.dispatch({ type: "TOGGLE_VISIBLE", id: layer().id });
  };
  return <IconButton size="sm" testID={`${props.testPrefix ?? "eye"}-${layer().id}`} label={() => `Visibility of ${layer().name}`} icon={() => (layer().visible ? "eye" : "eyeOff")} color={() => (layer().visible ? UI.textTertiary : UI.text)} onPress={toggle} />;
}

export function LayerLock(props: { store: StudioStore; layer: () => StudioLayer; testPrefix?: string }) {
  const layer = props.layer;
  const toggle = (): void => {
    props.store.endGesture();
    props.store.dispatch({ type: "TOGGLE_LOCK", id: layer().id });
  };
  return <IconButton size="sm" testID={`${props.testPrefix ?? "lock"}-${layer().id}`} label={() => `${layer().locked ? "Unlock" : "Lock"} ${layer().name}`} icon={() => (layer().locked ? "lock" : "unlock")} color={() => (layer().locked ? UI.warning : UI.textTertiary)} onPress={toggle} />;
}

export function NameInput(props: { label: string; value: string; style?: ViewStyle; onDone: (text: string | null) => void }) {
  const draft = signal(props.value);
  let open = true;
  const finish = (text: string | null): void => {
    if (!open) return;
    open = false;
    props.onDone(text);
  };
  keymap.bind("escape", () => finish(null));
  const focus = typingIn({ onBlur: () => finish(draft()) });
  return (
    <Input
      testID="rename"
      accessibilityLabel={props.label}
      autoFocus
      value={draft()}
      maxLength={120}
      onChange={(e) => draft.set(e.value)}
      onSubmit={() => finish(draft())}
      onFocus={focus.onFocus}
      onBlur={focus.onBlur}
      style={{ flex: 1, height: 20, minWidth: 0, paddingHorizontal: 5, borderRadius: 3, borderWidth: 1, borderColor: UI.accent, backgroundColor: UI.field, color: UI.text, fontSize: 11, ...props.style }}
    />
  );
}

export function HeaderRow(props: { tl: Timeline; pointer: Pointer; row: () => Row }) {
  const { tl, pointer, row } = props;
  const kind = row().kind;
  const place = (): ViewStyle => ({ ...ROW_STYLE, top: row().top, height: row().height, paddingLeft: 6 + row().depth * INDENT });
  if (kind === "layer") return <LayerHeader tl={tl} pointer={pointer} row={row as () => LayerRow} place={place} />;
  if (kind === "prop") return <PropHeader tl={tl} row={row as () => PropRow} place={place} />;
  const title = () => (kind === "comp" ? "Composition" : ((row() as SequenceRow).sequence.name ?? `Sequence ${(row() as SequenceRow).index + 1}`));
  return (
    <View style={{ ...place(), backgroundColor: UI.base }}>
      <View style={{ width: 16 }} />
      <Text style={{ ...TYPE.small, color: UI.textTertiary, numberOfLines: 1, flex: 1 }}>{title()}</Text>
    </View>
  );
}

function LayerHeader(props: { tl: Timeline; pointer: Pointer; row: () => LayerRow; place: () => ViewStyle }) {
  const { tl, pointer, row } = props;
  const { store } = tl;
  const layer = () => row().layer;
  const id = layer().id;
  const selected = () => tl.selectedIds().has(id);
  const renaming = () => {
    const now = tl.renaming();
    return now?.kind === "layer" && now.id === id;
  };
  const folds = () => layer().kind === "group" || hasAnimatedProps(layer());
  const open = () => (layer().kind === "group" ? !row().folded : row().expanded);
  const fold = (): void => (layer().kind === "group" ? tl.toggle(tl.folded, id) : toggleKeyLanes(store, [id]));
  const rename = (text: string | null): void => {
    tl.renaming.set(null);
    const name = text?.trim() ?? "";
    if (name === "" || name === layer().name) return;
    store.endGesture();
    store.dispatch({ type: "UPDATE_LAYER", id, patch: { name } });
  };
  return (
    <View
      testID={`header-${id}`}
      accessibilityLabel={`Track ${layer().name}`}
      accessibilityState={{ selected: selected() }}
      onPressDown={(e) => {
        const at = pointer.press(e, { x: -1, y: row().top - tl.scrollTop() + e.position.y });
        pressHeader(tl, pointer.dragger, row(), at, keysOf(e.modifiers), e.clickCount);
      }}
      onPress={(e) => {
        if (e.clickCount === 0) store.dispatch({ type: "SELECT_LAYER", id });
        else pointer.release();
      }}
      onContextMenu={(e) => popup(layerMenu(tl, id), e.pagePosition)}
      style={{ ...props.place(), backgroundColor: selected() ? UI.accentSoft : UI.panel }}
      focusVisibleStyle={focusRing(-2)}
    >
      <View style={{ position: "absolute", left: 0, top: 0, bottom: 0, width: 3, backgroundColor: layer().label === null ? "transparent" : labelPaint(layer().label as StudioLabel) }} />
      <View style={{ width: 16, flexShrink: 0 }}>
        <If when={folds()}>
          <FoldButton label={() => `${open() ? "Fold" : "Unfold"} ${layer().name}`} open={open} onPress={fold} />
        </If>
      </View>
      <Icon name={KIND_ICONS[layer().kind]} size={14} color={() => TRACKS[toneOf(layer())].line} />
      <View style={{ width: 2 }} />
      <If when={renaming()} else={<Text style={{ ...TYPE.small, color: row().hidden ? UI.textTertiary : UI.text, flex: 1, numberOfLines: 1 }}>{layer().name}</Text>}>
        <NameInput label="Layer name" value={layer().name} onDone={rename} />
      </If>
      <If when={layer().media !== null}>
        <IconButton size="sm" testID={`solo-${id}`} label={() => `Solo ${layer().name}`} icon="solo" selected={() => tl.soloed().has(id)} color={() => (tl.soloed().has(id) ? UI.accent : UI.textTertiary)} onPress={() => tl.toggle(tl.soloed, id)} />
        <IconButton size="sm" testID={`mute-${id}`} label={() => `${layer().media?.muted === true ? "Unmute" : "Mute"} ${layer().name}`} icon={() => (layer().media?.muted === true ? "mute" : "sound")} color={() => (layer().media?.muted === true ? UI.danger : UI.textTertiary)} onPress={() => toggleMuted(store, [id])} disabled={() => row().locked} />
      </If>
      <LayerLock store={store} layer={layer} />
      <LayerEye store={store} layer={layer} />
    </View>
  );
}

function FoldButton(props: { label: () => string; open: () => boolean; onPress: () => void }) {
  return (
    <Pressable accessibilityLabel={props.label()} expanded={props.open()} onPress={props.onPress} style={{ width: 16, height: 18, alignItems: "center", justifyContent: "center", borderRadius: 3 }} hoverStyle={{ backgroundColor: UI.hover }} focusVisibleStyle={focusRing()}>
      <Icon name={() => (props.open() ? "chevronDown" : "chevronRight")} size={12} color={UI.textTertiary} />
    </Pressable>
  );
}

function PropHeader(props: { tl: Timeline; row: () => PropRow; place: () => ViewStyle }) {
  const { tl, row } = props;
  const { store } = tl;
  const layer = () => row().layer;
  const local = () => store.frame() - row().origin - layer().from;
  const value = () => valueAt(layer(), row().prop, Math.min(layer().duration - 1, Math.max(0, local())));
  const state = () => (trackOf(layer(), row().prop).some(({ frame }) => frame === local()) ? "key" : "animated");
  const all = (): void => store.dispatch({ type: "SELECT_KEYFRAMES", keys: trackOf(layer(), row().prop).map(({ frame }) => ({ id: layer().id, prop: row().prop, frame })) });
  return (
    <View style={{ ...props.place(), backgroundColor: UI.base }}>
      <View style={{ width: 22, flexShrink: 0 }} />
      <Pressable accessibilityLabel={`Select every ${propTitle(row().prop)} keyframe`} onPress={all} style={{ flex: 1, minWidth: 0, borderRadius: 3 }} focusVisibleStyle={focusRing(-1)}>
        <Text style={{ ...TYPE.small, color: UI.textSecondary, numberOfLines: 1 }}>{propTitle(row().prop)}</Text>
      </Pressable>
      <If when={isColorProp(row().prop)}>
        <View style={{ width: 12, height: 12, borderRadius: 2, borderWidth: 1, borderColor: UI.lineStrong, backgroundColor: String(value()) }} />
      </If>
      <Text testID={`value-${layer().id}-${row().prop}`} style={{ ...TYPE.small, ...FIGURES, color: UI.text, width: 56, textAlign: "right", numberOfLines: 1 }}>{readout(value())}</Text>
      <KeyframeToggle label={propTitle(row().prop)} state={state} disabled={() => row().locked} onToggle={() => toggleKeyAt(store, layer().id, row().prop, store.frame())} onPrevious={() => stepKey(store, -1, { id: layer().id, prop: row().prop })} onNext={() => stepKey(store, 1, { id: layer().id, prop: row().prop })} />
    </View>
  );
}
