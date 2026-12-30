import { untracked } from "nsh";

import { checkRange, send, type FrameInfo } from "./host";

export type VoiceDuck = {
  depthDb?: number;
  attack?: number;
  hold?: number;
  release?: number;
  mergeGap?: number;
};

export type LoopVolumeCurveBehavior = "repeat" | "extend";

export type EqBand = { type: "bell" | "lowShelf" | "highShelf"; hz: number; gainDb: number; q?: number };

export type CompressOptions = {
  thresholdDb?: number;
  ratio?: number;
  attackMs?: number;
  releaseMs?: number;
  makeupDb?: number;
};

export type ReverbOptions = { room?: number; damp?: number; mix?: number };

export type SoundProps = {
  volume?: number | ((frame: number) => number);
  fadeIn?: number;
  fadeOut?: number;
  pan?: number;
  playbackRate?: number;
  preservePitch?: boolean;
  pitch?: number;
  lowpass?: number;
  highpass?: number;
  eq?: EqBand[];
  compress?: boolean | CompressOptions;
  reverb?: boolean | ReverbOptions;
  loopVolumeCurveBehavior?: LoopVolumeCurveBehavior;
  audioStreamIndex?: number;
  voice?: boolean;
  duckUnderVoice?: boolean | VoiceDuck;
};

export const RATE_TOLERANCE = 1e-9;

const postedAudio = new Set<string>();

const ENVELOPE_POINTS = 1024;
const ENVELOPE_TOLERANCE = 0.002;
const MAX_LOOP_CLIPS = 1000;
const MAX_VOLUME = 4;
const MIN_RATE = 0.01;
const MAX_RATE = 100;
const MAX_STREAM_INDEX = 64;
const MAX_DUCK_SECONDS = 60;
const MAX_EQ_BANDS = 8;
const EQ_TYPES = ["bell", "lowShelf", "highShelf"];
const EQ_KEYS = ["type", "hz", "gainDb", "q"];
const COMPRESS_DEFAULTS: Required<CompressOptions> = { thresholdDb: -18, ratio: 4, attackMs: 5, releaseMs: 120, makeupDb: 0 };
const REVERB_DEFAULTS: Required<ReverbOptions> = { room: 0.5, damp: 0.5, mix: 0.2 };
const DUCK_DEFAULTS: Required<VoiceDuck> = { depthDb: -12, attack: 0.2, hold: 0.3, release: 0.8, mergeGap: 0.8 };

export type Sound = {
  volume: number | ((frame: number) => number);
  fadeIn: number;
  fadeOut: number;
  pan: number;
  playbackRate: number;
  pitch: number;
  lowpass: number | null;
  highpass: number | null;
  effects: Effects | null;
  preservePitch: boolean;
  loopVolumeCurveBehavior: LoopVolumeCurveBehavior;
  audioStreamIndex: number;
  voice: boolean;
  duck: Required<VoiceDuck> | null;
};

type Effects = {
  eq: Required<EqBand>[];
  compress: Required<CompressOptions> | null;
  reverb: Required<ReverbOptions> | null;
};

type Gain = { volume: number; envelope: [number, number][] | null };

export function soundOf(component: string, props: SoundProps, sequenceRate: number): Sound {
  const volume = props.volume ?? 1;
  if (typeof volume !== "function") checkRange(component, "volume", volume, 0, MAX_VOLUME);
  return {
    volume,
    fadeIn: checkRange(component, "fadeIn", props.fadeIn ?? 0, 0, Number.MAX_SAFE_INTEGER),
    fadeOut: checkRange(component, "fadeOut", props.fadeOut ?? 0, 0, Number.MAX_SAFE_INTEGER),
    pan: checkRange(component, "pan", props.pan ?? 0, -1, 1),
    playbackRate: soundRate(component, props.playbackRate ?? 1, sequenceRate),
    pitch: checkRange(component, "pitch", props.pitch ?? 0, -12, 12),
    lowpass: props.lowpass === undefined ? null : checkRange(component, "lowpass", props.lowpass, 1, 23999),
    highpass: props.highpass === undefined ? null : checkRange(component, "highpass", props.highpass, 1, 23999),
    effects: effectsOf(component, props),
    preservePitch: flag(component, "preservePitch", props.preservePitch, true),
    loopVolumeCurveBehavior: loopCurve(component, props.loopVolumeCurveBehavior),
    audioStreamIndex: streamIndex(component, props.audioStreamIndex),
    voice: flag(component, "voice", props.voice, false),
    duck: duckOf(component, props.duckUnderVoice),
  };
}

function flag(component: string, prop: string, value: boolean | undefined, fallback: boolean): boolean {
  if (value === undefined) return fallback;
  if (typeof value !== "boolean") throw new Error(`${component}: ${prop} must be true or false, got ${JSON.stringify(value)}`);
  return value;
}

function effectsOf(component: string, props: SoundProps): Effects | null {
  const eq = eqOf(component, props.eq);
  const compress = optionsOf(component, "compress", props.compress, COMPRESS_DEFAULTS);
  const reverb = optionsOf(component, "reverb", props.reverb, REVERB_DEFAULTS);
  if (compress !== null) {
    checkRange(component, "compress.thresholdDb", compress.thresholdDb, -60, 0);
    checkRange(component, "compress.ratio", compress.ratio, 1, 20);
    checkRange(component, "compress.attackMs", compress.attackMs, 0, 1000);
    checkRange(component, "compress.releaseMs", compress.releaseMs, 1, 5000);
    checkRange(component, "compress.makeupDb", compress.makeupDb, 0, 24);
  }
  if (reverb !== null) {
    checkRange(component, "reverb.room", reverb.room, 0, 1);
    checkRange(component, "reverb.damp", reverb.damp, 0, 1);
    checkRange(component, "reverb.mix", reverb.mix, 0, 1);
  }
  return eq.length === 0 && compress === null && reverb === null ? null : { eq, compress, reverb };
}

function eqOf(component: string, bands: EqBand[] | undefined): Required<EqBand>[] {
  if (bands === undefined) return [];
  if (!Array.isArray(bands) || bands.length > MAX_EQ_BANDS) {
    throw new Error(`${component}: eq must be a list of at most ${MAX_EQ_BANDS} bands`);
  }
  return bands.map((band, index) => {
    const at = `eq[${index}]`;
    knownKeys(component, at, band, EQ_KEYS);
    if (!EQ_TYPES.includes(band.type)) {
      throw new Error(`${component}: ${at}.type must be one of ${EQ_TYPES.join(", ")}, got ${JSON.stringify(band.type)}`);
    }
    return {
      type: band.type,
      hz: checkRange(component, `${at}.hz`, band.hz, 20, 20000),
      gainDb: checkRange(component, `${at}.gainDb`, band.gainDb, -24, 24),
      q: checkRange(component, `${at}.q`, band.q ?? 0.707, 0.1, 10),
    };
  });
}

function optionsOf<T extends object>(component: string, prop: string, value: boolean | Partial<T> | undefined, defaults: T): T | null {
  if (value === undefined || value === false) return null;
  if (value === true) return { ...defaults };
  knownKeys(component, prop, value, Object.keys(defaults));
  return { ...defaults, ...value };
}

function knownKeys(component: string, prop: string, value: unknown, keys: string[]): void {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error(`${component}: ${prop} must be an options object, got ${JSON.stringify(value)}`);
  }
  const unknown = Object.keys(value).filter((key) => !keys.includes(key));
  if (unknown.length > 0) {
    throw new Error(
      `${component}: unknown ${prop} option ${unknown.map((k) => JSON.stringify(k)).join(", ")}; valid options are ${keys.join(", ")}`,
    );
  }
}

function loopCurve(component: string, value: LoopVolumeCurveBehavior | undefined): LoopVolumeCurveBehavior {
  if (value === undefined || value === "extend" || value === "repeat") return value ?? "extend";
  throw new Error(`${component}: loopVolumeCurveBehavior must be "repeat" or "extend", got ${JSON.stringify(value)}`);
}

function streamIndex(component: string, value: number | undefined): number {
  const index = checkRange(component, "audioStreamIndex", value ?? 0, 0, MAX_STREAM_INDEX);
  if (!Number.isInteger(index)) throw new Error(`${component}: audioStreamIndex must be a whole number, got ${index}`);
  return index;
}

const DUCK_KEYS = Object.keys(DUCK_DEFAULTS);

function duckOf(component: string, value: boolean | VoiceDuck | undefined): Required<VoiceDuck> | null {
  if (value === undefined || value === false) return null;
  if (value !== true && (typeof value !== "object" || value === null || Array.isArray(value))) {
    throw new Error(`${component}: duckUnderVoice must be true, false, or an options object, got ${JSON.stringify(value)}`);
  }
  const given: VoiceDuck = value === true ? {} : value;
  const unknown = Object.keys(given).filter((key) => !DUCK_KEYS.includes(key));
  if (unknown.length > 0) {
    throw new Error(
      `${component}: unknown duckUnderVoice option ${unknown.map((k) => JSON.stringify(k)).join(", ")}; valid options are ${DUCK_KEYS.join(", ")}`,
    );
  }
  return {
    depthDb: checkRange(component, "duckUnderVoice.depthDb", given.depthDb ?? DUCK_DEFAULTS.depthDb, -60, 0),
    attack: checkRange(component, "duckUnderVoice.attack", given.attack ?? DUCK_DEFAULTS.attack, 0, MAX_DUCK_SECONDS),
    hold: checkRange(component, "duckUnderVoice.hold", given.hold ?? DUCK_DEFAULTS.hold, 0, MAX_DUCK_SECONDS),
    release: checkRange(component, "duckUnderVoice.release", given.release ?? DUCK_DEFAULTS.release, 0, MAX_DUCK_SECONDS),
    mergeGap: checkRange(component, "duckUnderVoice.mergeGap", given.mergeGap ?? DUCK_DEFAULTS.mergeGap, 0, MAX_DUCK_SECONDS),
  };
}

function soundRate(component: string, own: number, sequenceRate: number): number {
  const product = own * sequenceRate;
  if (!Number.isFinite(product) || product < MIN_RATE - RATE_TOLERANCE || product > MAX_RATE + RATE_TOLERANCE) {
    throw new Error(
      `${component}: its sound plays at playbackRate ${own} times the sequence rate ${sequenceRate} = ${product}, which must be from ${MIN_RATE} to ${MAX_RATE}; set muted for a picture at another speed`,
    );
  }
  return Math.min(MAX_RATE, Math.max(MIN_RATE, product));
}

function sampleGain(volume: (frame: number) => number, frames: number, firstFrame: number): number[] {
  const samples: number[] = [];
  for (let frame = 0; frame < frames; frame++) {
    const value = untracked(() => volume(firstFrame + frame));
    if (!Number.isFinite(value) || value < 0 || value > MAX_VOLUME) {
      throw new Error(
        `volume function returned ${value} at frame ${frame} of its clip: it must return a number from 0 to ${MAX_VOLUME}`,
      );
    }
    samples.push(value);
  }
  return samples;
}

function envelopePoints(samples: number[]): [number, number][] {
  const last = samples.length - 1;
  const indices = [0, last];
  const spans: { from: number; to: number; worst: number; deviation: number }[] = [];
  const addSpan = (from: number, to: number): void => {
    let worst = -1;
    let deviation = 0;
    for (let index = from + 1; index < to; index++) {
      const line = samples[from] + ((samples[to] - samples[from]) * (index - from)) / (to - from);
      const distance = Math.abs(samples[index] - line);
      if (distance > deviation) {
        worst = index;
        deviation = distance;
      }
    }
    if (worst >= 0) spans.push({ from, to, worst, deviation });
  };
  addSpan(0, last);
  while (indices.length < ENVELOPE_POINTS) {
    let widest = -1;
    for (let index = 0; index < spans.length; index++) {
      if (widest < 0 || spans[index].deviation > spans[widest].deviation) widest = index;
    }
    if (widest < 0 || spans[widest].deviation <= ENVELOPE_TOLERANCE) break;
    const [span] = spans.splice(widest, 1);
    indices.push(span.worst);
    addSpan(span.from, span.worst);
    addSpan(span.worst, span.to);
  }
  indices.sort((a, b) => a - b);
  return indices.map((frame): [number, number] => [frame, samples[frame]]);
}

function fadeGain(frame: number, frames: number, fadeIn: number, fadeOut: number): number {
  let gain = 1;
  if (fadeIn > 0 && frame < fadeIn) gain *= raisedCosine(frame / fadeIn);
  const remaining = frames - 1 - frame;
  if (fadeOut > 0 && remaining < fadeOut) gain *= raisedCosine(remaining / fadeOut);
  return gain;
}

function raisedCosine(progress: number): number {
  const t = Math.min(1, Math.max(0, progress));
  return 0.5 - 0.5 * Math.cos(Math.PI * t);
}

function gainOf(sound: Sound, frames: number, fps: number, firstFrame: number): Gain {
  const fades = sound.fadeIn > 0 || sound.fadeOut > 0;
  if (typeof sound.volume === "number" && !fades) return { volume: sound.volume, envelope: null };
  const level = typeof sound.volume === "number" ? constantLevel(sound.volume) : sound.volume;
  const samples = sampleGain(level, frames, firstFrame).map(
    (value, frame) => value * fadeGain(frame, frames, sound.fadeIn, sound.fadeOut),
  );
  if (samples.every((value) => value === samples[0])) return { volume: samples[0], envelope: null };
  const points = envelopePoints(samples).map(([frame, value]): [number, number] => [frame / fps, value]);
  return { volume: 1, envelope: points };
}

function constantLevel(level: number): (frame: number) => number {
  return () => level;
}

const FRAME_TOLERANCE = 1e-6;

export type ClipWindow = { start: number; end: number | null; cut: number };

export function clipWindows(component: string, info: FrameInfo, from: number, durationInFrames: number): ClipWindow[] {
  const loop = info.loop;
  if (info.looped && loop === undefined) {
    throw new Error(
      `${component}: a sound inside a <Loop> nested in another <Loop> is not supported: a clip there has no single place on the timeline`,
    );
  }
  const shifted = from / info.rate;
  const start = (loop === undefined ? info.start : loop.start + loop.at) + shifted;
  if (loop === undefined && start < 0) {
    throw new Error(
      `${component} starts at frame ${start}, before the composition's first frame: a <Sequence> inside a trimBefore sequence whose from is below the trim starts in the frames the trim skips`,
    );
  }
  const visibleFrom = info.visibleFrom ?? 0;
  if (start < visibleFrom - FRAME_TOLERANCE) {
    throw new Error(
      `${component} starts at frame ${start}, before the <Sequence> around it shows, at frame ${visibleFrom}: a <Sequence> whose from is below an enclosing trimBefore, or below 0, starts in frames that are skipped; start the sound later or leave it out`,
    );
  }
  if (loop === undefined) return [{ start, end: Number.isFinite(info.end) ? info.end : null, cut: 0 }];
  const first = loop.at + shifted;
  if (first >= loop.length) {
    throw new Error(`${component}: a sound inside a <Loop> starts at its frame ${first}, but a pass is ${loop.length} frames long`);
  }
  const bound = Math.min(loop.end, durationInFrames);
  const last = Math.min(loop.times, Math.ceil((bound - loop.start) / loop.length));
  const skipped = Math.floor((loop.shownFrom - loop.start) / loop.length);
  if (last - skipped > MAX_LOOP_CLIPS) {
    throw new Error(
      `${component}: a sound inside a <Loop> needs ${last - skipped} clips: at most ${MAX_LOOP_CLIPS} are allowed; give the loop fewer passes`,
    );
  }
  const windows: ClipWindow[] = [];
  for (let pass = skipped; pass < last; pass++) {
    const passStart = loop.start + pass * loop.length;
    const start = Math.max(passStart + first, loop.shownFrom);
    const end = Math.min(passStart + loop.to, bound);
    if (start < end - FRAME_TOLERANCE) windows.push({ start, end, cut: start - passStart - first });
  }
  return windows;
}

export type AudioClip = {
  src: string;
  trimStart: number;
  trimEnd: number | undefined;
  sound: Sound;
  loop: boolean;
  video: boolean;
};

export function postCutClip(clip: AudioClip, window: ClipWindow, fps: number, durationInFrames: number): void {
  const trimStart = clip.trimStart + (window.cut / fps) * clip.sound.playbackRate;
  if (clip.trimEnd !== undefined && trimStart >= clip.trimEnd && window.cut > 0) return;
  postClip({ ...clip, trimStart }, window, fps, durationInFrames, window.cut);
}

export function postClip(
  clip: AudioClip,
  window: Omit<ClipWindow, "cut">,
  fps: number,
  durationInFrames: number,
  firstFrame: number,
): void {
  const { start, end } = window;
  const { sound } = clip;
  const playable =
    clip.trimEnd === undefined ? Infinity : ((clip.trimEnd - clip.trimStart) / sound.playbackRate) * fps;
  const fadeOutEnd = sound.fadeOut > 0 && !clip.loop ? start + playable : Infinity;
  const frames = Math.max(1, Math.min(end ?? Infinity, durationInFrames, fadeOutEnd) - start);
  const gain = gainOf(sound, frames, fps, firstFrame);
  const key = [
    clip.src,
    start,
    end,
    clip.trimStart,
    clip.trimEnd,
    gain.volume,
    JSON.stringify(gain.envelope),
    clip.loop,
    clip.video,
    sound.pan,
    sound.playbackRate,
    sound.pitch,
    sound.lowpass,
    sound.highpass,
    JSON.stringify(sound.effects),
    sound.preservePitch,
    sound.loopVolumeCurveBehavior,
    sound.audioStreamIndex,
    sound.voice,
    JSON.stringify(sound.duck),
  ].join("|");
  if (postedAudio.has(key)) return;
  postedAudio.add(key);
  send("supermotion:audio", {
    src: clip.src,
    start: start / fps,
    end: end === null ? null : end / fps,
    trimStart: clip.trimStart,
    trimEnd: clip.trimEnd ?? null,
    volume: gain.volume,
    envelope: gain.envelope,
    loop: clip.loop,
    video: clip.video,
    pan: sound.pan,
    playbackRate: sound.playbackRate,
    pitch: sound.pitch,
    lowpass: sound.lowpass,
    highpass: sound.highpass,
    effects: sound.effects,
    preservePitch: sound.preservePitch,
    loopVolumeCurveBehavior: sound.loopVolumeCurveBehavior,
    audioStreamIndex: sound.audioStreamIndex,
    voice: sound.voice,
    duck: sound.duck,
  });
}
