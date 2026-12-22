import { Text, View, type JSX, type TextStyle, type ViewStyle } from "nsh";
import { Button, Slider } from "nsh/base";

import { DISABLED_OPACITY, FIGURES, PALETTES, RADIUS, TRACK_PALETTES, TYPE } from "./native-studio-theme";

const DARK = PALETTES.dark;
const TRACK = TRACK_PALETTES.dark;

export const INK = {
  bg: DARK.base,
  panel: DARK.panel,
  card: DARK.raised,
  border: DARK.fieldLine,
  text: DARK.text,
  muted: DARK.textSecondary,
  faint: DARK.textTertiary,
  blue: DARK.accent,
  blueSoft: DARK.accentSoft,
  amber: DARK.warning,
  amberSoft: DARK.warningSoft,
  emerald: DARK.success,
  emeraldSoft: DARK.successSoft,
  violet: TRACK.violet.line,
  teal: TRACK.teal.line,
  // why: the browser Studio's timeline tints an image layer this colour (30-timeline.js kindColor).
  image: "#4fcfb0",
  cyan: TRACK.blue.line,
  rose: DARK.danger,
  white: "#ffffff",
  stage: DARK.sunken,
  stageBorder: DARK.line,
} as const;

export const STUDIO_FONT_SIZE = TYPE.body.fontSize;
export const TRACK_HEIGHT = 24;
const ICON_SIZE = 28;

export const LABEL: TextStyle = { color: INK.muted, fontSize: TYPE.small.fontSize, fontWeight: 600 };
export const TABULAR = FIGURES;
export const TRACK_STYLE: ViewStyle = { height: 18, justifyContent: "center" };
export const INDICATOR_STYLE: ViewStyle = { height: 3, borderRadius: 2, backgroundColor: INK.border };
export const RANGE_STYLE: ViewStyle = { height: 3, borderRadius: 2, backgroundColor: INK.blue };
export const THUMB_STYLE: ViewStyle = { width: 12, height: 12, borderRadius: 6, backgroundColor: INK.text };
export const PANEL_STYLE: ViewStyle = { backgroundColor: INK.panel, borderRadius: RADIUS.panel, borderWidth: 1, borderColor: INK.border };

export function disabled(is: boolean): ViewStyle {
  return is ? { opacity: DISABLED_OPACITY } : {};
}

type ButtonTone = "default" | "accent" | "danger";

function buttonOn(props: { selected?: () => boolean }): boolean {
  return props.selected?.() ?? false;
}

function buttonOff(props: { disabled?: () => boolean }): boolean {
  return props.disabled?.() ?? false;
}

function buttonStyle(on: boolean, off: boolean, tone: ButtonTone, width: number | undefined, square: boolean): ViewStyle {
  const border = on || tone === "accent" ? INK.blue : tone === "danger" ? INK.rose : INK.border;
  const background = on || tone === "accent" ? INK.blueSoft : INK.card;
  const box: ViewStyle = square ? { width: ICON_SIZE, height: ICON_SIZE, paddingLeft: 0, paddingRight: 0 } : { minWidth: width, height: 28, paddingLeft: 10, paddingRight: 10 };
  return {
    ...box,
    borderRadius: RADIUS.control,
    borderWidth: 1,
    borderColor: border,
    backgroundColor: background,
    alignItems: "center",
    justifyContent: "center",
    ...disabled(off),
  };
}

function buttonTextStyle(on: boolean, off: boolean, tone: ButtonTone, square: boolean): TextStyle {
  if (square) return { color: INK.text, fontSize: 14, fontWeight: 500 };
  const color = off ? INK.faint : on || tone === "accent" ? INK.text : tone === "danger" ? INK.rose : INK.muted;
  return { color, fontSize: STUDIO_FONT_SIZE, fontWeight: 600 };
}

export function StudioButton(props: {
  label: string;
  onPress: () => void;
  selected?: () => boolean;
  disabled?: () => boolean;
  testID?: string;
  children: string;
  width?: number;
  square?: boolean;
  tone?: ButtonTone;
}) {
  const tone = props.tone ?? "default";
  const square = props.square === true;
  return (
    <Button
      testID={props.testID}
      accessibilityLabel={props.label}
      accessibilityState={{ selected: buttonOn(props), disabled: buttonOff(props) || undefined }}
      selected={buttonOn(props)}
      disabled={buttonOff(props)}
      onPress={props.onPress}
      style={buttonStyle(buttonOn(props), buttonOff(props), tone, props.width, square)}
    >
      <Text style={buttonTextStyle(buttonOn(props), buttonOff(props), tone, square)}>{props.children}</Text>
    </Button>
  );
}

export type DragHandlers = { onDragStart?: () => void; onDragEnd?: () => void };

export function StudioSlider(props: {
  testID?: string;
  label: string;
  style?: ViewStyle;
  min: number;
  max: number;
  step: number;
  value: () => number;
  onChange: (value: number) => void;
  thumbStyle?: ViewStyle;
  disabled?: boolean;
} & DragHandlers) {
  let dragging = false;
  return (
    <Slider
      testID={props.testID}
      accessibilityLabel={props.label}
      style={props.style}
      min={props.min}
      max={props.max}
      step={props.step}
      value={props.value()}
      disabled={props.disabled ?? false}
      onChange={(e) => {
        if (props.disabled === true) return;
        // why: nsh's Slider reports no drag start, so the first change of a press opens the gesture.
        if (!dragging) {
          dragging = true;
          props.onDragStart?.();
        }
        props.onChange(e.value as number);
      }}
      onChangeEnd={() => {
        if (!dragging) return;
        dragging = false;
        props.onDragEnd?.();
      }}
      trackStyle={TRACK_STYLE}
      indicatorStyle={INDICATOR_STYLE}
      rangeStyle={RANGE_STYLE}
      thumbStyle={props.thumbStyle ?? THUMB_STYLE}
    />
  );
}

export function Kbd(props: { children: string }) {
  return (
    <View style={{ paddingHorizontal: 6, height: 20, borderRadius: 4, borderWidth: 1, borderColor: INK.border, backgroundColor: INK.card, alignItems: "center", justifyContent: "center", minWidth: 20 }}>
      <Text style={{ color: INK.text, fontSize: 11, fontWeight: 600 }}>{props.children}</Text>
    </View>
  );
}

export function Row(props: { children: JSX.Element; gap?: number; style?: ViewStyle }) {
  return <View style={{ flexDirection: "row", alignItems: "center", gap: props.gap ?? 8, ...props.style }}>{props.children}</View>;
}

export function Spacer(props: { width?: number }) {
  return <View style={{ width: props.width ?? 8 }} />;
}
