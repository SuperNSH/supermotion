import { Canvas, Path2D } from "nsh";

import { UI, live, type Live } from "./native-studio-theme";
import type { StudioKind } from "./native-studio-model";

const GRID = 16;
const STROKE = 1.25;

type Glyph = { line?: string; fill?: string };

export const ICONS = {
  select: { line: "M3.5 2.5 L13 6.5 L8.75 8.25 L7 12.5 Z" },
  hand: { line: "M5.5 9 V4.25 a1 1 0 0 1 2 0 V7.5 M7.5 7.5 V3 a1 1 0 0 1 2 0 V7.5 M9.5 7.5 V4 a1 1 0 0 1 2 0 V8 M11.5 8 V6 a1 1 0 0 1 2 0 V9.5 a4.5 4.5 0 0 1 -4.5 4.5 H8.6 a4 4 0 0 1 -3.2 -1.6 L2.9 9.2 a1 1 0 0 1 1.6 -1.2 L5.5 9.25" },
  text: { line: "M3.5 5 V3.5 H12.5 V5 M8 3.5 V12.5 M6 12.5 H10" },
  shape: { line: "M2.5 2.5 H9.5 V9.5 H2.5 Z M9.5 6.54 A3.5 3.5 0 1 1 6.54 9.5" },
  pen: { line: "M2.5 13.5 L4 8 L9 5 L11 7 L8 12 Z M2.5 13.5 L6.5 9.5 M9.5 3 L13 6.5" },
  mask: { line: "M2.5 2.5 H13.5 V13.5 H2.5 Z M8 5.25 a2.75 2.75 0 1 0 0 5.5 a2.75 2.75 0 1 0 0 -5.5", fill: "M8 5.25 a2.75 2.75 0 0 1 0 5.5 Z" },
  razor: { line: "M6.25 11.75 a1.75 1.75 0 1 1 -3.5 0 a1.75 1.75 0 0 1 3.5 0 Z M13.25 11.75 a1.75 1.75 0 1 1 -3.5 0 a1.75 1.75 0 0 1 3.5 0 Z M5.5 10.3 L10.75 2.5 M10.5 10.3 L5.25 2.5" },
  slip: { line: "M2.5 4.5 V2.5 H13.5 V4.5 M2.5 11.5 V13.5 H13.5 V11.5 M2.5 8 H13.5 M4.75 5.75 L2.5 8 L4.75 10.25 M11.25 5.75 L13.5 8 L11.25 10.25" },
  badge: { line: "M4.5 4.5 H11.5 a3.5 3.5 0 0 1 0 7 H4.5 a3.5 3.5 0 0 1 0 -7 Z M7.75 8 H11.25", fill: "M4.15 8 a1.1 1.1 0 1 0 2.2 0 a1.1 1.1 0 1 0 -2.2 0 Z" },
  split: { line: "M5.5 3.5 H2.5 V12.5 H5.5 M10.5 3.5 H13.5 V12.5 H10.5 M8 1.5 V14.5" },
  play: { line: "M5 3.25 L12.5 8 L5 12.75 Z", fill: "M5 3.25 L12.5 8 L5 12.75 Z" },
  pause: { line: "M4.75 3.5 H6.25 V12.5 H4.75 Z M9.75 3.5 H11.25 V12.5 H9.75 Z", fill: "M4.75 3.5 H6.25 V12.5 H4.75 Z M9.75 3.5 H11.25 V12.5 H9.75 Z" },
  stop: { line: "M4.5 4.5 H11.5 V11.5 H4.5 Z", fill: "M4.5 4.5 H11.5 V11.5 H4.5 Z" },
  start: { line: "M3.5 3.5 V12.5 M12.5 4 V12 L6.5 8 Z", fill: "M12.5 4 V12 L6.5 8 Z" },
  end: { line: "M12.5 3.5 V12.5 M3.5 4 V12 L9.5 8 Z", fill: "M3.5 4 V12 L9.5 8 Z" },
  previousFrame: { line: "M12.5 4.5 V11.5 M8.5 4.5 L4.5 8 L8.5 11.5" },
  nextFrame: { line: "M3.5 4.5 V11.5 M7.5 4.5 L11.5 8 L7.5 11.5" },
  loop: { line: "M11 1.75 L13.5 4.25 L11 6.75 M13.5 4.25 H5 a2.5 2.5 0 0 0 -2.5 2.5 V7.5 M5 14.25 L2.5 11.75 L5 9.25 M2.5 11.75 H11 a2.5 2.5 0 0 0 2.5 -2.5 V8.5" },
  markIn: { line: "M6 2.5 H3.5 V13.5 H6 M13.5 8 H7 M9.5 5.5 L7 8 L9.5 10.5" },
  markOut: { line: "M10 2.5 H12.5 V13.5 H10 M2.5 8 H9 M6.5 5.5 L9 8 L6.5 10.5" },
  speed: { line: "M2.75 11.5 a6.05 6.05 0 1 1 10.5 0 M8 8.75 L10.75 6" },
  eye: { line: "M1.5 8 C3.2 5 5.4 3.5 8 3.5 S12.8 5 14.5 8 C12.8 11 10.6 12.5 8 12.5 S3.2 11 1.5 8 Z M10 8 a2 2 0 1 1 -4 0 a2 2 0 0 1 4 0 Z" },
  eyeOff: { line: "M6.2 3.8 C6.8 3.6 7.4 3.5 8 3.5 C10.6 3.5 12.8 5 14.5 8 C14 8.9 13.4 9.7 12.8 10.3 M10.9 11.8 C10 12.3 9 12.5 8 12.5 C5.4 12.5 3.2 11 1.5 8 C2.3 6.6 3.2 5.5 4.3 4.7 M6.6 6.6 a2 2 0 0 0 2.8 2.8 M2.5 2.5 L13.5 13.5" },
  lock: { line: "M3.5 7.5 H12.5 V13.5 H3.5 Z M5.5 7.5 V5 a2.5 2.5 0 0 1 5 0 V7.5" },
  unlock: { line: "M3.5 7.5 H12.5 V13.5 H3.5 Z M5.5 7.5 V4.5 a2.5 2.5 0 0 1 4.8 -1" },
  solo: { line: "M2.5 10 V8 a5.5 5.5 0 0 1 11 0 V10 M2.5 9.5 H5 V13.5 H4 a1.5 1.5 0 0 1 -1.5 -1.5 Z M13.5 9.5 H11 V13.5 H12 a1.5 1.5 0 0 0 1.5 -1.5 Z" },
  mute: { line: "M2.5 6 H5 L8.5 3 V13 L5 10 H2.5 Z M11 6.25 L14.5 9.75 M14.5 6.25 L11 9.75" },
  sound: { line: "M2.5 6 H5 L8.5 3 V13 L5 10 H2.5 Z M10.75 6 a3 3 0 0 1 0 4 M12.75 4 a6 6 0 0 1 0 8" },
  undo: { line: "M5.5 3 L2.5 6 L5.5 9 M2.5 6 H10 a3.5 3.5 0 0 1 0 7 H6.5" },
  redo: { line: "M10.5 3 L13.5 6 L10.5 9 M13.5 6 H6 a3.5 3.5 0 0 0 0 7 H9.5" },
  save: { line: "M2.5 2.5 H10.5 L13.5 5.5 V13.5 H2.5 Z M5.5 2.5 V5.5 H9.5 V2.5 M4.5 13.5 V9 H11.5 V13.5" },
  export: { line: "M8 10 V2 M5 5 L8 2 L11 5 M2.5 9.5 V13.5 H13.5 V9.5" },
  import: { line: "M8 2 V10 M5 7 L8 10 L11 7 M2.5 9.5 V13.5 H13.5 V9.5" },
  folder: { line: "M1.5 4.5 a1 1 0 0 1 1 -1 H6 L7.5 5 H13.5 a1 1 0 0 1 1 1 V11.5 a1 1 0 0 1 -1 1 H2.5 a1 1 0 0 1 -1 -1 Z" },
  file: { line: "M3.5 1.5 H9.5 L12.5 4.5 V14.5 H3.5 Z M9.5 1.5 V4.5 H12.5" },
  image: { line: "M2.5 2.5 H13.5 V13.5 H2.5 Z M2.5 11.5 L6 8 L11.5 13.5 M9.5 11.5 L11.25 9.75 L13.5 12 M11.5 5.5 a1 1 0 1 1 -2 0 a1 1 0 0 1 2 0 Z" },
  video: { line: "M2.5 3.5 H13.5 V12.5 H2.5 Z M5.5 3.5 V12.5 M10.5 3.5 V12.5 M2.5 6.5 H5.5 M2.5 9.5 H5.5 M10.5 6.5 H13.5 M10.5 9.5 H13.5" },
  audio: { line: "M6 12 V3.75 L13 2.5 V10.5 M6 12 a1.75 1.75 0 1 1 -3.5 0 a1.75 1.75 0 0 1 3.5 0 Z M13 10.5 a1.75 1.75 0 1 1 -3.5 0 a1.75 1.75 0 0 1 3.5 0 Z" },
  waveform: { line: "M2.5 6.75 V9.25 M5.25 4.5 V11.5 M8 2.5 V13.5 M10.75 5.5 V10.5 M13.5 7 V9" },
  captions: { line: "M1.5 3.5 H14.5 V12.5 H1.5 Z M4 10 H8.5 M10.5 10 H12 M4 7.5 H5.5 M7.5 7.5 H12" },
  effects: { line: "M6.75 2.5 L8.1 6.15 L11.75 7.5 L8.1 8.85 L6.75 12.5 L5.4 8.85 L1.75 7.5 L5.4 6.15 Z M12.5 10.5 V14 M10.75 12.25 H14.25" },
  transition: { line: "M2.5 3.5 H13.5 V12.5 H2.5 Z M2.5 12.5 L13.5 3.5", fill: "M2.5 12.5 L13.5 3.5 V12.5 Z" },
  group: { line: "M2.5 5 V2.5 H5 M11 2.5 H13.5 V5 M13.5 11 V13.5 H11 M5 13.5 H2.5 V11 M5 5 H9 V9 H5 Z M9 7 H11 V11 H7 V9" },
  ungroup: { line: "M2.5 2.5 H7.5 V7.5 H2.5 Z M8.5 8.5 H13.5 V13.5 H8.5 Z M10.5 2.5 H13.5 V5.5 M2.5 10.5 V13.5 H5.5" },
  layers: { line: "M8 2 L14 5.25 L8 8.5 L2 5.25 Z M2 8 L8 11.25 L14 8 M2 10.75 L8 14 L14 10.75" },
  bringForward: { line: "M8 13 V3 M4 7 L8 3 L12 7" },
  sendBackward: { line: "M8 3 V13 M4 9 L8 13 L12 9" },
  bringToFront: { line: "M3.5 2.5 H12.5 M8 13.5 V5.5 M4.5 9 L8 5.5 L11.5 9" },
  sendToBack: { line: "M3.5 13.5 H12.5 M8 2.5 V10.5 M4.5 7 L8 10.5 L11.5 7" },
  keyframe: { line: "M8 3.5 L12.5 8 L8 12.5 L3.5 8 Z" },
  keyframeFilled: { line: "M8 3.5 L12.5 8 L8 12.5 L3.5 8 Z", fill: "M8 3.5 L12.5 8 L8 12.5 L3.5 8 Z" },
  keyframeHalf: { line: "M8 3.5 L12.5 8 L8 12.5 L3.5 8 Z", fill: "M8 3.5 L3.5 8 L8 12.5 Z" },
  previousKeyframe: { line: "M4.5 4.5 L1.5 8 L4.5 11.5 M10.5 5 L13.5 8 L10.5 11 L7.5 8 Z" },
  nextKeyframe: { line: "M11.5 4.5 L14.5 8 L11.5 11.5 M5.5 5 L8.5 8 L5.5 11 L2.5 8 Z" },
  curve: { line: "M2.5 2.5 V13.5 H13.5 M4.5 11.5 C9 11.5 8.5 4.5 13 4.5" },
  alignLeft: { line: "M2.5 2.5 V13.5", fill: "M5 4 H13 V7 H5 Z M5 9 H10 V12 H5 Z" },
  alignCenterX: { line: "M8 2 V14", fill: "M3 4 H13 V7 H3 Z M5 9 H11 V12 H5 Z" },
  alignRight: { line: "M13.5 2.5 V13.5", fill: "M3 4 H11 V7 H3 Z M6 9 H11 V12 H6 Z" },
  alignTop: { line: "M2.5 2.5 H13.5", fill: "M4 5 H7 V13 H4 Z M9 5 H12 V10 H9 Z" },
  alignCenterY: { line: "M2 8 H14", fill: "M4 3 H7 V13 H4 Z M9 5 H12 V11 H9 Z" },
  alignBottom: { line: "M2.5 13.5 H13.5", fill: "M4 3 H7 V11 H4 Z M9 6 H12 V11 H9 Z" },
  distributeX: { line: "M2.5 2.5 V13.5 M13.5 2.5 V13.5", fill: "M6 5 H10 V11 H6 Z" },
  distributeY: { line: "M2.5 2.5 H13.5 M2.5 13.5 H13.5", fill: "M5 6 H11 V10 H5 Z" },
  matchWidth: { line: "M2.5 3 V13 M13.5 3 V13 M4.5 8 H11.5 M6.5 6 L4.5 8 L6.5 10 M9.5 6 L11.5 8 L9.5 10" },
  matchHeight: { line: "M3 2.5 H13 M3 13.5 H13 M8 4.5 V11.5 M6 6.5 L8 4.5 L10 6.5 M6 9.5 L8 11.5 L10 9.5" },
  flipX: { line: "M8 2 V14 M5.5 4.5 V11.5 H1.5 Z M10.5 4.5 V11.5 H14.5 Z", fill: "M10.5 4.5 V11.5 H14.5 Z" },
  flipY: { line: "M2 8 H14 M4.5 5.5 H11.5 V1.5 Z M4.5 10.5 H11.5 V14.5 Z", fill: "M4.5 10.5 H11.5 V14.5 Z" },
  rotate: { line: "M13.5 8 a5.5 5.5 0 1 1 -1.7 -4 L13.5 5.5 M13.5 2 V5.5 H10" },
  reset: { line: "M2.5 8 a5.5 5.5 0 1 0 1.7 -4 L2.5 5.5 M2.5 2 V5.5 H6" },
  history: { line: "M2.5 8 a5.5 5.5 0 1 0 1.7 -4 L2.5 5.5 M2.5 2 V5.5 H6 M8 5.25 V8.25 L10.25 9.75" },
  crop: { line: "M4.5 1.5 V11.5 H14.5 M1.5 4.5 H11.5 V14.5" },
  fit: { line: "M2.5 6 V2.5 H6 M10 2.5 H13.5 V6 M13.5 10 V13.5 H10 M6 13.5 H2.5 V10", fill: "M5.5 6 H10.5 V10 H5.5 Z" },
  fullscreen: { line: "M9.5 2.5 H13.5 V6.5 M13.5 2.5 L9 7 M6.5 13.5 H2.5 V9.5 M2.5 13.5 L7 9" },
  search: { line: "M11 6.75 a4.25 4.25 0 1 1 -8.5 0 a4.25 4.25 0 0 1 8.5 0 Z M9.9 9.9 L13.5 13.5" },
  zoomIn: { line: "M11 6.75 a4.25 4.25 0 1 1 -8.5 0 a4.25 4.25 0 0 1 8.5 0 Z M9.9 9.9 L13.5 13.5 M6.75 4.75 V8.75 M4.75 6.75 H8.75" },
  zoomOut: { line: "M11 6.75 a4.25 4.25 0 1 1 -8.5 0 a4.25 4.25 0 0 1 8.5 0 Z M9.9 9.9 L13.5 13.5 M4.75 6.75 H8.75" },
  list: { line: "M2.5 4 H3.5 M6 4 H13.5 M2.5 8 H3.5 M6 8 H13.5 M2.5 12 H3.5 M6 12 H13.5" },
  grid: { line: "M2.5 2.5 H13.5 V13.5 H2.5 Z M6.5 2.5 V13.5 M9.5 2.5 V13.5 M2.5 6.5 H13.5 M2.5 9.5 H13.5" },
  guides: { line: "M5.5 1.5 V14.5 M1.5 5.5 H14.5", fill: "M8 8 H13 V13 H8 Z" },
  safeArea: { line: "M1.5 3.5 H14.5 V12.5 H1.5 Z M4.5 6 H11.5 V10 H4.5 Z" },
  snap: { line: "M3.5 2.5 V8 a4.5 4.5 0 0 0 9 0 V2.5 H9.5 V8 a1.5 1.5 0 0 1 -3 0 V2.5 Z M3.5 5.5 H6.5 M9.5 5.5 H12.5" },
  ripple: { line: "M2.5 2.5 V13.5 M9.5 4.5 H13.5 V11.5 H9.5 M9.5 8 H5 M7 6 L5 8 L7 10" },
  marker: { line: "M4.5 2.5 H11.5 V9.5 L8 13 L4.5 9.5 Z" },
  settings: { line: "M6.66 3.65 L6.79 2.02 L9.21 2.02 L9.34 3.65 L10.12 3.98 L11.37 2.92 L13.08 4.63 L12.02 5.88 L12.35 6.66 L13.98 6.79 L13.98 9.21 L12.35 9.34 L12.02 10.12 L13.08 11.37 L11.37 13.08 L10.12 12.02 L9.34 12.35 L9.21 13.98 L6.79 13.98 L6.66 12.35 L5.88 12.02 L4.63 13.08 L2.92 11.37 L3.98 10.12 L3.65 9.34 L2.02 9.21 L2.02 6.79 L3.65 6.66 L3.98 5.88 L2.92 4.63 L4.63 2.92 L5.88 3.98 Z M9.75 8 a1.75 1.75 0 1 1 -3.5 0 a1.75 1.75 0 0 1 3.5 0 Z" },
  properties: { line: "M2.5 4.5 H8 M11.5 4.5 H13.5 M2.5 11.5 H4.5 M8 11.5 H13.5 M11.5 4.5 a1.75 1.75 0 1 1 -3.5 0 a1.75 1.75 0 0 1 3.5 0 Z M8 11.5 a1.75 1.75 0 1 1 -3.5 0 a1.75 1.75 0 0 1 3.5 0 Z" },
  help: { line: "M14 8 a6 6 0 1 1 -12 0 a6 6 0 0 1 12 0 Z M6.25 6.5 a1.75 1.75 0 1 1 2.6 1.5 C8.25 8.35 8 8.6 8 9.2", fill: "M7.2 11.1 a0.8 0.8 0 1 0 1.6 0 a0.8 0.8 0 1 0 -1.6 0 Z" },
  info: { line: "M14 8 a6 6 0 1 1 -12 0 a6 6 0 0 1 12 0 Z M8 7.5 V11", fill: "M7.2 5.2 a0.8 0.8 0 1 0 1.6 0 a0.8 0.8 0 1 0 -1.6 0 Z" },
  error: { line: "M14 8 a6 6 0 1 1 -12 0 a6 6 0 0 1 12 0 Z M6 6 L10 10 M10 6 L6 10" },
  warning: { line: "M8 2.5 L14.5 13.5 H1.5 Z M8 6.5 V9.5", fill: "M7.2 11.4 a0.8 0.8 0 1 0 1.6 0 a0.8 0.8 0 1 0 -1.6 0 Z" },
  more: { fill: "M2.4 8 a1.1 1.1 0 1 0 2.2 0 a1.1 1.1 0 1 0 -2.2 0 Z M6.9 8 a1.1 1.1 0 1 0 2.2 0 a1.1 1.1 0 1 0 -2.2 0 Z M11.4 8 a1.1 1.1 0 1 0 2.2 0 a1.1 1.1 0 1 0 -2.2 0 Z" },
  chevronUp: { line: "M4 10 L8 6 L12 10" },
  chevronDown: { line: "M4 6 L8 10 L12 6" },
  chevronLeft: { line: "M10 4 L6 8 L10 12" },
  chevronRight: { line: "M6 4 L10 8 L6 12" },
  chevronUpDown: { line: "M5 6.25 L8 3.25 L11 6.25 M5 9.75 L8 12.75 L11 9.75" },
  plus: { line: "M8 3 V13 M3 8 H13" },
  minus: { line: "M3 8 H13" },
  close: { line: "M4 4 L12 12 M12 4 L4 12" },
  check: { line: "M3 8.5 L6.5 12 L13 4.5" },
  link: { line: "M6.25 9.75 L9.75 6.25 M7 4.5 L8.75 2.75 a3.2 3.2 0 0 1 4.5 4.5 L11.5 9 M9 11.5 L7.25 13.25 a3.2 3.2 0 0 1 -4.5 -4.5 L4.5 7" },
  unlink: { line: "M7 4.5 L8.75 2.75 a3.2 3.2 0 0 1 4.5 4.5 L11.5 9 M9 11.5 L7.25 13.25 a3.2 3.2 0 0 1 -4.5 -4.5 L4.5 7 M4 2 V4 H2 M12 14 V12 H14" },
  drag: { fill: "M5.1 4 a0.9 0.9 0 1 0 1.8 0 a0.9 0.9 0 1 0 -1.8 0 Z M9.1 4 a0.9 0.9 0 1 0 1.8 0 a0.9 0.9 0 1 0 -1.8 0 Z M5.1 8 a0.9 0.9 0 1 0 1.8 0 a0.9 0.9 0 1 0 -1.8 0 Z M9.1 8 a0.9 0.9 0 1 0 1.8 0 a0.9 0.9 0 1 0 -1.8 0 Z M5.1 12 a0.9 0.9 0 1 0 1.8 0 a0.9 0.9 0 1 0 -1.8 0 Z M9.1 12 a0.9 0.9 0 1 0 1.8 0 a0.9 0.9 0 1 0 -1.8 0 Z" },
  eyedropper: { line: "M8.5 5 L3.5 10 L2.5 13.5 L6 12.5 L11 7.5 M7.25 3.75 L12.25 8.75 M9.5 5 L11.1 3.1 a1.27 1.27 0 0 1 1.8 1.8 L11 6.5" },
  trash: { line: "M2.5 4.5 H13.5 M6 4.5 V2.5 H10 V4.5 M4 4.5 L4.6 13.5 H11.4 L12 4.5 M6.75 7 V11 M9.25 7 V11" },
  duplicate: { line: "M5.5 5.5 H13.5 V13.5 H5.5 Z M3.5 10.5 H2.5 V2.5 H10.5 V3.5 M9.5 7.5 V11.5 M7.5 9.5 H11.5" },
  copy: { line: "M5.5 5.5 H13.5 V13.5 H5.5 Z M3.5 10.5 H2.5 V2.5 H10.5 V3.5" },
  paste: { line: "M5.5 3.5 H3.5 V13.5 H12.5 V3.5 H10.5 M5.5 2 H10.5 V5 H5.5 Z" },
  theme: { line: "M14 8 a6 6 0 1 1 -12 0 a6 6 0 0 1 12 0 Z", fill: "M8 2 a6 6 0 0 1 0 12 Z" },
  command: { line: "M5.5 5.5 H10.5 V10.5 H5.5 Z M5.5 5.5 H3.75 a1.75 1.75 0 1 1 1.75 -1.75 Z M10.5 5.5 V3.75 a1.75 1.75 0 1 1 1.75 1.75 Z M10.5 10.5 H12.25 a1.75 1.75 0 1 1 -1.75 1.75 Z M5.5 10.5 V12.25 a1.75 1.75 0 1 1 -1.75 -1.75 Z" },
  sidebarLeft: { line: "M1.5 3.5 H14.5 V12.5 H1.5 Z M5.5 3.5 V12.5" },
  sidebarRight: { line: "M1.5 3.5 H14.5 V12.5 H1.5 Z M10.5 3.5 V12.5" },
  panelBottom: { line: "M1.5 3.5 H14.5 V12.5 H1.5 Z M1.5 9.5 H14.5" },
  bold: { line: "M4.5 2.5 H8.5 a2.5 2.5 0 0 1 0 5 H4.5 Z M4.5 7.5 H9.25 a3 3 0 0 1 0 6 H4.5 Z" },
  italic: { line: "M6.5 2.5 H11.5 M4.5 13.5 H9.5 M9 2.5 L7 13.5" },
  underline: { line: "M4.5 2.5 V7.5 a3.5 3.5 0 0 0 7 0 V2.5 M3.5 13.5 H12.5" },
  textLeft: { line: "M2.5 3.5 H13.5 M2.5 6.5 H9.5 M2.5 9.5 H13.5 M2.5 12.5 H9.5" },
  textCenter: { line: "M2.5 3.5 H13.5 M4.5 6.5 H11.5 M2.5 9.5 H13.5 M4.5 12.5 H11.5" },
  textRight: { line: "M2.5 3.5 H13.5 M6.5 6.5 H13.5 M2.5 9.5 H13.5 M6.5 12.5 H13.5" },
} as const satisfies Record<string, Glyph>;

export type IconName = keyof typeof ICONS;
export const ICON_NAMES = Object.keys(ICONS) as IconName[];

const parsed = new Map<string, Path2D>();

function outline(data: string): Path2D {
  const known = parsed.get(data);
  if (known !== undefined) return known;
  const path = new Path2D(data);
  parsed.set(data, path);
  return path;
}

export const KIND_ICONS: Readonly<Record<StudioKind, IconName>> = { text: "text", shape: "shape", badge: "badge", image: "image", video: "video", audio: "audio", group: "group", caption: "captions" };

export function Icon(props: { name: Live<IconName>; size?: number; color?: Live<string>; testID?: string }) {
  return (
    <Canvas
      testID={props.testID}
      importantForAccessibility="no-hide-descendants"
      style={{ width: props.size ?? GRID, height: props.size ?? GRID, flexShrink: 0, pointerEvents: "none" }}
      draw={(cx, size) => {
        const glyph: Glyph = ICONS[live(props.name)];
        const color = live(props.color ?? UI.textSecondary);
        cx.scale(size.width / GRID, size.height / GRID);
        if (glyph.fill !== undefined) {
          cx.fillStyle = color;
          cx.fill(outline(glyph.fill));
        }
        if (glyph.line !== undefined) {
          cx.strokeStyle = color;
          cx.lineWidth = STROKE;
          cx.lineCap = "round";
          cx.lineJoin = "round";
          cx.stroke(outline(glyph.line));
        }
      }}
    />
  );
}
