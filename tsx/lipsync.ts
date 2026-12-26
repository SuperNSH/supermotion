import type { CaptionWord } from "./caption-io";
import { shownNumber } from "./math";

export type MouthShape = "rest" | "open" | "wide" | "round" | "closed" | "teeth";

export type VisemeCue = { fromMs: number; toMs: number; shape: MouthShape };

export type MouthWeights = Record<MouthShape, number>;

export type MouthWeightsOptions = { fps: number; blend?: number };

type Sound = { shape: MouthShape; length: number };

const VOWEL_LENGTH = 2;
const CONSONANT_LENGTH = 1;

const PAIRS: Record<string, Sound> = {
  oo: { shape: "round", length: VOWEL_LENGTH },
  ou: { shape: "round", length: VOWEL_LENGTH },
  ow: { shape: "round", length: VOWEL_LENGTH },
  ee: { shape: "wide", length: VOWEL_LENGTH },
  ea: { shape: "wide", length: VOWEL_LENGTH },
  th: { shape: "teeth", length: CONSONANT_LENGTH },
  ph: { shape: "teeth", length: CONSONANT_LENGTH },
  sh: { shape: "round", length: CONSONANT_LENGTH },
  ch: { shape: "round", length: CONSONANT_LENGTH },
  wh: { shape: "round", length: CONSONANT_LENGTH },
};

const LETTERS: Record<string, Sound> = {
  a: { shape: "open", length: VOWEL_LENGTH },
  e: { shape: "wide", length: VOWEL_LENGTH },
  i: { shape: "wide", length: VOWEL_LENGTH },
  y: { shape: "wide", length: VOWEL_LENGTH },
  o: { shape: "round", length: VOWEL_LENGTH },
  u: { shape: "round", length: VOWEL_LENGTH },
  w: { shape: "round", length: CONSONANT_LENGTH },
  q: { shape: "round", length: CONSONANT_LENGTH },
  m: { shape: "closed", length: CONSONANT_LENGTH },
  b: { shape: "closed", length: CONSONANT_LENGTH },
  p: { shape: "closed", length: CONSONANT_LENGTH },
  f: { shape: "teeth", length: CONSONANT_LENGTH },
  v: { shape: "teeth", length: CONSONANT_LENGTH },
  s: { shape: "teeth", length: CONSONANT_LENGTH },
  z: { shape: "teeth", length: CONSONANT_LENGTH },
  j: { shape: "teeth", length: CONSONANT_LENGTH },
  x: { shape: "teeth", length: CONSONANT_LENGTH },
};

const UNSPELLED: Sound = { shape: "open", length: VOWEL_LENGTH };
const SILENT_FINAL_E = /([aeiouy].*[^aeiouy\W\d_])e(?=[^\p{L}]*$)/u;

function soundsOf(text: string): Sound[] {
  const letters = text
    .toLowerCase()
    .replace(SILENT_FINAL_E, "$1")
    .normalize("NFD")
    .replace(/\p{M}/gu, "");
  const sounds: Sound[] = [];
  for (let at = 0; at < letters.length; at += 1) {
    const pair = PAIRS[letters.slice(at, at + 2)];
    const sound = pair ?? LETTERS[letters[at]];
    if (pair !== undefined) at += 1;
    if (sound !== undefined) sounds.push(sound);
  }
  return sounds.length === 0 && /[\p{L}\p{N}]/u.test(letters) ? [UNSPELLED] : sounds;
}

export function visemes(words: readonly CaptionWord[]): VisemeCue[] {
  const cues: VisemeCue[] = [];
  for (const word of [...words].sort((a, b) => a.startMs - b.startMs)) {
    const sounds = soundsOf(word.text);
    const total = sounds.reduce((sum, sound) => sum + sound.length, 0);
    const duration = word.endMs - word.startMs;
    if (total === 0 || !(duration > 0)) continue;
    let passed = 0;
    for (const sound of sounds) {
      const fromMs = word.startMs + (duration * passed) / total;
      passed += sound.length;
      const toMs = word.startMs + (duration * passed) / total;
      const last = cues[cues.length - 1];
      if (last !== undefined && last.shape === sound.shape && last.toMs === fromMs) last.toMs = toMs;
      else cues.push({ fromMs, toMs, shape: sound.shape });
    }
  }
  return cues;
}

export function mouthWeights(cues: readonly VisemeCue[], frame: number, options: MouthWeightsOptions): MouthWeights {
  const { fps, blend = 2 } = options;
  if (!Number.isFinite(frame)) throw new Error(`mouthWeights: frame must be a finite number, got ${shownNumber(frame)}`);
  if (!Number.isFinite(fps) || fps <= 0) throw new Error(`mouthWeights: fps must be a positive number, got ${fps}`);
  if (!Number.isFinite(blend) || blend < 0) throw new Error(`mouthWeights: blend must be 0 or more frames, got ${blend}`);
  const weights: MouthWeights = { rest: 0, open: 0, wide: 0, round: 0, closed: 0, teeth: 0 };
  const at = (frame * 1000) / fps;
  const span = (blend * 1000) / fps;
  if (span === 0) {
    const cue = cues.find((item) => item.fromMs <= at && at < item.toMs);
    weights[cue?.shape ?? "rest"] = 1;
    return weights;
  }
  let covered = 0;
  const end = at + span / 2;
  const start = at - span / 2;
  for (const cue of cues) {
    if (cue.fromMs >= end) break;
    const overlap = Math.min(cue.toMs, end) - Math.max(cue.fromMs, start);
    if (overlap <= 0) continue;
    weights[cue.shape] += overlap;
    covered += overlap;
  }
  weights.rest = Math.max(0, span - covered);
  const whole = Math.max(span, covered);
  for (const shape of Object.keys(weights) as MouthShape[]) weights[shape] /= whole;
  return weights;
}
