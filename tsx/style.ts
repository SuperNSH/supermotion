import type { TextStyle, ViewStyle } from "nsh";

const FONT_VARIANTS = ["small-caps", "oldstyle-nums", "lining-nums", "tabular-nums", "proportional-nums"];

export type StyleProp<S extends ViewStyle = ViewStyle> = S | (() => S);

export function styleOf<S extends ViewStyle>(style: StyleProp<S> | undefined): Partial<S> {
  if (style === undefined) return {};
  return typeof style === "function" ? style() : style;
}

export function fontVariantOf(component: string, value: TextStyle["fontVariant"], fallback = ""): string {
  if (value === undefined) return fallback;
  const names = (typeof value === "string" ? value.split(/\s+/) : [...value]).filter((name) => name !== "" && name !== "normal");
  for (const name of names) {
    if (!FONT_VARIANTS.includes(name)) {
      throw new Error(`${component}: fontVariant must be made of ${FONT_VARIANTS.join(", ")}, not "${name}"`);
    }
  }
  return names.join(" ");
}
