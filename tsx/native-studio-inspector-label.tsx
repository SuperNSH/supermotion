import { View, signal } from "nsh";
import { Button as Pressable, Popover } from "nsh/base";

import { CONTROL_HEIGHT, DISABLED_OPACITY, focusRing, hint, live, popupSurface, RADIUS, SPACE, UI, type Live } from "./native-studio-kit";
import { LABEL_COLORS, type StudioLabel } from "./native-studio-state";

const SWATCH = 18;
const DOT = 10;

export const LABEL_INK: Readonly<Record<StudioLabel | "none", string>> = {
  get none() {
    return UI.textSecondary;
  },
  red: "#e5484d",
  orange: "#f2803c",
  yellow: "#e8b931",
  green: "#3fae5a",
  teal: "#27a69a",
  blue: "#4a86f0",
  violet: "#8b67e8",
  pink: "#e0609f",
};

export function LabelPicker(props: { label: string; value: () => StudioLabel | null; onChange: (label: StudioLabel | null) => void; disabled?: Live<boolean>; testID?: string }) {
  const open = signal(false);
  const off = () => live(props.disabled ?? false);
  return (
    <Popover
      open={open()}
      onOpenChange={(e) => open.set(e.open && !off())}
      placement="bottom"
      align="end"
      offset={6}
      margin={8}
      popupStyle={popupSurface()}
      trigger={
        <View
          testID={props.testID}
          accessibilityLabel={props.label}
          accessibilityState={{ disabled: off(), expanded: open() }}
          role="button"
          focusable={!off()}
          tooltip={hint(() => props.label)}
          style={{ width: CONTROL_HEIGHT.sm, height: CONTROL_HEIGHT.sm, borderRadius: RADIUS.control, alignItems: "center", justifyContent: "center", opacity: off() ? DISABLED_OPACITY : 1 }}
          hoverStyle={{ backgroundColor: UI.hover }}
          focusVisibleStyle={focusRing()}
        >
          <View style={{ width: DOT, height: DOT, borderRadius: DOT / 2, borderWidth: 1.5, borderColor: LABEL_INK[props.value() ?? "none"], backgroundColor: props.value() === null ? "transparent" : LABEL_INK[props.value() ?? "none"] }} />
        </View>
      }
    >
      <View style={{ flexDirection: "row", gap: SPACE.xs, padding: SPACE.sm }}>
        {[null, ...LABEL_COLORS].map((color) => (
          <Pressable
            accessibilityLabel={color === null ? "No colour" : `${color.charAt(0).toUpperCase()}${color.slice(1)}`}
            selected={props.value() === color}
            onPress={() => {
              props.onChange(color);
              open.set(false);
            }}
            style={{ width: SWATCH, height: SWATCH, borderRadius: RADIUS.round, borderWidth: 2, borderColor: props.value() === color ? UI.text : color === null ? UI.lineStrong : "transparent", backgroundColor: color === null ? "transparent" : LABEL_INK[color] }}
            focusVisibleStyle={focusRing()}
          />
        ))}
      </View>
    </Popover>
  );
}
