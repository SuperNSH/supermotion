import { Text, View, cleanup, effect, keymap, signal, windowSize, type GestureResponderEvent, type ViewRef, type ViewStyle } from "nsh";
import { ColorArea, ColorEyeDropper, ColorField as ColorInput, ColorPicker, ColorSlider, ColorSwatch, Dialog } from "nsh/base";
import type { ColorChannel, ColorSpace } from "nsh/base";

import { parseColor, type Rgba } from "./color-parse";
import { IconButton, Segmented, hint } from "./native-studio-buttons";
import { NumberField } from "./native-studio-fields";
import { Icon } from "./native-studio-icons";
import { arrowKeys, focusKeys, typingIn } from "./native-studio-keys";
import { clampNumber, roundTo, type Gesture } from "./native-studio-number";
import { CONTROL_HEIGHT, DISABLED_OPACITY, FIGURES, RADIUS, SPACE, TYPE, UI, focusRing, live, popupSurface, type ControlSize, type Live } from "./native-studio-theme";

const PICKER_WIDTH = 240;
const AREA_HEIGHT = 136;
const RECENT_LIMIT = 12;
const SWATCH = 18;
const CHECKER = 4;
const THUMB = 12;

export const recentColors = signal<readonly string[]>([]);

function remember(color: string): void {
  recentColors.update((colors) => [color, ...colors.filter((other) => other !== color)].slice(0, RECENT_LIMIT));
}

function readColor(color: string): Rgba | null {
  try {
    return parseColor(color, "color");
  } catch {
    return null;
  }
}

function hex([r, g, b, a]: Rgba): string {
  const byte = (value: number) => Math.round(value).toString(16).padStart(2, "0");
  return `#${byte(r)}${byte(g)}${byte(b)}${a >= 1 ? "" : byte(a * 255)}`;
}

export function mixColors(from: string, to: string, share: number): string {
  const a = readColor(from);
  const b = readColor(to);
  if (a === null || b === null) return from;
  return hex([0, 1, 2, 3].map((index) => a[index] + (b[index] - a[index]) * share) as Rgba);
}

function colorText(color: string): string {
  const parsed = readColor(color);
  return parsed === null ? color : hex([parsed[0], parsed[1], parsed[2], 1]).slice(1).toUpperCase();
}

function alphaText(color: string): string {
  const parsed = readColor(color);
  return parsed === null ? "" : `${Math.round(parsed[3] * 100)}%`;
}

function Swatches(props: { title: string; colors: readonly string[]; onPick: (color: string) => void }) {
  return (
    <If when={props.colors.length > 0}>
      <View style={{ gap: SPACE.sm }}>
        <Text style={{ ...TYPE.micro, color: UI.textTertiary }}>{props.title}</Text>
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: SPACE.sm }}>
          <Each of={props.colors}>
            {(color) => (
              <ColorSwatch
                color={color()}
                accessibilityLabel={`${props.title} colour ${color()}`}
                checkerboardColor={UI.checkerDark}
                checkerboardSize={CHECKER}
                onPress={() => props.onPick(color())}
                style={{ width: SWATCH, height: SWATCH, borderRadius: RADIUS.sm, borderWidth: 1, borderColor: UI.lineStrong, backgroundColor: UI.checkerLight, overflow: "hidden" }}
                hoverStyle={{ borderColor: UI.text }}
                focusVisibleStyle={focusRing()}
              />
            )}
          </Each>
        </View>
      </View>
    </If>
  );
}

type Notation = "hex" | "rgb" | "hsl";
type Channel = { space: ColorSpace; channel: ColorChannel; caption: string; name: string };

const NOTATIONS: { value: Notation; label: string }[] = [
  { value: "hex", label: "Hex" },
  { value: "rgb", label: "RGB" },
  { value: "hsl", label: "HSL" },
];
const CHANNELS: Record<Exclude<Notation, "hex">, Channel[]> = {
  rgb: [
    { space: "rgb", channel: "red", caption: "R", name: "Red" },
    { space: "rgb", channel: "green", caption: "G", name: "Green" },
    { space: "rgb", channel: "blue", caption: "B", name: "Blue" },
  ],
  hsl: [
    { space: "hsl", channel: "hue", caption: "H", name: "Hue" },
    { space: "hsl", channel: "saturation", caption: "S", name: "Saturation" },
    { space: "hsl", channel: "lightness", caption: "L", name: "Lightness" },
  ],
};
const ALPHA: Channel = { space: "rgb", channel: "alpha", caption: "A", name: "Alpha" };

const notation = signal<Notation>("hex");

function ChannelInput(props: { channel?: Channel; caption: string; name: string; grow: number }) {
  const focus = typingIn();
  return (
    <View onFocusIn={focus.onFocus} onFocusOut={focus.onBlur} style={{ flexGrow: props.grow, flexShrink: 1, flexBasis: 0, minWidth: 0, gap: 2, alignItems: "stretch" }}>
      <ColorInput
        channel={props.channel?.channel}
        colorSpace={props.channel?.space}
        format="hex"
        accessibilityLabel={props.name}
        testID={`color-${props.name.toLowerCase()}`}
        style={{ height: CONTROL_HEIGHT.sm, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.fieldLine, backgroundColor: UI.field, paddingHorizontal: 2, paddingVertical: 0 }}
        class={`text-[11px] leading-[14px] text-center tabular-nums text-[${UI.text}]`}
        focusStyle={{ borderColor: UI.focus }}
      />
      <Text style={{ ...TYPE.micro, color: UI.textTertiary, textAlign: "center" }}>{props.caption}</Text>
    </View>
  );
}

export type ColorPanelProps = Gesture & {
  value: Live<string | null>;
  onChange: (color: string) => void;
  swatches?: Live<readonly string[]>;
  alpha?: boolean;
};

export function ColorPanel(props: ColorPanelProps) {
  const alpha = props.alpha ?? true;
  let changing = false;
  const change = (color: string): void => {
    if (!changing) {
      changing = true;
      props.onBegin?.();
    }
    props.onChange(color);
  };
  const end = (): void => {
    if (!changing) return;
    changing = false;
    props.onEnd?.();
  };
  const pick = (color: string): void => {
    change(color);
    end();
  };
  const thumb = { width: THUMB, height: THUMB, borderRadius: THUMB / 2, borderWidth: 2, borderColor: "#ffffff", boxShadow: "0 0 0 1px rgba(0, 0, 0, 0.45)" };
  return (
    <ColorPicker value={live<string | null>(props.value) ?? "#000000"} onChange={(e) => change(e.formatted)} onChangeEnd={end} style={{ width: PICKER_WIDTH, padding: SPACE.lg, gap: SPACE.lg }}>
      <ColorArea testID="color-area" accessibilityLabel="Saturation and brightness" style={{ height: AREA_HEIGHT }} panelStyle={{ borderRadius: RADIUS.control }} thumbStyle={thumb} fillThumb focusVisibleStyle={focusRing()} />
      <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.lg }}>
        <ColorEyeDropper
          accessibilityLabel="Pick a colour from the screen"
          tooltip={hint(() => "Pick a colour from the screen")}
          style={{ width: CONTROL_HEIGHT.md, height: CONTROL_HEIGHT.md, borderRadius: RADIUS.control, alignItems: "center", justifyContent: "center" }}
          hoverStyle={{ backgroundColor: UI.hover }}
          disabledStyle={{ opacity: DISABLED_OPACITY }}
          focusVisibleStyle={focusRing()}
        >
          <Icon name="eyedropper" />
        </ColorEyeDropper>
        <View style={{ flexGrow: 1, flexShrink: 1, gap: SPACE.md }}>
          <ColorSlider testID="color-hue" accessibilityLabel="Hue" colorSpace="hsb" channel="hue" style={{ height: THUMB, justifyContent: "center" }} trackStyle={{ height: 8, borderRadius: 4 }} thumbStyle={thumb} fillThumb />
          {alpha ? (
            <ColorSlider
              testID="color-alpha-slider"
              accessibilityLabel="Alpha slider"
              colorSpace="rgb"
              channel="alpha"
              checkerboardColor={UI.checkerDark}
              checkerboardSize={CHECKER}
              style={{ height: THUMB, justifyContent: "center" }}
              trackStyle={{ height: 8, borderRadius: 4, backgroundColor: UI.checkerLight }}
              thumbStyle={thumb}
            />
          ) : null}
        </View>
      </View>
      <Segmented label="Colour notation" size="sm" options={NOTATIONS} value={notation} onChange={(next) => notation.set(next)} grow />
      <View style={{ flexDirection: "row", gap: SPACE.sm }}>
        {() => {
          const mode = notation();
          return mode === "hex" ? <ChannelInput caption="Hex" name="Hex" grow={3} /> : CHANNELS[mode].map((channel) => <ChannelInput channel={channel} caption={channel.caption} name={channel.name} grow={1} />);
        }}
        {alpha ? <ChannelInput channel={ALPHA} caption="A %" name="Alpha" grow={1} /> : null}
      </View>
      <Swatches title="Project" colors={live(props.swatches ?? [])} onPick={pick} />
      <Swatches title="Recent" colors={recentColors()} onPick={pick} />
    </ColorPicker>
  );
}

const POPUP_GAP = 6;
const POPUP_EDGE = 8;
const POPUP_ROOM = 380;

// why: on macOS NSH opens a Popover in a window of its own, whose text fields get no typing while the app's shortcuts do, so this popup is a Dialog.
export function besideTrigger(trigger: { x: number; y: number; width: number; height: number }, room: { width: number; height: number }): ViewStyle {
  const left = clampNumber(trigger.x + trigger.width - PICKER_WIDTH, POPUP_EDGE, Math.max(POPUP_EDGE, room.width - PICKER_WIDTH - POPUP_EDGE));
  const above = trigger.y;
  const below = room.height - trigger.y - trigger.height;
  if (below >= POPUP_ROOM || below >= above) return { marginLeft: left, marginTop: trigger.y + trigger.height + POPUP_GAP };
  return { marginLeft: left, marginTop: "auto", marginBottom: room.height - trigger.y + POPUP_GAP };
}

export type ColorFieldProps = ColorPanelProps & {
  label: string;
  compact?: boolean;
  size?: ControlSize;
  disabled?: Live<boolean>;
  testID?: string;
};

export function ColorField(props: ColorFieldProps) {
  const off = () => live(props.disabled ?? false);
  const color = () => live<string | null>(props.value);
  const box = CONTROL_HEIGHT[props.size ?? "md"];
  const name = () => (/colou?r$/i.test(props.label) ? props.label : `${props.label} colour`);
  const place = signal<ViewStyle | null>(null);
  let trigger: ViewRef | null = null;
  let changed = false;
  const show = async (): Promise<void> => {
    const at = await trigger?.measure();
    if (at != null && !off()) place.set(besideTrigger({ ...at.pagePosition, ...at.bounds.size }, windowSize()));
  };
  const hide = (): void => {
    const last = color();
    if (changed && last !== null) remember(last);
    changed = false;
    place.set(null);
  };
  effect(() => {
    if (place() !== null) cleanup(keymap.bind("escape", hide, { when: "always", overFocused: true }));
  });
  return (
    <>
      <View
        ref={(view) => void (trigger = view)}
        testID={props.testID}
        onPress={show}
        role="button"
        accessibilityState={{ expanded: place() !== null }}
        accessibilityLabel={name()}
        accessibilityValue={{ text: color() ?? "Mixed" }}
        disabled={off()}
        style={{ height: box, width: props.compact ? box : undefined, flexGrow: props.compact ? 0 : 1, flexShrink: props.compact ? 0 : 1, minWidth: 0, flexDirection: "row", alignItems: "center", gap: SPACE.md, padding: 3, paddingRight: props.compact ? 3 : SPACE.md, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.fieldLine, backgroundColor: UI.field, opacity: off() ? DISABLED_OPACITY : 1 }}
        hoverStyle={off() ? null : { borderColor: UI.lineStrong }}
        focusVisibleStyle={focusRing()}
      >
        <View style={{ width: box - 8, height: box - 8, borderRadius: RADIUS.sm, overflow: "hidden", backgroundColor: UI.checkerLight, boxShadow: `0 0 0 1px ${UI.fieldLine}`, pointerEvents: "none" }} importantForAccessibility="no-hide-descendants">
          <ColorSwatch color={color() ?? "transparent"} checkerboardColor={UI.checkerDark} checkerboardSize={CHECKER} style={{ width: box - 8, height: box - 8 }} />
        </View>
        {props.compact ? null : (
          <>
            <Text style={{ ...TYPE.small, ...FIGURES, flexGrow: 1, flexShrink: 1, color: UI.text, numberOfLines: 1 }}>{color() === null ? "Mixed" : colorText(color() ?? "")}</Text>
            <Text style={{ ...TYPE.small, ...FIGURES, color: UI.textTertiary }}>{alphaText(color() ?? "")}</Text>
          </>
        )}
      </View>
      <Dialog
        testID="color-popup"
        open={place() !== null}
        animation="none"
        closeOnEscape={false}
        accessibilityLabel={name()}
        onOpenChange={(e) => {
          if (!e.open) hide();
        }}
        backdropStyle={{ backgroundColor: "transparent" }}
        backdropTestID="color-popup-backdrop"
        style={{ ...popupSurface(), ...place(), alignSelf: "flex-start", width: PICKER_WIDTH }}
      >
        <ColorPanel
          value={props.value}
          swatches={props.swatches}
          alpha={props.alpha}
          onBegin={props.onBegin}
          onEnd={props.onEnd}
          onChange={(next) => {
            changed = true;
            props.onChange(next);
          }}
        />
      </Dialog>
    </>
  );
}

export type GradientStop = { at: number; color: string };
export type Gradient = { angle: number; stops: GradientStop[] };

const PIN = 12;
const BAR = 22;
const DROP_OFF = 28;
const MIN_STOPS = 2;

function placed(stops: readonly GradientStop[], stop: GradientStop): { stops: GradientStop[]; index: number } {
  const before = stops.filter((other) => other.at <= stop.at);
  const after = stops.filter((other) => other.at > stop.at);
  return { stops: [...before, stop, ...after], index: before.length };
}

export function colorAt(stops: readonly GradientStop[], at: number): string {
  const next = stops.findIndex((stop) => stop.at >= at);
  if (next === -1) return stops[stops.length - 1]?.color ?? "#000000";
  if (next === 0) return stops[0].color;
  const from = stops[next - 1];
  const to = stops[next];
  return mixColors(from.color, to.color, to.at === from.at ? 1 : (at - from.at) / (to.at - from.at));
}

export type GradientEditorProps = Gesture & {
  label: string;
  value: Live<Gradient>;
  onChange: (value: Gradient) => void;
  swatches?: Live<readonly string[]>;
  disabled?: Live<boolean>;
  testID?: string;
};

export function GradientEditor(props: GradientEditorProps) {
  const gradient = () => live(props.value);
  const stops = () => gradient().stops;
  const off = () => live(props.disabled ?? false);
  const selected = signal(0);
  const width = signal(1);
  const index = () => Math.min(selected(), stops().length - 1);
  const emit = (next: GradientStop[]): void => props.onChange({ ...gradient(), stops: next });
  const move = (rest: readonly GradientStop[], stop: GradientStop): void => {
    const next = placed(rest, stop);
    emit(next.stops);
    selected.set(next.index);
  };
  const pins: ViewRef[] = [];
  const focusPin = (): void => queueMicrotask(() => pins[index()]?.focus());
  const without = (at: number): GradientStop[] => stops().filter((_, other) => other !== at);
  const remove = (at: number): void => {
    if (stops().length <= MIN_STOPS || off()) return;
    emit(without(at));
    selected.set(Math.max(0, at - 1));
    focusPin();
  };
  const nudge = (at: number, by: number): void => {
    if (off()) return;
    move(without(at), { ...stops()[at], at: roundTo(clampNumber(stops()[at].at + by, 0, 1), 4) });
    focusPin();
  };
  let held: { stop: GradientStop; rest: GradientStop[]; x: number; y: number; moved: boolean } | null = null;
  const grab = (at: number, e: GestureResponderEvent): void => {
    if (off()) return;
    selected.set(at);
    held = { stop: stops()[at], rest: without(at), x: e.pageX, y: e.pageY, moved: false };
  };
  const drag = (e: GestureResponderEvent): void => {
    if (held === null) return;
    if (!held.moved) {
      held.moved = true;
      props.onBegin?.();
    }
    if (Math.abs(e.pageY - held.y) > DROP_OFF && held.rest.length >= MIN_STOPS) {
      emit(held.rest);
      return;
    }
    move(held.rest, { ...held.stop, at: roundTo(clampNumber(held.stop.at + (e.pageX - held.x) / width(), 0, 1), 3) });
  };
  const release = (): void => {
    if (held === null) return;
    if (held.moved) props.onEnd?.();
    held = null;
    focusPin();
  };
  const stopKeys = (at: () => number) =>
    focusKeys({
      ...arrowKeys("x", (by, _, keys) => nudge(at(), by * (keys.shift ? 0.1 : keys.alt ? 0.001 : 0.01))),
      backspace: () => remove(at()),
      delete: () => remove(at()),
    });
  const css = () => `linear-gradient(90deg, ${stops().map((stop) => `${stop.color} ${roundTo(stop.at * 100, 2)}%`).join(", ")})`;
  return (
    <View testID={props.testID} role="group" accessibilityLabel={props.label} style={{ gap: SPACE.md, opacity: off() ? DISABLED_OPACITY : 1 }}>
      <View onTouchMove={drag} onTouchEnd={release} onTouchCancel={release} style={{ height: BAR + PIN + 4, marginHorizontal: PIN / 2 }}>
        <View
          testID={props.testID === undefined ? undefined : `${props.testID}-bar`}
          accessibilityLabel="Add a gradient stop"
          role="button"
          disabled={off()}
          onLayout={(e) => width.set(Math.max(1, e.bounds.size.width))}
          onPress={(e) => {
            const at = roundTo(clampNumber(e.position.x / width(), 0, 1), 3);
            move(stops(), { at, color: colorAt(stops(), at) });
          }}
          style={{ height: BAR, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.lineStrong, backgroundColor: UI.checkerLight, backgroundImage: css(), cursor: off() ? "default" : "copy" }}
          focusVisibleStyle={focusRing()}
        />
        <Each of={stops()} key="index">
          {(stop, at) => {
            const keys = stopKeys(at);
            return (
              <View
                ref={(pin: ViewRef) => (pins[at()] = pin)}
                testID={props.testID === undefined ? undefined : `${props.testID}-stop-${at()}`}
                role="adjustable"
                focusable={!off()}
                accessibilityLabel={`Stop ${at() + 1} of ${stops().length}`}
                accessibilityState={{ selected: index() === at(), disabled: off() }}
                accessibilityValue={{ min: 0, max: 100, now: roundTo(stop().at * 100, 1), text: `${stop().color} at ${roundTo(stop().at * 100, 1)}%` }}
                {...keys}
                onPress={() => selected.set(at())}
                onTouchStart={(e) => grab(at(), e)}
                style={{ position: "absolute", top: BAR + 2, left: stop().at * width() - PIN / 2, width: PIN, height: PIN, borderRadius: RADIUS.sm, borderWidth: 2, borderColor: index() === at() ? UI.accent : UI.textTertiary, backgroundColor: stop().color, zIndex: index() === at() ? 1 : 0, cursor: "ew-resize" }}
                focusVisibleStyle={focusRing()}
              />
            );
          }}
        </Each>
      </View>
      <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.sm }}>
        <ColorField
          testID={props.testID === undefined ? undefined : `${props.testID}-color`}
          label="Stop"
          value={() => stops()[index()]?.color ?? null}
          swatches={props.swatches}
          disabled={props.disabled}
          onBegin={props.onBegin}
          onEnd={props.onEnd}
          onChange={(color) => emit(stops().map((stop, at) => (at === index() ? { ...stop, color } : stop)))}
        />
        <NumberField
          testID={props.testID === undefined ? undefined : `${props.testID}-position`}
          label="Stop position"
          value={() => stops()[index()]?.at ?? null}
          min={0}
          max={1}
          step={0.01}
          factor={100}
          unit="%"
          width={60}
          disabled={props.disabled}
          onBegin={props.onBegin}
          onEnd={props.onEnd}
          onChange={(at) => move(without(index()), { ...stops()[index()], at })}
        />
        <IconButton icon="trash" label="Delete the stop" disabled={() => off() || stops().length <= MIN_STOPS} onPress={() => remove(index())} />
      </View>
      <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.md }}>
        <Text style={{ ...TYPE.small, flexGrow: 1, color: UI.textSecondary }}>Angle</Text>
        <AngleField
          testID={props.testID === undefined ? undefined : `${props.testID}-angle`}
          label="Gradient angle"
          value={() => gradient().angle}
          disabled={props.disabled}
          onBegin={props.onBegin}
          onEnd={props.onEnd}
          onChange={(angle) => props.onChange({ ...gradient(), angle })}
        />
      </View>
    </View>
  );
}

const SNAP_ANGLE = 15;

export function AngleField(props: Gesture & { label: string; value: Live<number>; onChange: (degrees: number) => void; disabled?: Live<boolean>; testID?: string }) {
  const size = CONTROL_HEIGHT.md;
  const off = () => live(props.disabled ?? false);
  let dial: ViewRef | undefined;
  let origin: { x: number; y: number; moved: boolean } | null = null;
  const keys = focusKeys(
    arrowKeys("both", (x, y, held) => {
      if (!off()) props.onChange(live(props.value) + (x + y) * (held.shift ? SNAP_ANGLE : 1));
    }),
  );
  const turn = (e: GestureResponderEvent): void => {
    if (origin === null) return;
    const [x, y] = [e.pageX - origin.x, e.pageY - origin.y];
    if (Math.hypot(x, y) < 2) return;
    if (!origin.moved) {
      origin.moved = true;
      props.onBegin?.();
    }
    const degrees = (Math.round((Math.atan2(x, -y) * 180) / Math.PI) + 360) % 360;
    props.onChange(e.modifiers.shift ? (Math.round(degrees / SNAP_ANGLE) * SNAP_ANGLE) % 360 : degrees);
  };
  const release = (): void => {
    if (origin === null) return;
    if (origin.moved) props.onEnd?.();
    origin = null;
    dial?.focus();
  };
  return (
    <View style={{ flexDirection: "row", alignItems: "center", gap: SPACE.md }}>
      <View
        ref={(node: ViewRef) => (dial = node)}
        testID={props.testID === undefined ? undefined : `${props.testID}-dial`}
        role="adjustable"
        focusable={!off()}
        accessibilityLabel={`${props.label} dial`}
        accessibilityState={{ disabled: off() }}
        accessibilityValue={{ text: `${roundTo(live(props.value), 1)}°` }}
        {...keys}
        onTouchStart={(e) => {
          if (!off()) origin = { x: e.pageX - e.locationX + size / 2, y: e.pageY - e.locationY + size / 2, moved: false };
        }}
        onTouchMove={turn}
        onTouchEnd={release}
        onTouchCancel={release}
        style={{ width: size, height: size, borderRadius: size / 2, borderWidth: 1, borderColor: UI.lineStrong, backgroundColor: UI.raised, cursor: off() ? "default" : "grab", opacity: off() ? DISABLED_OPACITY : 1 }}
        hoverStyle={off() ? null : { backgroundColor: UI.hover }}
        focusVisibleStyle={focusRing()}
      >
        <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, alignItems: "center", transform: `rotate(${live(props.value)}deg)`, pointerEvents: "none" }}>
          <View style={{ width: 2, height: 8, marginTop: 2, borderRadius: 1, backgroundColor: UI.text }} />
        </View>
      </View>
      <NumberField testID={props.testID} label={props.label} value={props.value} unit="°" width={64} disabled={props.disabled} onBegin={props.onBegin} onEnd={props.onEnd} onChange={props.onChange} />
    </View>
  );
}
