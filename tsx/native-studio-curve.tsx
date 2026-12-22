import { Canvas, Text, View, signal, type GestureResponderEvent, type ViewRef } from "nsh";
import { Button as Pressable } from "nsh/base";

import { hint } from "./native-studio-buttons";
import { NumberField } from "./native-studio-fields";
import { arrowKeys, focusKeys } from "./native-studio-keys";
import { clampNumber, roundTo, type Gesture } from "./native-studio-number";
import { DISABLED_OPACITY, RADIUS, SPACE, TYPE, UI, focusRing, live, type Live } from "./native-studio-theme";

export type Bezier = readonly [x1: number, y1: number, x2: number, y2: number];
export type CurvePreset = { id: string; title: string; value: Bezier };

export const CURVE_PRESETS: readonly CurvePreset[] = [
  { id: "linear", title: "Linear", value: [0, 0, 1, 1] },
  { id: "ease", title: "Ease", value: [0.25, 0.1, 0.25, 1] },
  { id: "ease-in", title: "Ease in", value: [0.42, 0, 1, 1] },
  { id: "ease-out", title: "Ease out", value: [0, 0, 0.58, 1] },
  { id: "ease-in-out", title: "Ease in and out", value: [0.42, 0, 0.58, 1] },
  { id: "sharp-in", title: "Sharp in", value: [0.7, 0, 0.84, 0] },
  { id: "sharp-out", title: "Sharp out", value: [0.16, 1, 0.3, 1] },
  { id: "sharp-in-out", title: "Sharp in and out", value: [0.83, 0, 0.17, 1] },
  { id: "overshoot-in", title: "Pull back", value: [0.36, 0, 0.66, -0.56] },
  { id: "overshoot-out", title: "Overshoot", value: [0.34, 1.56, 0.64, 1] },
];

const PLOT_HEIGHT = 176;
const PAD_X = 16;
const PAD_Y = 40;
const KNOB = 12;
const HIT = 22;
const THUMBNAIL = 26;
const Y_LIMIT = { min: -1, max: 2 };
const KNOB_STEP = 0.01;

function sameCurve(a: Bezier, b: Bezier): boolean {
  return a.every((value, index) => Math.abs(value - b[index]) < 5e-4);
}

function CurveThumbnail(props: { value: Bezier; on: () => boolean }) {
  return (
    <Canvas
      importantForAccessibility="no-hide-descendants"
      style={{ width: THUMBNAIL, height: THUMBNAIL, pointerEvents: "none" }}
      draw={(cx, size) => {
        const [x1, y1, x2, y2] = props.value;
        const inset = 7;
        const x = (value: number) => inset + value * (size.width - inset * 2);
        const y = (value: number) => size.height - inset - value * (size.height - inset * 2);
        cx.strokeStyle = props.on() ? UI.accent : UI.textSecondary;
        cx.lineWidth = 1.5;
        cx.lineCap = "round";
        cx.beginPath();
        cx.moveTo(x(0), y(0));
        cx.bezierCurveTo(x(x1), y(y1), x(x2), y(y2), x(1), y(1));
        cx.stroke();
      }}
    />
  );
}

export type CurveEditorProps = Gesture & {
  label: string;
  value: Live<Bezier>;
  onChange: (value: Bezier) => void;
  presets?: readonly CurvePreset[];
  disabled?: Live<boolean>;
  testID?: string;
};

export function CurveEditor(props: CurveEditorProps) {
  const curve = () => live(props.value);
  const off = () => live(props.disabled ?? false);
  const width = signal(0);
  const plotWidth = () => Math.max(1, width() - PAD_X * 2);
  const plotHeight = PLOT_HEIGHT - PAD_Y * 2;
  const x = (value: number) => PAD_X + value * plotWidth();
  const y = (value: number) => PLOT_HEIGHT - PAD_Y - value * plotHeight;
  const place = (knob: 0 | 1, to: [number, number]): void => {
    const next = [...curve()] as [number, number, number, number];
    next[knob * 2] = roundTo(clampNumber(to[0], 0, 1), 3);
    next[knob * 2 + 1] = roundTo(clampNumber(to[1], Y_LIMIT.min, Y_LIMIT.max), 3);
    props.onChange(next);
  };
  const Knob = (knob: { which: 0 | 1 }) => {
    let grip: ViewRef | undefined;
    let held: { x: number; y: number; at: [number, number]; moved: boolean } | null = null;
    const at = (): [number, number] => [curve()[knob.which * 2], curve()[knob.which * 2 + 1]];
    const release = (): void => {
      if (held === null) return;
      if (held.moved) props.onEnd?.();
      held = null;
      grip?.focus();
    };
    const keys = focusKeys(
      arrowKeys("both", (right, up, held) => {
        const by = KNOB_STEP * (held.shift ? 10 : held.alt ? 0.1 : 1);
        if (!off()) place(knob.which, [at()[0] + right * by, at()[1] + up * by]);
      }),
    );
    return (
      <View
        ref={(node: ViewRef) => (grip = node)}
        testID={props.testID === undefined ? undefined : `${props.testID}-knob-${knob.which + 1}`}
        role="adjustable"
        focusable={!off()}
        accessibilityLabel={`${props.label}: ${knob.which === 0 ? "start" : "end"} handle`}
        accessibilityState={{ disabled: off() }}
        accessibilityValue={{ text: `${at()[0]}, ${at()[1]}` }}
        {...keys}
        onTouchStart={(e: GestureResponderEvent) => {
          if (!off()) held = { x: e.pageX, y: e.pageY, at: at(), moved: false };
        }}
        onTouchMove={(e: GestureResponderEvent) => {
          if (held === null) return;
          if (!held.moved) {
            held.moved = true;
            props.onBegin?.();
          }
          place(knob.which, [held.at[0] + (e.pageX - held.x) / plotWidth(), held.at[1] - (e.pageY - held.y) / plotHeight]);
        }}
        onTouchEnd={release}
        onTouchCancel={release}
        style={{ position: "absolute", left: x(at()[0]) - HIT / 2, top: clampNumber(y(at()[1]), KNOB / 2, PLOT_HEIGHT - KNOB / 2) - HIT / 2, width: HIT, height: HIT, borderRadius: HIT / 2, alignItems: "center", justifyContent: "center", cursor: off() ? "default" : "grab" }}
        focusVisibleStyle={focusRing(-3)}
      >
        <View style={{ width: KNOB, height: KNOB, borderRadius: KNOB / 2, borderWidth: 2, borderColor: UI.accent, backgroundColor: UI.field, pointerEvents: "none" }} />
      </View>
    );
  };
  const part = (index: 0 | 1 | 2 | 3, name: string, caption: string) => (
    <NumberField
      testID={props.testID === undefined ? undefined : `${props.testID}-${caption.toLowerCase()}`}
      label={`${props.label}: ${name}`}
      prefix={caption}
      value={() => curve()[index]}
      min={index % 2 === 0 ? 0 : Y_LIMIT.min}
      max={index % 2 === 0 ? 1 : Y_LIMIT.max}
      step={0.01}
      decimals={2}
      size="sm"
      grow
      disabled={props.disabled}
      onBegin={props.onBegin}
      onEnd={props.onEnd}
      onChange={(value) => props.onChange(curve().map((old, at) => (at === index ? value : old)) as unknown as Bezier)}
    />
  );
  return (
    <View testID={props.testID} role="group" accessibilityLabel={props.label} style={{ gap: SPACE.md, opacity: off() ? DISABLED_OPACITY : 1 }}>
      <View onLayout={(e) => width.set(e.bounds.size.width)} style={{ height: PLOT_HEIGHT, borderRadius: RADIUS.control, borderWidth: 1, borderColor: UI.fieldLine, backgroundColor: UI.field, overflow: "hidden" }}>
        <Canvas
          importantForAccessibility="no-hide-descendants"
          style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, pointerEvents: "none" }}
          draw={(cx) => {
            const [x1, y1, x2, y2] = curve();
            cx.lineWidth = 1;
            cx.strokeStyle = UI.line;
            for (let line = 0; line <= 4; line++) {
              const across = Math.round(x(line / 4)) + 0.5;
              const down = Math.round(y(line / 4)) + 0.5;
              cx.beginPath();
              cx.moveTo(across, y(1));
              cx.lineTo(across, y(0));
              cx.moveTo(x(0), down);
              cx.lineTo(x(1), down);
              cx.stroke();
            }
            cx.strokeStyle = UI.textTertiary;
            cx.beginPath();
            cx.moveTo(x(0), y(0));
            cx.lineTo(x(x1), y(y1));
            cx.moveTo(x(1), y(1));
            cx.lineTo(x(x2), y(y2));
            cx.stroke();
            cx.strokeStyle = UI.accent;
            cx.lineWidth = 2;
            cx.lineCap = "round";
            cx.beginPath();
            cx.moveTo(x(0), y(0));
            cx.bezierCurveTo(x(x1), y(y1), x(x2), y(y2), x(1), y(1));
            cx.stroke();
          }}
        />
        <Knob which={0} />
        <Knob which={1} />
      </View>
      <View style={{ flexDirection: "row", gap: SPACE.xs }}>
        {part(0, "start x", "X1")}
        {part(1, "start y", "Y1")}
        {part(2, "end x", "X2")}
        {part(3, "end y", "Y2")}
      </View>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: SPACE.xs }}>
        {(props.presets ?? CURVE_PRESETS).map((preset) => {
          const on = () => sameCurve(curve(), preset.value);
          return (
            <Pressable
              accessibilityLabel={`${props.label}: ${preset.title}`}
              selected={on()}
              disabled={off()}
              tooltip={hint(() => preset.title)}
              onPress={() => props.onChange(preset.value)}
              style={{ width: THUMBNAIL, height: THUMBNAIL, borderRadius: RADIUS.control, backgroundColor: on() ? UI.accentSoft : UI.raised }}
              hoverStyle={on() ? null : { backgroundColor: UI.hover }}
              focusVisibleStyle={focusRing()}
            >
              <CurveThumbnail value={preset.value} on={on} />
            </Pressable>
          );
        })}
      </View>
      <Text testID={props.testID === undefined ? undefined : `${props.testID}-name`} style={{ ...TYPE.small, color: UI.textTertiary }}>
        {(props.presets ?? CURVE_PRESETS).find((preset) => sameCurve(curve(), preset.value))?.title ?? "Custom curve"}
      </Text>
    </View>
  );
}
