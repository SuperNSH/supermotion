import { reduceMotion, signal, type Accessor, type TextStyle, type ViewStyle } from "nsh";

export type ThemeName = "dark" | "light";
export type TrackTone = "blue" | "teal" | "green" | "amber" | "orange" | "violet" | "pink" | "slate";
export type TrackColors = { fill: string; fillHover: string; line: string; text: string };

export type Palette = {
  sunken: string;
  base: string;
  panel: string;
  raised: string;
  hover: string;
  pressed: string;
  segment: string;
  highlight: string;
  field: string;
  overlay: string;
  scrim: string;
  line: string;
  lineStrong: string;
  fieldLine: string;
  text: string;
  textSecondary: string;
  textTertiary: string;
  accent: string;
  accentFill: string;
  accentFillHover: string;
  accentSoft: string;
  onAccent: string;
  focus: string;
  selection: string;
  danger: string;
  dangerFill: string;
  dangerFillHover: string;
  onDanger: string;
  warning: string;
  warningSoft: string;
  success: string;
  successSoft: string;
  keyframe: string;
  playhead: string;
  thumb: string;
  thumbLine: string;
  checkerLight: string;
  checkerDark: string;
  scrollThumb: string;
  popShadow: string;
};

const DARK_PALETTE: Palette = {
  sunken: "#101011",
  base: "#161617",
  panel: "#1d1d1f",
  raised: "#2a2a2d",
  hover: "#343438",
  pressed: "#3e3e43",
  segment: "#4a4a50",
  highlight: "#3a3a3f",
  field: "#131314",
  overlay: "#262629",
  scrim: "#000000a6",
  line: "#2c2c30",
  lineStrong: "#45454b",
  fieldLine: "#323236",
  text: "#ededef",
  textSecondary: "#bcbcc4",
  textTertiary: "#a9a9b2",
  accent: "#74a7ff",
  accentFill: "#2c6be0",
  accentFillHover: "#3370e3",
  accentSoft: "#2c6be047",
  onAccent: "#ffffff",
  focus: "#74a7ff",
  selection: "#2c6be066",
  danger: "#ff8078",
  dangerFill: "#c4352f",
  dangerFillHover: "#cc3d37",
  onDanger: "#ffffff",
  warning: "#f3a94a",
  warningSoft: "#f3a94a2b",
  success: "#5cc98f",
  successSoft: "#5cc98f2b",
  keyframe: "#edc04f",
  playhead: "#ffffff",
  thumb: "#e4e4e7",
  thumbLine: "#00000059",
  checkerLight: "#8c8c90",
  checkerDark: "#5e5e62",
  scrollThumb: "#ffffff38",
  popShadow: "0 12px 32px rgba(0, 0, 0, 0.5), 0 2px 6px rgba(0, 0, 0, 0.35)",
};

const LIGHT_PALETTE: Palette = {
  sunken: "#d6d6d9",
  base: "#ebebed",
  panel: "#f6f6f7",
  raised: "#dedee2",
  hover: "#d2d2d7",
  pressed: "#c5c5cb",
  segment: "#ffffff",
  highlight: "#e2e2e7",
  field: "#ffffff",
  overlay: "#fcfcfd",
  scrim: "#0000004d",
  line: "#d8d8dc",
  lineStrong: "#aeaeb5",
  fieldLine: "#c6c6cc",
  text: "#1a1a1c",
  textSecondary: "#404047",
  textTertiary: "#505058",
  accent: "#1652bd",
  accentFill: "#2362d6",
  accentFillHover: "#1c58c6",
  accentSoft: "#2362d62e",
  onAccent: "#ffffff",
  focus: "#2362d6",
  selection: "#2362d640",
  danger: "#b3261e",
  dangerFill: "#c4352f",
  dangerFillHover: "#b12d27",
  onDanger: "#ffffff",
  warning: "#8a4b00",
  warningSoft: "#d9820033",
  success: "#17693c",
  successSoft: "#1f8a4f2b",
  keyframe: "#9a6a00",
  playhead: "#1a1a1c",
  thumb: "#ffffff",
  thumbLine: "#00000059",
  checkerLight: "#ffffff",
  checkerDark: "#cfcfd4",
  scrollThumb: "#00000040",
  popShadow: "0 12px 32px rgba(0, 0, 0, 0.18), 0 2px 6px rgba(0, 0, 0, 0.12)",
};

const DARK_TRACKS: Record<TrackTone, TrackColors> = {
  blue: { fill: "#24395f", fillHover: "#2b4470", line: "#6f9df5", text: "#d8e5ff" },
  teal: { fill: "#1c4841", fillHover: "#22564e", line: "#4fcfb0", text: "#c9f3e8" },
  green: { fill: "#27482d", fillHover: "#2f5636", line: "#6cc77f", text: "#d2f1d7" },
  amber: { fill: "#4e3f1e", fillHover: "#5d4b24", line: "#e5b04f", text: "#f8e6be" },
  orange: { fill: "#553522", fillHover: "#654029", line: "#ea8f56", text: "#fcdcc8" },
  violet: { fill: "#3b3262", fillHover: "#473c75", line: "#a48bf2", text: "#e4dcff" },
  pink: { fill: "#542b3f", fillHover: "#64344b", line: "#e77fae", text: "#fcd7e6" },
  slate: { fill: "#393c42", fillHover: "#45484f", line: "#9aa0ab", text: "#e3e5e9" },
};

const LIGHT_TRACKS: Record<TrackTone, TrackColors> = {
  blue: { fill: "#c9dafb", fillHover: "#b9cff9", line: "#3f74d8", text: "#17336b" },
  teal: { fill: "#bfe6dd", fillHover: "#aeddd2", line: "#1a8069", text: "#0d4338" },
  green: { fill: "#c8e6cd", fillHover: "#b8dcbe", line: "#308045", text: "#16431f" },
  amber: { fill: "#f3e0b3", fillHover: "#ecd59d", line: "#94660a", text: "#4d3603" },
  orange: { fill: "#f8d6c2", fillHover: "#f3c8ae", line: "#b95921", text: "#5c270b" },
  violet: { fill: "#dcd3fa", fillHover: "#cfc3f7", line: "#7657d6", text: "#36227a" },
  pink: { fill: "#f7d0e0", fillHover: "#f2bfd4", line: "#c24e82", text: "#611a3b" },
  slate: { fill: "#d5d8dd", fillHover: "#c8ccd2", line: "#6c737f", text: "#2a2e35" },
};

export const PALETTES: Record<ThemeName, Palette> = { dark: DARK_PALETTE, light: LIGHT_PALETTE };
export const TRACK_PALETTES: Record<ThemeName, Record<TrackTone, TrackColors>> = { dark: DARK_TRACKS, light: LIGHT_TRACKS };
export const TRACK_TONES = Object.keys(DARK_TRACKS) as TrackTone[];

export const studioTheme = signal<ThemeName>("dark");

function followTheme<T extends object>(themes: Record<ThemeName, T>): T {
  const live = {} as T;
  for (const key of Object.keys(themes.dark) as (keyof T)[]) {
    Object.defineProperty(live, key, { enumerable: true, get: () => themes[studioTheme()][key] });
  }
  return live;
}

export const UI: Readonly<Palette> = followTheme(PALETTES);
export const TRACKS: Readonly<Record<TrackTone, TrackColors>> = followTheme(TRACK_PALETTES);

export const TRACK_TONE_OF = {
  video: "blue",
  image: "teal",
  audio: "green",
  text: "amber",
  captions: "orange",
  shape: "violet",
  badge: "pink",
  group: "slate",
  composition: "slate",
} as const satisfies Record<string, TrackTone>;

export const SPACE = { xxs: 2, xs: 4, sm: 6, md: 8, lg: 12, xl: 16, xxl: 24 } as const;
export const RADIUS = { xs: 2, sm: 3, control: 5, panel: 8, popup: 8, round: 999 } as const;
export const CONTROL_HEIGHT = { sm: 22, md: 26, lg: 32 } as const;
export type ControlSize = keyof typeof CONTROL_HEIGHT;
export const ROW_HEIGHT = 26;
export const PANEL_HEADER_HEIGHT = 34;
export const LABEL_WIDTH = 84;
export const DISABLED_OPACITY = 0.4;
export const MOTION = { fast: 80, base: 140, slow: 220 } as const;
export const motionDuration = (ms: number): number => (reduceMotion() ? 0 : ms);
export const TOOLTIP_DELAY = 450;
export const DRAG_SLOP = 3;

export const TYPE = {
  micro: { fontSize: 10, lineHeight: 13, fontWeight: 500 },
  small: { fontSize: 11, lineHeight: 14, fontWeight: 400 },
  body: { fontSize: 12, lineHeight: 16, fontWeight: 400 },
  strong: { fontSize: 12, lineHeight: 16, fontWeight: 600 },
  title: { fontSize: 13, lineHeight: 18, fontWeight: 600 },
  large: { fontSize: 16, lineHeight: 22, fontWeight: 600 },
} as const satisfies Record<string, TextStyle>;

export const FIGURES: TextStyle = { fontVariant: ["tabular-nums"] };

export function focusRing(offset = 1): ViewStyle {
  return { outlineWidth: 2, outlineStyle: "solid", outlineColor: UI.focus, outlineOffset: offset };
}

export function popupSurface(): ViewStyle {
  return { backgroundColor: UI.overlay, borderWidth: 1, borderColor: UI.lineStrong, borderRadius: RADIUS.popup, boxShadow: UI.popShadow };
}

export type Live<T> = T | Accessor<T>;

export function live<T extends string | number | boolean | object | null | undefined>(value: Live<T>): T {
  return typeof value === "function" ? (value as Accessor<T>)() : (value as T);
}
