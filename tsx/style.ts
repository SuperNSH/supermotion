import type { ViewStyle } from "nsh";

export type StyleProp<S extends ViewStyle = ViewStyle> = S | (() => S);

export function styleOf<S extends ViewStyle>(style: StyleProp<S> | undefined): Partial<S> {
  if (style === undefined) return {};
  return typeof style === "function" ? style() : style;
}
