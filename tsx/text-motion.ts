import { graphemes } from "./graphemes";

export const TEXT_MOTION_KINDS = ["typewriter", "fade", "rise", "drop", "pop", "blur"] as const;
export const TEXT_MOTION_UNITS = ["character", "word", "line"] as const;
export const CUE_STYLES = ["plain", "karaoke", "word", "pop"] as const;

export type TextMotionKind = (typeof TEXT_MOTION_KINDS)[number];
export type TextMotionUnit = (typeof TEXT_MOTION_UNITS)[number];
export type TextMotion<E> = { kind: TextMotionKind; unit: TextMotionUnit; duration: number; stagger: number; easing: E };
export type TextUnitPose = { opacity: number; dy: number; scale: number; blur: number };
export type CueStyle = (typeof CUE_STYLES)[number];
export type CueWord = { from: number; to: number; text: string };
export type Cue = { from: number; to: number; text: string; words?: CueWord[] };
export type CueSpan = CueWord & { start: number; end: number };

export const BACK_TENSION = 1.70158;
export const REST_POSE: TextUnitPose = { opacity: 1, dy: 0, scale: 1, blur: 0 };

const TRAVEL_EM = 0.5;
const BLUR_EM = 0.25;
const WORD_POP = 0.15;
const WORD_POP_LETTERS = 0.5;
// why: these scripts join or stack their letters, so the renderer's text-units answers a split by character with words.
const JOINED_SCRIPTS = /[\u0600-\u06ff\u0750-\u077f\u08a0-\u08ff\u0900-\u0dff\u0f00-\u0fff\u1000-\u109f\u1780-\u17ff\ufb50-\ufdff\ufe70-\ufeff]/;

function clamp01(value: number): number {
  return Math.min(1, Math.max(0, value));
}

export function backOut(p: number): number {
  const u = p - 1;
  return 1 + (BACK_TENSION + 1) * u * u * u + BACK_TENSION * u * u;
}

export function motionUnit(unit: TextMotionUnit, text: string): TextMotionUnit {
  return unit === "character" && JOINED_SCRIPTS.test(text) ? "word" : unit;
}

export function textUnits(text: string, unit: TextMotionUnit): string[] {
  const by = motionUnit(unit, text);
  const pieces = by === "character" ? graphemes(text) : by === "word" ? (text.match(/\S+/g) ?? []) : text.split("\n");
  return pieces.filter((piece) => piece.trim() !== "");
}

function motionProgress(motion: TextMotion<unknown>, edge: "in" | "out", index: number, count: number, local: number, duration: number): number {
  const start = edge === "in" ? index * motion.stagger : duration - motion.duration - (count - 1 - index) * motion.stagger;
  return (local - start) / motion.duration;
}

export function edgePose<E>(motion: TextMotion<E>, edge: "in" | "out", index: number, count: number, local: number, duration: number, fontSize: number, ease: (easing: E, p: number) => number): TextUnitPose {
  const q = motionProgress(motion, edge, index, count, local, duration);
  if (motion.kind === "typewriter") return { ...REST_POSE, opacity: q >= 0 === (edge === "in") ? 1 : 0 };
  const eased = ease(motion.easing, clamp01(q));
  const p = edge === "in" ? eased : 1 - eased;
  switch (motion.kind) {
    case "fade":
      return { ...REST_POSE, opacity: clamp01(p) };
    case "rise":
      return { ...REST_POSE, opacity: clamp01(p), dy: (1 - p) * TRAVEL_EM * fontSize };
    case "drop":
      return { ...REST_POSE, opacity: clamp01(p), dy: (p - 1) * TRAVEL_EM * fontSize };
    case "pop":
      return { ...REST_POSE, opacity: clamp01(2.5 * p), scale: backOut(p) };
    case "blur":
      return { ...REST_POSE, opacity: clamp01(1.5 * p), blur: Math.max(0, (1 - p) * BLUR_EM * fontSize) };
  }
}

export function combinePoses(a: TextUnitPose, b: TextUnitPose): TextUnitPose {
  return { opacity: a.opacity * b.opacity, dy: a.dy + b.dy, scale: a.scale * b.scale, blur: a.blur + b.blur };
}

export function cueAt(cues: readonly Cue[], frame: number): number {
  let low = 0;
  let high = cues.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (cues[middle].from <= frame) low = middle + 1;
    else high = middle;
  }
  return low > 0 && frame < cues[low - 1].to ? low - 1 : -1;
}

export function cueSpans(cue: Cue): CueSpan[] {
  const spans: CueSpan[] = [];
  let at = 0;
  if (cue.words !== undefined && cue.words.length > 0) {
    for (const word of cue.words) {
      const start = cue.text.indexOf(word.text, at);
      if (start < 0) continue;
      at = start + word.text.length;
      spans.push({ ...word, start, end: at });
    }
    return spans;
  }
  const texts = cue.text.match(/\S+/g) ?? [];
  const sizes = texts.map((text) => [...text].length);
  const total = sizes.reduce((sum, size) => sum + size, 0);
  let before = 0;
  texts.forEach((text, index) => {
    const start = cue.text.indexOf(text, at);
    at = start + text.length;
    const from = cue.from + ((cue.to - cue.from) * before) / total;
    before += sizes[index];
    spans.push({ from, to: cue.from + ((cue.to - cue.from) * before) / total, text, start, end: at });
  });
  return spans;
}

export function wordLit(word: CueWord, style: CueStyle, frame: number): boolean {
  return style !== "plain" && frame >= word.from && (style === "karaoke" || frame < word.to);
}

export function wordScale(word: CueWord, style: CueStyle, frame: number): number {
  return style === "pop" && wordLit(word, style, frame) ? 1 + Math.min(WORD_POP, WORD_POP_LETTERS / [...word.text].length) * Math.sin((Math.PI * (frame - word.from)) / (word.to - word.from)) : 1;
}
