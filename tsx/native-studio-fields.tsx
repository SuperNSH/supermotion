import { effect, Text, View, signal, untracked, type GestureResponderEvent, type InputRef, type InputStyle, type JSX, type Modifiers, type MouseEvent, type TextStyle, type ViewRef, type ViewStyle } from "nsh";
import { Input, Select as SelectBase, Slider as SliderBase } from "nsh/base";

import { Icon, type IconName } from "./native-studio-icons";
import { arrowKeys, focusKeys, typingIn, type KeyActions } from "./native-studio-keys";
import { numberModel, type Gesture, type NumberModel, type NumberSpec } from "./native-studio-number";
import { CONTROL_HEIGHT, DISABLED_OPACITY, DRAG_SLOP, FIGURES, RADIUS, SPACE, TYPE, UI, focusRing, live, popupSurface, type ControlSize, type Live } from "./native-studio-theme";

const SEARCH_FROM = 10;
const LIST_HEIGHT = 320;
const NUMBER_WIDTH = 72;
const SLIDER_NUMBER_WIDTH = 52;
const RAIL = 3;
const THUMB = 11;

export type ScrubHandlers = {
  onTouchStart: (e: GestureResponderEvent) => void;
  onTouchMove: (e: GestureResponderEvent) => void;
  onTouchEnd: () => void;
  onTouchCancel: () => void;
  onMouseMove: (e: MouseEvent) => void;
};

export type Scrub = { handlers: ScrubHandlers; dragging: () => boolean; dragged: () => boolean };

export function scrub(model: NumberModel, gesture: Gesture): Scrub {
  const dragging = signal(false);
  let from: { x: number; raw: number | null } | null = null;
  let start: number | null = null;
  let keys: Modifiers | null = null;
  let moved = false;
  const finish = (): void => {
    from = null;
    if (!dragging()) return;
    dragging.set(false);
    gesture.onEnd?.();
  };
  return {
    dragging,
    dragged: () => moved,
    handlers: {
      onTouchStart: (e) => {
        moved = false;
        keys = e.modifiers;
        const value = model.current();
        if ((value === null && !model.mixed()) || model.disabled()) return;
        start = value;
        from = { x: e.pageX, raw: value };
      },
      onTouchMove: (e) => {
        if (from === null) return;
        const by = Math.round(e.pageX - from.x);
        if (!moved && Math.abs(by) < DRAG_SLOP) return;
        if (!moved) {
          moved = true;
          dragging.set(true);
          gesture.onBegin?.();
        }
        const held = keys ?? e.modifiers;
        if (from.raw === null) model.nudgeEach(by, held);
        else model.set(model.stepped(from.raw, by, held));
        from = { x: from.x + by, raw: from.raw === null ? null : model.stepped(from.raw, by, held) };
      },
      onTouchEnd: finish,
      onTouchCancel: () => {
        if (dragging() && start !== null) model.set(start);
        finish();
      },
      // why: a touch event keeps the modifier keys of the press, and only mouse moves report the ones held now.
      onMouseMove: (e) => {
        keys = e.modifiers;
      },
    },
  };
}

const OPENING_KEYS: readonly [key: string, text: string][] = [...[..."0123456789."].map((digit): [string, string] => [digit, digit]), ["minus", "-"], ["=", "="], ["shift+=", "+"], ["shift+9", "("]];

function fieldBox(size: ControlSize, active: boolean): ViewStyle {
  return {
    height: CONTROL_HEIGHT[size],
    borderRadius: RADIUS.control,
    borderWidth: 1,
    borderColor: active ? UI.focus : UI.fieldLine,
    backgroundColor: UI.field,
  };
}

function inputText(): InputStyle {
  return { ...TYPE.small, color: UI.text, placeholderColor: UI.textTertiary };
}

export type NumberFieldProps = NumberSpec & {
  label: string;
  prefix?: string;
  icon?: IconName;
  size?: ControlSize;
  width?: number;
  grow?: boolean;
  testID?: string;
  model?: NumberModel;
  scope?: () => unknown;
};

export function NumberField(props: NumberFieldProps) {
  const model = props.model ?? numberModel(props);
  const drag = scrub(model, props);
  const editing = signal(false);
  const draft = signal("");
  let box: ViewRef | undefined;
  let open = false;
  const edit = (text: string): void => {
    if (model.disabled()) return;
    open = true;
    draft.set(text);
    editing.set(true);
  };
  const close = (keep: boolean): void => {
    if (!open) return;
    open = false;
    if (keep && draft().trim() !== "") model.enter(draft());
    editing.set(false);
  };
  effect(() => {
    props.scope?.();
    untracked(() => close(false));
  });
  const leave = (keep: boolean): void => {
    close(keep);
    queueMicrotask(() => box?.focus());
  };
  const opening: KeyActions = Object.fromEntries(OPENING_KEYS.map(([key, text]) => [key, () => edit(text)]));
  const boxKeys = focusKeys({ ...arrowKeys("y", (_, by, keys) => model.nudge(by, keys)), ...opening });
  return (
    <View
      ref={(node: ViewRef) => (box = node)}
      testID={props.testID}
      role={editing() ? "none" : "spinbutton"}
      accessible={!editing()}
      focusable={!editing() && !model.disabled()}
      accessibilityLabel={props.label}
      accessibilityState={{ disabled: model.disabled() }}
      accessibilityValue={{ min: props.min, max: props.max, now: model.shown() ?? undefined, text: model.shown() === null ? "Mixed" : `${model.text()}${props.unit ?? ""}` }}
      accessibilityActions={[{ name: "increment" }, { name: "decrement" }]}
      onAccessibilityAction={(e) => model.nudge(e.actionName === "decrement" ? -1 : 1, { shift: false, alt: false })}
      disabled={model.disabled()}
      {...boxKeys}
      onPress={() => {
        if (!editing() && !drag.dragged()) edit(model.text());
      }}
      {...drag.handlers}
      style={{
        ...fieldBox(props.size ?? "md", editing() || drag.dragging()),
        width: props.grow ? undefined : (props.width ?? NUMBER_WIDTH),
        flexGrow: props.grow ? 1 : 0,
        flexShrink: props.grow ? 1 : 0,
        flexBasis: props.grow ? 0 : undefined,
        minWidth: 0,
        flexDirection: "row",
        alignItems: "center",
        paddingHorizontal: SPACE.sm,
        gap: SPACE.xs,
        cursor: editing() ? "text" : model.disabled() ? "default" : "ew-resize",
        opacity: model.disabled() ? DISABLED_OPACITY : 1,
      }}
      hoverStyle={model.disabled() || editing() ? null : { borderColor: UI.lineStrong }}
      focusVisibleStyle={focusRing()}
    >
      {props.icon === undefined ? null : <Icon name={props.icon} size={12} color={() => UI.textTertiary} />}
      {props.prefix === undefined ? null : <Text style={{ ...TYPE.small, color: UI.textTertiary }}>{props.prefix}</Text>}
      <If
        when={editing()}
        else={
          <>
            <Text testID={props.testID === undefined ? undefined : `${props.testID}-text`} style={{ ...TYPE.small, ...FIGURES, flexGrow: 1, flexShrink: 1, color: UI.text, textAlign: "right", numberOfLines: 1 }}>
              {model.shown() === null ? "–" : model.text()}
            </Text>
            {props.unit === undefined ? null : <Text style={{ ...TYPE.small, color: UI.textTertiary }}>{props.unit}</Text>}
          </>
        }
      >
        {() => {
          const inputKeys = focusKeys({
            ...arrowKeys("y", (_, by, keys) => {
              model.enter(draft());
              model.nudge(by, keys);
              draft.set(model.text());
            }),
            escape: () => leave(false),
          });
          const focus = typingIn({
            onFocus: inputKeys.onFocus,
            onBlur: () => {
              inputKeys.onBlur();
              close(true);
            },
          });
          return (
            <Input
              testID={props.testID === undefined ? undefined : `${props.testID}-input`}
              accessibilityLabel={props.label}
              autoFocus
              selectTextOnFocus={untracked(() => draft() === model.text())}
              autoCorrect={false}
              value={draft()}
              onChange={(e) => draft.set(e.value)}
              onSubmit={() => leave(true)}
              onFocus={focus.onFocus}
              onBlur={focus.onBlur}
              style={{ ...inputText(), ...FIGURES, flexGrow: 1, flexShrink: 1, minWidth: 0, height: CONTROL_HEIGHT[props.size ?? "md"] - 2, padding: 0, borderWidth: 0, backgroundColor: "transparent", textAlign: "right" }}
            />
          );
        }}
      </If>
    </View>
  );
}

export type SliderProps = NumberSpec & {
  label: string;
  min: number;
  max: number;
  origin?: number;
  scale?: "linear" | "logarithmic";
  testID?: string;
};

export function Slider(props: SliderProps) {
  let sliding = false;
  const off = () => live(props.disabled ?? false);
  const value = () => live<number | null>(props.value);
  const share = (at: number) => (Math.min(props.max, Math.max(props.min, at)) - props.min) / (props.max - props.min);
  const span = () => {
    const origin = share(props.origin ?? props.min);
    const at = share(value() ?? props.min);
    return { left: `${Math.min(origin, at) * 100}%` as const, width: `${Math.abs(at - origin) * 100}%` as const };
  };
  return (
    <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0, minWidth: 40, height: 18, justifyContent: "center", opacity: off() ? DISABLED_OPACITY : 1 }}>
      {props.origin === undefined ? null : (
        <View style={{ position: "absolute", left: 0, right: 0, top: (18 - RAIL) / 2, height: RAIL, borderRadius: RAIL / 2, backgroundColor: UI.lineStrong, pointerEvents: "none" }}>
          <View style={{ position: "absolute", top: 0, bottom: 0, backgroundColor: UI.textTertiary, borderRadius: RAIL / 2, ...span() }} />
          <View style={{ position: "absolute", top: -2, bottom: -2, width: 1, left: `${share(props.origin ?? props.min) * 100}%`, backgroundColor: UI.textTertiary }} />
        </View>
      )}
      <SliderBase
        testID={props.testID}
        accessibilityLabel={props.label}
        min={props.min}
        max={props.max}
        step={props.step ?? 1}
        scale={props.scale ?? "linear"}
        value={value() ?? props.min}
        disabled={off()}
        onChange={(e) => {
          if (typeof e.value !== "number") return;
          // why: nsh's Slider reports no drag start, so the first change of a press opens the gesture.
          if (!sliding) {
            sliding = true;
            props.onBegin?.();
          }
          props.onChange(e.value);
        }}
        onChangeEnd={() => {
          if (!sliding) return;
          sliding = false;
          props.onEnd?.();
        }}
        trackStyle={{ height: 18, justifyContent: "center" }}
        indicatorStyle={{ height: RAIL, borderRadius: RAIL / 2, backgroundColor: props.origin === undefined ? UI.lineStrong : "transparent" }}
        rangeStyle={{ height: RAIL, borderRadius: RAIL / 2, backgroundColor: props.origin === undefined ? UI.textTertiary : "transparent" }}
        thumbStyle={{ width: THUMB, height: THUMB, borderRadius: THUMB / 2, backgroundColor: UI.thumb, borderWidth: 1, borderColor: UI.thumbLine }}
        thumbClass={`focus-visible:outline-2 focus-visible:outline-[${UI.focus}]`}
      />
    </View>
  );
}

export function SliderField(props: SliderProps & { model?: NumberModel; numberWidth?: number }) {
  return (
    <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: 0, flexDirection: "row", alignItems: "center", gap: SPACE.md, minWidth: 0 }}>
      <Slider {...props} />
      <NumberField {...props} label={`${props.label} value`} testID={props.testID === undefined ? undefined : `${props.testID}-number`} width={props.numberWidth ?? SLIDER_NUMBER_WIDTH} />
    </View>
  );
}

export type TextFieldProps = Gesture & {
  label: string;
  value: Live<string>;
  onChange: (value: string) => void;
  onSubmit?: () => void;
  placeholder?: string;
  size?: ControlSize;
  lines?: number;
  disabled?: Live<boolean>;
  invalid?: Live<boolean>;
  autoFocus?: boolean;
  testID?: string;
  style?: InputStyle;
};

export function TextField(props: TextFieldProps) {
  const lines = props.lines ?? 1;
  const off = () => live(props.disabled ?? false);
  let edited = false;
  const finish = (): void => {
    if (!edited) return;
    edited = false;
    props.onEnd?.();
  };
  const focus = typingIn({ onBlur: finish });
  return (
    <Input
      testID={props.testID}
      accessibilityLabel={props.label}
      placeholder={props.placeholder}
      value={live(props.value)}
      disabled={off()}
      autoFocus={props.autoFocus ?? false}
      multiline={lines > 1}
      autoCorrect={false}
      onChange={(e) => {
        if (!edited) {
          edited = true;
          props.onBegin?.();
        }
        props.onChange(e.value);
      }}
      onFocus={focus.onFocus}
      onBlur={focus.onBlur}
      onSubmit={() => {
        finish();
        props.onSubmit?.();
      }}
      style={{
        ...fieldBox(props.size ?? "md", false),
        ...inputText(),
        borderColor: live(props.invalid ?? false) ? UI.danger : UI.fieldLine,
        flexGrow: 1,
        flexShrink: 1,
        minWidth: 0,
        paddingHorizontal: SPACE.md,
        paddingVertical: lines > 1 ? SPACE.sm : 0,
        height: lines > 1 ? lines * TYPE.small.lineHeight + SPACE.lg + 2 : CONTROL_HEIGHT[props.size ?? "md"],
        opacity: off() ? DISABLED_OPACITY : 1,
        ...props.style,
      }}
      hoverStyle={{ borderColor: UI.lineStrong }}
      focusStyle={{ borderColor: UI.focus }}
    />
  );
}

export function SearchField(props: { label: string; value: Live<string>; onChange: (value: string) => void; onSubmit?: () => void; placeholder?: string; size?: ControlSize; autoFocus?: boolean; testID?: string }) {
  const filled = () => live(props.value) !== "";
  const focused = signal(false);
  let input: InputRef | undefined;
  const keys = focusKeys({
    escape: () => {
      if (filled()) props.onChange("");
      else input?.blur();
    },
  });
  const focus = typingIn({
    onFocus: () => {
      focused.set(true);
      keys.onFocus();
    },
    onBlur: () => {
      focused.set(false);
      keys.onBlur();
    },
  });
  return (
    <View role="search" style={{ ...fieldBox(props.size ?? "md", focused()), flexGrow: 1, flexShrink: 1, minWidth: 0, flexDirection: "row", alignItems: "center", gap: SPACE.sm, paddingLeft: SPACE.sm, paddingRight: SPACE.xs }}>
      <Icon name="search" size={12} color={() => UI.textTertiary} />
      <Input
        ref={(node: InputRef) => (input = node)}
        testID={props.testID}
        accessibilityLabel={props.label}
        placeholder={props.placeholder ?? "Search"}
        value={live(props.value)}
        autoFocus={props.autoFocus ?? false}
        autoCorrect={false}
        onFocus={focus.onFocus}
        onBlur={focus.onBlur}
        onChange={(e) => props.onChange(e.value)}
        onSubmit={() => props.onSubmit?.()}
        style={{ ...inputText(), flexGrow: 1, flexShrink: 1, minWidth: 0, height: CONTROL_HEIGHT[props.size ?? "md"] - 2, padding: 0, borderWidth: 0, backgroundColor: "transparent" }}
      />
      <If when={filled()}>
        <View
          role="button"
          accessibilityLabel={`Clear ${props.label}`}
          onPress={() => {
            props.onChange("");
            input?.focus();
          }}
          style={{ width: 16, height: 16, borderRadius: RADIUS.sm, alignItems: "center", justifyContent: "center" }}
          hoverStyle={{ backgroundColor: UI.hover }}
          focusVisibleStyle={focusRing(0)}
        >
          <Icon name="close" size={10} />
        </View>
      </If>
    </View>
  );
}

export type SelectOption<T extends string> = { value: T; label: string; group?: string; disabled?: boolean; icon?: IconName; labelStyle?: TextStyle };

export type SelectProps<T extends string> = {
  label: string;
  options: Live<readonly SelectOption<T>[]>;
  value: Live<T | null>;
  onChange: (value: T) => void;
  placeholder?: string;
  searchable?: boolean;
  preview?: (option: SelectOption<T>) => JSX.Element;
  size?: ControlSize;
  width?: number;
  disabled?: Live<boolean>;
  testID?: string;
};

export function Select<T extends string>(props: SelectProps<T>) {
  const options = () => live(props.options);
  const off = () => live(props.disabled ?? false);
  const chosen = () => options().find((option) => option.value === live<T | null>(props.value));
  const searchable = () => props.searchable ?? options().length > SEARCH_FROM;
  const mark = (option: SelectOption<T>): JSX.Element => {
    if (props.preview !== undefined) return props.preview(option);
    return option.icon === undefined ? null : <Icon name={option.icon} size={14} />;
  };
  return (
    <SelectBase
      testID={props.testID}
      accessibilityLabel={props.label}
      items={options().map((option) => ({ value: option.value, title: option.label, disabled: option.disabled, group: option.group }))}
      value={live<T | null>(props.value)}
      disabled={off()}
      searchable={searchable()}
      searchPlaceholder="Search"
      searchAccessibilityLabel={`Search ${props.label}`}
      searchTestID={props.testID === undefined ? undefined : `${props.testID}-search`}
      cover={searchable() ? false : undefined}
      offset={4}
      margin={8}
      onChange={(e) => {
        const next = options().find((option) => option.value === e.value);
        if (next !== undefined && next.value !== live<T | null>(props.value)) props.onChange(next.value);
      }}
      style={{ flexGrow: props.width === undefined ? 1 : 0, flexShrink: props.width === undefined ? 1 : 0, minWidth: 0, width: props.width, opacity: off() ? DISABLED_OPACITY : 1 }}
      trigger={
        <View
          style={{ height: CONTROL_HEIGHT[props.size ?? "md"], borderRadius: RADIUS.control, backgroundColor: UI.raised, flexDirection: "row", alignItems: "center", gap: SPACE.sm, paddingLeft: SPACE.md, paddingRight: SPACE.xs }}
          hoverStyle={off() ? null : { backgroundColor: UI.hover }}
          focusVisibleStyle={focusRing()}
        >
          <If when={chosen()}>{(option) => mark(option())}</If>
          <Text style={{ ...TYPE.small, flexGrow: 1, flexShrink: 1, color: chosen() === undefined ? UI.textTertiary : UI.text, numberOfLines: 1 }}>{chosen()?.label ?? props.placeholder ?? "Mixed"}</Text>
          <Icon name="chevronUpDown" size={12} color={() => UI.textTertiary} />
        </View>
      }
      popupStyle={{ ...popupSurface(), minWidth: 160, maxHeight: LIST_HEIGHT, overflow: "hidden" }}
      listStyle={{ padding: SPACE.xs }}
      searchStyle={{ ...inputText(), height: 32, paddingHorizontal: SPACE.lg, borderWidth: 0, borderBottomWidth: 1, borderBottomColor: UI.line, backgroundColor: "transparent" }}
      itemStyle={{ height: 26, borderRadius: RADIUS.control - 1, paddingHorizontal: SPACE.sm }}
      itemClass={`group focus:bg-[${UI.highlight}] disabled:opacity-40`}
      renderItem={(entry) => {
        const option = options().find((candidate) => candidate.value === entry.value);
        return (
          <View style={{ height: 26, flexDirection: "row", alignItems: "center", gap: SPACE.sm }}>
            <View class="opacity-0 group-selected:opacity-100">
              <Icon name="check" size={12} color={() => UI.accent} />
            </View>
            {option === undefined ? null : mark(option)}
            <Text style={{ ...TYPE.small, flexGrow: 1, flexShrink: 1, color: UI.text, numberOfLines: 1, ...option?.labelStyle }}>{entry.title}</Text>
          </View>
        );
      }}
      renderGroup={(group) => <Text style={{ ...TYPE.micro, color: UI.textTertiary, paddingHorizontal: SPACE.sm, paddingTop: SPACE.md, paddingBottom: SPACE.xs }}>{group.title}</Text>}
      empty={<Text style={{ ...TYPE.small, color: UI.textTertiary, padding: SPACE.lg, textAlign: "center" }}>No matches</Text>}
    />
  );
}
