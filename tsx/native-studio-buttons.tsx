import { Text, View, keymap, type JSX, type ViewStyle } from "nsh";
import { Button as Pressable, Radio, RadioGroup, Switch as SwitchBase, Tooltip } from "nsh/base";

import { Icon, type IconName } from "./native-studio-icons";
import { CONTROL_HEIGHT, DISABLED_OPACITY, MOTION, RADIUS, SPACE, TOOLTIP_DELAY, TYPE, UI, focusRing, live, motionDuration, type ControlSize, type Live } from "./native-studio-theme";

const ICON_IN: Record<ControlSize, number> = { sm: 14, md: 16, lg: 18 };
const PADDING_IN: Record<ControlSize, number> = { sm: 8, md: 10, lg: 14 };
const DOT = 6;
const SLOT = 16;
const SWITCH = { width: 28, height: 16, thumb: 12 };

export function Kbd(props: { keys: string }) {
  return (
    <View style={{ height: 16, minWidth: 16, paddingHorizontal: 4, borderRadius: RADIUS.sm, backgroundColor: UI.hover, alignItems: "center", justifyContent: "center" }}>
      <Text style={{ ...TYPE.micro, color: UI.textSecondary }}>{keymap.label(props.keys)}</Text>
    </View>
  );
}

export function hint(label: () => string, shortcut?: string): JSX.Element {
  return (
    <Tooltip
      placement="bottom"
      offset={6}
      margin={8}
      delay={TOOLTIP_DELAY}
      startingStyle={{ opacity: 0 }}
      endingStyle={{ opacity: 0 }}
      style={{
        flexDirection: "row",
        alignItems: "center",
        gap: SPACE.md,
        paddingHorizontal: SPACE.md,
        height: 24,
        borderRadius: RADIUS.control,
        borderWidth: 1,
        borderColor: UI.lineStrong,
        backgroundColor: UI.overlay,
        boxShadow: UI.popShadow,
        transitionProperty: "opacity",
        transitionDuration: motionDuration(MOTION.fast),
      }}
    >
      <Text style={{ ...TYPE.small, color: UI.text }}>{label()}</Text>
      {shortcut === undefined ? null : <Kbd keys={shortcut} />}
    </Tooltip>
  );
}

export type ButtonTone = "neutral" | "primary" | "danger" | "ghost";

type ButtonFace = { rest: ViewStyle; hover: ViewStyle; press: ViewStyle; ink: string };

function buttonFace(tone: ButtonTone, on: boolean): ButtonFace {
  if (on) return { rest: { backgroundColor: UI.accentSoft }, hover: { backgroundColor: UI.accentSoft }, press: { backgroundColor: UI.selection }, ink: UI.accent };
  switch (tone) {
    case "primary":
      return { rest: { backgroundColor: UI.accentFill }, hover: { backgroundColor: UI.accentFillHover }, press: { backgroundColor: UI.accentFill }, ink: UI.onAccent };
    case "danger":
      return { rest: { backgroundColor: UI.dangerFill }, hover: { backgroundColor: UI.dangerFillHover }, press: { backgroundColor: UI.dangerFill }, ink: UI.onDanger };
    case "ghost":
      return { rest: { backgroundColor: "transparent" }, hover: { backgroundColor: UI.hover }, press: { backgroundColor: UI.pressed }, ink: UI.textSecondary };
    case "neutral":
      return { rest: { backgroundColor: UI.raised }, hover: { backgroundColor: UI.hover }, press: { backgroundColor: UI.pressed }, ink: UI.text };
  }
}

type PressableProps = {
  label: Live<string>;
  onPress: () => void;
  size?: ControlSize;
  disabled?: Live<boolean>;
  selected?: Live<boolean>;
  shortcut?: string;
  needs?: string;
  testID?: string;
};

export type ButtonProps = PressableProps & {
  tone?: ButtonTone;
  icon?: Live<IconName>;
  busy?: Live<boolean>;
  accessibilityLabel?: string;
  tooltip?: string;
  style?: ViewStyle;
};

export function Button(props: ButtonProps) {
  const size = () => props.size ?? "md";
  const off = () => live(props.disabled ?? false);
  const face = () => buttonFace(props.tone ?? "neutral", live(props.selected ?? false));
  return (
    <Pressable
      testID={props.testID}
      accessibilityLabel={props.accessibilityLabel ?? live(props.label)}
      selected={live(props.selected ?? false)}
      busy={live(props.busy ?? false)}
      disabled={off()}
      onPress={props.onPress}
      tooltip={props.tooltip === undefined && props.shortcut === undefined ? undefined : hint(() => props.tooltip ?? live(props.label), props.shortcut)}
      style={{
        height: CONTROL_HEIGHT[size()],
        paddingHorizontal: PADDING_IN[size()],
        flexDirection: "row",
        alignItems: "center",
        justifyContent: "center",
        gap: SPACE.sm,
        flexShrink: 0,
        borderRadius: RADIUS.control,
        opacity: off() ? DISABLED_OPACITY : 1,
        ...face().rest,
        ...props.style,
      }}
      hoverStyle={off() ? null : face().hover}
      activeStyle={off() ? null : face().press}
      focusVisibleStyle={focusRing()}
    >
      {props.icon === undefined ? null : <Icon name={props.icon} size={ICON_IN[size()] - 2} color={() => face().ink} />}
      <Text style={{ ...(size() === "sm" ? TYPE.small : TYPE.body), fontWeight: 500, color: face().ink, numberOfLines: 1 }}>{live(props.label)}</Text>
    </Pressable>
  );
}

export type IconButtonProps = PressableProps & { icon: Live<IconName>; tone?: "plain" | "danger"; color?: Live<string> };

export function IconButton(props: IconButtonProps) {
  const size = () => props.size ?? "md";
  const off = () => live(props.disabled ?? false);
  const on = () => live(props.selected ?? false);
  const ink = (): string => {
    if (props.color !== undefined) return live(props.color);
    if (on()) return UI.accent;
    return props.tone === "danger" ? UI.danger : UI.textSecondary;
  };
  return (
    <Pressable
      testID={props.testID}
      accessibilityLabel={live(props.label)}
      accessibilityState={props.selected === undefined ? undefined : { pressed: on() }}
      selected={on()}
      disabled={off()}
      onPress={props.onPress}
      accessibilityHint={off() ? props.needs : undefined}
      tooltip={hint(() => (off() && props.needs !== undefined ? `${live(props.label)}. ${props.needs}` : live(props.label)), props.shortcut)}
      style={{
        width: CONTROL_HEIGHT[size()],
        height: CONTROL_HEIGHT[size()],
        alignItems: "center",
        justifyContent: "center",
        flexShrink: 0,
        borderRadius: RADIUS.control,
        backgroundColor: on() ? UI.accentSoft : "transparent",
        opacity: off() ? DISABLED_OPACITY : 1,
      }}
      hoverStyle={off() || on() ? null : { backgroundColor: UI.hover }}
      activeStyle={off() ? null : { backgroundColor: on() ? UI.selection : UI.pressed }}
      focusVisibleStyle={focusRing()}
    >
      <Icon name={props.icon} size={ICON_IN[size()]} color={ink} />
    </Pressable>
  );
}

export type SegmentOption<T extends string> = { value: T; label: string; icon?: IconName; shortcut?: string; disabled?: Live<boolean> };

export function Segmented<T extends string>(props: {
  label: string;
  options: readonly SegmentOption<T>[];
  value: Live<T | null>;
  onChange: (value: T) => void;
  size?: ControlSize;
  disabled?: Live<boolean>;
  grow?: boolean;
  testID?: string;
}) {
  const height = CONTROL_HEIGHT[props.size ?? "md"];
  const off = (option: SegmentOption<T>) => live(props.disabled ?? false) || live(option.disabled ?? false);
  const chosen = (option: SegmentOption<T>) => live<T | null>(props.value) === option.value;
  return (
    <RadioGroup
      testID={props.testID}
      accessibilityLabel={props.label}
      axis="horizontal"
      style={{ flexDirection: "row", height, padding: 2, borderRadius: RADIUS.control, backgroundColor: UI.raised, flexGrow: props.grow ? 1 : 0, flexShrink: 0 }}
    >
      {props.options.map((option) => (
        <Radio
          accessibilityLabel={`${props.label}: ${option.label}`}
          checked={chosen(option)}
          disabled={off(option)}
          onChange={() => props.onChange(option.value)}
          tooltip={option.icon === undefined ? undefined : hint(() => option.label, option.shortcut)}
          style={{
            flexGrow: 1,
            minWidth: height + 2,
            paddingHorizontal: option.icon === undefined ? SPACE.md : 0,
            alignItems: "center",
            justifyContent: "center",
            borderRadius: RADIUS.control - 1,
            backgroundColor: chosen(option) ? UI.segment : "transparent",
            opacity: off(option) ? DISABLED_OPACITY : 1,
          }}
          hoverStyle={chosen(option) || off(option) ? null : { backgroundColor: UI.hover }}
          focusVisibleStyle={focusRing(0)}
        >
          {option.icon === undefined ? (
            <Text style={{ ...TYPE.small, fontWeight: 500, color: chosen(option) ? UI.text : UI.textSecondary, numberOfLines: 1 }}>{option.label}</Text>
          ) : (
            <Icon name={option.icon} size={14} color={() => (chosen(option) ? UI.text : UI.textSecondary)} />
          )}
        </Radio>
      ))}
    </RadioGroup>
  );
}

export function Switch(props: { label: string; value: Live<boolean>; onChange: (value: boolean) => void; disabled?: Live<boolean>; testID?: string }) {
  const on = () => live(props.value);
  const off = () => live(props.disabled ?? false);
  return (
    <SwitchBase
      testID={props.testID}
      accessibilityLabel={props.label}
      checked={on()}
      disabled={off()}
      onChange={(e) => props.onChange(e.checked)}
      hitSlop={4}
      style={{ borderRadius: SWITCH.height / 2, opacity: off() ? DISABLED_OPACITY : 1 }}
      focusVisibleStyle={focusRing()}
      trackStyle={{ width: SWITCH.width, height: SWITCH.height, padding: 2, borderRadius: SWITCH.height / 2, backgroundColor: on() ? UI.accentFill : UI.lineStrong, transitionProperty: "background-color", transitionDuration: motionDuration(MOTION.base) }}
      thumbStyle={{ width: SWITCH.thumb, height: SWITCH.thumb, borderRadius: SWITCH.thumb / 2, backgroundColor: UI.onAccent, transform: `translateX(${on() ? SWITCH.width - SWITCH.thumb - 4 : 0}px)`, transitionProperty: "transform", transitionDuration: motionDuration(MOTION.base) }}
    />
  );
}

export function ResetDot(props: { label: string; changed: Live<boolean>; onReset: () => void; disabled?: Live<boolean>; testID?: string }) {
  const shown = () => live(props.changed) && !live(props.disabled ?? false);
  return (
    <View style={{ width: SLOT, height: SLOT, flexShrink: 0 }}>
      <If when={shown()}>
        <Pressable
          testID={props.testID}
          accessibilityLabel={`Reset ${props.label}`}
          tooltip={hint(() => `Reset ${props.label}`)}
          onPress={props.onReset}
          style={{ width: SLOT, height: SLOT, borderRadius: RADIUS.sm, alignItems: "center", justifyContent: "center" }}
          hoverStyle={{ backgroundColor: UI.hover }}
          focusVisibleStyle={focusRing(0)}
        >
          <View style={{ width: DOT, height: DOT, borderRadius: DOT / 2, backgroundColor: UI.accent }} />
        </Pressable>
      </If>
    </View>
  );
}

export type KeyframeState = "none" | "animated" | "key";

const KEYFRAME_ICON: Record<KeyframeState, IconName> = { none: "keyframe", animated: "keyframeHalf", key: "keyframeFilled" };

export type KeyframeSlot = {
  state: Live<KeyframeState>;
  onToggle: () => void;
  onPrevious?: () => void;
  onNext?: () => void;
};

export function KeyframeToggle(props: KeyframeSlot & { label: string; disabled?: Live<boolean>; testID?: string }) {
  const state = () => live(props.state);
  const step = (icon: "chevronLeft" | "chevronRight", label: string, go: () => void) => (
    <Pressable
      accessibilityLabel={`${label} keyframe on ${props.label}`}
      disabled={state() === "none"}
      onPress={go}
      style={{ width: 12, height: SLOT, alignItems: "center", justifyContent: "center", borderRadius: RADIUS.sm, opacity: state() === "none" ? 0 : 1 }}
      hoverStyle={{ backgroundColor: UI.hover }}
      focusVisibleStyle={focusRing(0)}
    >
      <Icon name={icon} size={10} />
    </Pressable>
  );
  return (
    <View style={{ flexDirection: "row", alignItems: "center", flexShrink: 0 }}>
      {props.onPrevious === undefined ? null : step("chevronLeft", "Previous", props.onPrevious)}
      <Pressable
        testID={props.testID}
        accessibilityLabel={`${state() === "key" ? "Remove" : "Add"} keyframe on ${props.label}`}
        accessibilityState={{ pressed: state() === "key" }}
        tooltip={hint(() => (state() === "key" ? "Remove keyframe" : "Add keyframe"))}
        disabled={live(props.disabled ?? false)}
        onPress={props.onToggle}
        style={{ width: SLOT, height: SLOT, alignItems: "center", justifyContent: "center", borderRadius: RADIUS.sm, opacity: live(props.disabled ?? false) ? DISABLED_OPACITY : 1 }}
        hoverStyle={{ backgroundColor: UI.hover }}
        focusVisibleStyle={focusRing(0)}
      >
        <Icon name={() => KEYFRAME_ICON[state()]} size={14} color={() => (state() === "none" ? UI.textTertiary : UI.keyframe)} />
      </Pressable>
      {props.onNext === undefined ? null : step("chevronRight", "Next", props.onNext)}
    </View>
  );
}
