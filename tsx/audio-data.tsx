import { Canvas, type CanvasRenderingContext2D, type JSX, type ViewStyle } from "nsh";

import { useKit } from "./kit";
import { ConfigContext, FrameContext, isAudioPass } from "./host";
import { interpolateColors } from "./color";
import { rejectAccessor } from "./math";

const BYTE = 255;
const MAX_BANDS = 64;
const DEFAULT_BANDS = 32;
const RELEASE_SPAN = 4;
const DEFAULT_PULSE_DECAY = 8;
const MIN_BAR = 2;
const TAU = Math.PI * 2;
const DEFAULT_WAVEFORM_POINTS = 1024;
const MAX_WAVEFORM_POINTS = 4096;
const DEFAULT_RELEASE = 0.12;

export type AudioSample = {
  readonly volume: number;
  readonly peak: number;
  readonly bands: readonly number[];
};

export type AudioData = {
  at(frame: number): AudioSample;
};

export type AudioDataOptions = {
  bands?: number;
};

type Analysis = {
  frames: number;
  bands: number;
  volume: Uint8Array;
  peak: Uint8Array;
  spectrum: Uint8Array;
};

type AnalysisWire = {
  frames: number;
  bands: number;
  volume: string;
  peak: string;
  spectrum: string;
};

const SILENT_WIRE: AnalysisWire = { frames: 0, bands: 0, volume: "", peak: "", spectrum: "" };

function decodeAnalysis(wire: AnalysisWire): Analysis {
  return {
    frames: wire.frames,
    bands: wire.bands,
    volume: Buffer.from(wire.volume, "base64"),
    peak: Buffer.from(wire.peak, "base64"),
    spectrum: Buffer.from(wire.spectrum, "base64"),
  };
}

export function useAudioData(src: string, options: AudioDataOptions = {}): () => AudioData {
  const bands = wholeCount(options.bands ?? DEFAULT_BANDS, "useAudioData", "bands");
  const config = ConfigContext();
  const answer = useKit<AnalysisWire>(
    "audio-data",
    { src, fps: config.fps, bands, covers: config.durationInFrames },
    SILENT_WIRE,
  );
  let view: { wire: AnalysisWire; data: AudioData } | undefined;
  return () => {
    const wire = answer();
    if (view?.wire !== wire) view = { wire, data: sampleAt(decodeAnalysis(wire), bands) };
    return view.data;
  };
}

const rawAnalysis = new WeakMap<AudioData, { analysis: Analysis; bands: number }>();

function sampleAt(analysis: Analysis, bands: number): AudioData {
  const silent: AudioSample = { volume: 0, peak: 0, bands: new Array<number>(bands).fill(0) };
  const data: AudioData = {
    at(frame: number): AudioSample {
      rejectAccessor("useAudioData.at", "frame", frame);
      const index = Math.floor(frame);
      if (!(index >= 0 && index < analysis.frames)) return silent;
      const start = index * bands;
      const values = new Array<number>(bands);
      for (let band = 0; band < bands; band++) values[band] = analysis.spectrum[start + band] / BYTE;
      return {
        volume: analysis.volume[index] / BYTE,
        peak: analysis.peak[index] / BYTE,
        bands: values,
      };
    },
  };
  rawAnalysis.set(data, { analysis, bands });
  return data;
}

export type WaveformData = {
  readonly points: number;
  readonly seconds: number;
  readonly peaks: readonly number[];
};

export type WaveformOptions = {
  points?: number;
};

export function useWaveform(src: string, options: WaveformOptions = {}): () => WaveformData {
  const points = wholeCount(options.points ?? DEFAULT_WAVEFORM_POINTS, "useWaveform", "points", MAX_WAVEFORM_POINTS);
  const answer = useKit<WaveformAnswer>("audio-waveform", { src, points }, NO_WAVEFORM);
  let view: { answer: WaveformAnswer; data: WaveformData } | undefined;
  return () => {
    const raw = answer();
    if (view?.answer !== raw) {
      const bytes = Buffer.from(raw.peaks, "base64");
      const peaks = new Array<number>(bytes.length);
      for (let i = 0; i < bytes.length; i++) peaks[i] = (bytes[i] / BYTE) * 2 - 1;
      view = { answer: raw, data: { points: raw.points, seconds: raw.seconds, peaks } };
    }
    return view.data;
  };
}

export type WaveformBar = {
  readonly index: number;
  readonly low: number;
  readonly high: number;
  readonly amplitude: number;
};

export type WaveformPortion = {
  startTimeInSeconds: number;
  durationInSeconds: number;
  numberOfSamples: number;
};

export function getWaveformPortion(waveform: WaveformData, portion: WaveformPortion): WaveformBar[] {
  const count = wholeCount(portion.numberOfSamples, "getWaveformPortion", "numberOfSamples", MAX_WAVEFORM_POINTS);
  const start = portion.startTimeInSeconds;
  const duration = positive(portion.durationInSeconds, "getWaveformPortion", "durationInSeconds");
  if (!Number.isFinite(start) || start < 0) {
    throw new Error(`getWaveformPortion: startTimeInSeconds must be finite and not negative, got ${start}`);
  }
  const perSecond = waveform.seconds > 0 ? waveform.points / waveform.seconds : 0;
  const bars: WaveformBar[] = [];
  for (let index = 0; index < count; index++) {
    const first = Math.max(0, Math.floor((start + (duration * index) / count) * perSecond));
    const end = Math.min(waveform.points, Math.ceil((start + (duration * (index + 1)) / count) * perSecond));
    let low = 0;
    let high = 0;
    for (let point = first; point < end; point++) {
      low = Math.min(low, waveform.peaks[point * 2]);
      high = Math.max(high, waveform.peaks[point * 2 + 1]);
    }
    bars.push({ index, low, high, amplitude: Math.max(-low, high) });
  }
  return bars;
}

export type SmoothingOptions = {
  fps: number;
  release?: number;
};

export function smoothedBands(data: AudioData, frame: number, options: SmoothingOptions): number[] {
  rejectAccessor("smoothedBands", "frame", frame);
  const fps = positive(options.fps, "smoothedBands", "fps");
  const release = positive(options.release ?? DEFAULT_RELEASE, "smoothedBands", "release");
  return releasedBands(data, Math.floor(frame), fps, release, data.at(frame).bands.length);
}

export function smoothedVolume(data: AudioData, frame: number, options: SmoothingOptions): number {
  rejectAccessor("smoothedVolume", "frame", frame);
  const fps = positive(options.fps, "smoothedVolume", "fps");
  const release = positive(options.release ?? DEFAULT_RELEASE, "smoothedVolume", "release");
  return releasedLevel(data, Math.floor(frame), fps, release);
}

export type Beats = {
  readonly bpm: number;
  readonly beats: readonly number[];
  readonly onsets: readonly number[];
  beatAt(frame: number): number;
  pulse(frame: number, decay?: number): number;
  onsetAt(frame: number): number;
  onsetPulse(frame: number, decay?: number): number;
};

type BeatAnswer = { bpm: number; beats: number[]; onsets: number[] };

const NO_BEATS: BeatAnswer = { bpm: 0, beats: [], onsets: [] };

export function useBeats(src: string): Beats {
  const fps = ConfigContext().fps;
  const answer = useKit<BeatAnswer>("audio-beats", { src }, NO_BEATS);
  const indexAt = (helper: string, times: readonly number[], frame: number): number => {
    rejectAccessor(helper, "frame", frame);
    return lastAtOrBefore(times, frame / fps);
  };
  const decayAt = (helper: string, times: readonly number[], frame: number, decay: number): number => {
    const index = indexAt(helper, times, frame);
    if (!Number.isFinite(decay) || decay < 0) throw new Error(`useBeats: decay must be finite and not negative, got ${decay}`);
    return index < 0 ? 0 : Math.exp(-decay * (frame / fps - times[index]));
  };
  return {
    get bpm() {
      return answer().bpm;
    },
    get beats() {
      return answer().beats;
    },
    get onsets() {
      return answer().onsets;
    },
    beatAt(frame: number): number {
      return indexAt("useBeats.beatAt", answer().beats, frame);
    },
    pulse(frame: number, decay: number = DEFAULT_PULSE_DECAY): number {
      return decayAt("useBeats.pulse", answer().beats, frame, decay);
    },
    onsetAt(frame: number): number {
      return indexAt("useBeats.onsetAt", answer().onsets, frame);
    },
    onsetPulse(frame: number, decay: number = DEFAULT_PULSE_DECAY): number {
      return decayAt("useBeats.onsetPulse", answer().onsets, frame, decay);
    },
  };
}

function lastAtOrBefore(times: readonly number[], seconds: number): number {
  let low = 0;
  let high = times.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (times[middle] <= seconds) low = middle + 1;
    else high = middle;
  }
  return low - 1;
}

export type SilenceSpan = {
  readonly start: number;
  readonly end: number;
};

export type SilenceOptions = {
  threshold?: number;
  minSeconds?: number;
};

export function useSilences(src: string, options: SilenceOptions = {}): () => readonly SilenceSpan[] {
  const threshold = options.threshold ?? -50;
  const minSeconds = options.minSeconds ?? 0.5;
  if (!Number.isFinite(threshold) || threshold > 0) {
    throw new Error(`useSilences: threshold is a level in dB at or below 0, got ${threshold}`);
  }
  if (!Number.isFinite(minSeconds) || minSeconds < 0) {
    throw new Error(`useSilences: minSeconds must be finite and not negative, got ${minSeconds}`);
  }
  const answer = useKit<{ spans: SilenceSpan[] }>("audio-silences", { src, threshold, minSeconds }, { spans: [] });
  return () => answer().spans;
}

export type SpectrumKind = "bars" | "line" | "circle" | "mirror";

export type SpectrumProps = {
  src: string;
  bands?: number;
  kind?: SpectrumKind;
  color?: string;
  release?: number;
  style?: ViewStyle;
};

const SPECTRUM_KINDS: readonly string[] = ["bars", "line", "circle", "mirror"];

export function Spectrum(props: SpectrumProps): JSX.Element {
  if (isAudioPass()) return null;
  const kindOf = (): SpectrumKind => {
    const kind = props.kind ?? "bars";
    if (!SPECTRUM_KINDS.includes(kind)) {
      throw new Error(`Spectrum: kind must be bars, line, circle or mirror, got "${kind}"`);
    }
    return kind;
  };
  kindOf();
  const bands = wholeCount(props.bands ?? DEFAULT_BANDS, "Spectrum", "bands");
  const release = positive(props.release ?? 0.12, "Spectrum", "release");
  const data = useAudioData(props.src, { bands });
  const frame = FrameContext().frame;
  const fps = ConfigContext().fps;
  return (
    <Canvas
      style={{ width: 960, height: 320, ...props.style }}
      draw={(cx, size) => {
        const levels = releasedBands(data(), frame(), fps, release, bands);
        drawSpectrum(cx, size, levels, kindOf(), props.color ?? "#38bdf8");
      }}
    />
  );
}

function drawSpectrum(
  cx: CanvasRenderingContext2D,
  size: { width: number; height: number },
  levels: number[],
  kind: SpectrumKind,
  color: string,
): void {
  const { width, height } = size;
  const count = levels.length;
  const slot = width / count;
  const bar = slot * 0.64;
  const gradient = cx.createLinearGradient(0, height, 0, 0);
  gradient.addColorStop(0, color);
  gradient.addColorStop(1, interpolateColors(0.55, [0, 1], [color, "#ffffff"]));
  if (kind === "bars") {
    cx.fillStyle = gradient;
    levels.forEach((level, index) => {
      const top = Math.max(MIN_BAR, level * height);
      cx.beginPath();
      cx.roundRect(index * slot + (slot - bar) / 2, height - top, bar, top, bar / 2);
      cx.fill();
    });
    return;
  }
  if (kind === "mirror") {
    cx.fillStyle = gradient;
    levels.forEach((level, index) => {
      const half = Math.max(MIN_BAR / 2, (level * height) / 2);
      cx.beginPath();
      cx.roundRect(index * slot + (slot - bar) / 2, height / 2 - half, bar, half * 2, bar / 2);
      cx.fill();
    });
    return;
  }
  if (kind === "line") {
    const points = levels.map((level, index) => ({
      x: count > 1 ? (index / (count - 1)) * width : width / 2,
      y: height - level * height * 0.94,
    }));
    const first = points[0];
    const last = points[count - 1];
    cx.beginPath();
    points.forEach((point, index) => (index === 0 ? cx.moveTo(point.x, point.y) : cx.lineTo(point.x, point.y)));
    cx.lineTo(last.x, height);
    cx.lineTo(first.x, height);
    cx.closePath();
    cx.globalAlpha = 0.18;
    cx.fillStyle = color;
    cx.fill();
    cx.globalAlpha = 1;
    cx.beginPath();
    points.forEach((point, index) => (index === 0 ? cx.moveTo(point.x, point.y) : cx.lineTo(point.x, point.y)));
    cx.lineJoin = "round";
    cx.lineWidth = 4;
    cx.strokeStyle = gradient;
    cx.stroke();
    return;
  }
  const centreX = width / 2;
  const centreY = height / 2;
  const radius = Math.min(width, height);
  const inner = radius * 0.2;
  cx.lineCap = "round";
  cx.lineWidth = Math.max(2, (TAU * inner * 0.55) / count);
  cx.strokeStyle = color;
  levels.forEach((level, index) => {
    const angle = -Math.PI / 2 + (TAU * index) / count;
    const outer = inner + Math.max(MIN_BAR, level * radius * 0.3);
    cx.beginPath();
    cx.moveTo(centreX + Math.cos(angle) * inner, centreY + Math.sin(angle) * inner);
    cx.lineTo(centreX + Math.cos(angle) * outer, centreY + Math.sin(angle) * outer);
    cx.stroke();
  });
}

export type VolumeMeterProps = {
  src: string;
  orientation?: "vertical" | "horizontal";
  color?: string;
  release?: number;
  style?: ViewStyle;
};

const METER_HOLD_SECONDS = 0.6;

export function VolumeMeter(props: VolumeMeterProps): JSX.Element {
  if (isAudioPass()) return null;
  const orientation = props.orientation ?? "vertical";
  if (orientation !== "vertical" && orientation !== "horizontal") {
    throw new Error(`VolumeMeter: orientation must be vertical or horizontal, got "${orientation}"`);
  }
  const release = positive(props.release ?? 0.15, "VolumeMeter", "release");
  const data = useAudioData(props.src, { bands: 1 });
  const frame = FrameContext().frame;
  const fps = ConfigContext().fps;
  const size = orientation === "vertical" ? { width: 48, height: 360 } : { width: 360, height: 48 };
  return (
    <Canvas
      style={{ ...size, ...props.style }}
      draw={(cx, canvas) => {
        const now = Math.floor(frame());
        const level = releasedLevel(data(), now, fps, release);
        const peak = meterLevel(heldPeak(data(), now, fps, METER_HOLD_SECONDS));
        drawMeter(cx, canvas, orientation, level, peak, props.color ?? "#34d399");
      }}
    />
  );
}

const METER_FLOOR_DB = -50;

function meterLevel(volume: number): number {
  const decibels = 20 * Math.log10(Math.max(volume, 1e-9));
  return Math.min(1, Math.max(0, (decibels - METER_FLOOR_DB) / -METER_FLOOR_DB));
}

function releasedLevel(data: AudioData, frame: number, fps: number, release: number): number {
  let held = 0;
  const reach = Math.ceil(release * fps * RELEASE_SPAN);
  const decay = Math.exp(-1 / (release * fps));
  const raw = rawAnalysis.get(data);
  let fade = 1;
  if (raw !== undefined) {
    const { analysis } = raw;
    for (let ago = 0; ago <= reach && frame - ago >= 0; ago++) {
      if (fade <= held) break;
      const index = frame - ago;
      if (index < analysis.frames) {
        const value = meterLevel(analysis.volume[index] / BYTE) * fade;
        if (value > held) held = value;
      }
      fade *= decay;
    }
    return held;
  }
  for (let ago = 0; ago <= reach && frame - ago >= 0; ago++) {
    if (fade <= held) break;
    const value = meterLevel(data.at(frame - ago).volume) * fade;
    if (value > held) held = value;
    fade *= decay;
  }
  return held;
}

function heldPeak(data: AudioData, frame: number, fps: number, seconds: number): number {
  let held = 0;
  const reach = Math.ceil(seconds * fps);
  const raw = rawAnalysis.get(data);
  if (raw !== undefined) {
    const { analysis } = raw;
    for (let ago = 0; ago <= reach && frame - ago >= 0; ago++) {
      const index = frame - ago;
      if (index < analysis.frames) {
        const value = analysis.peak[index] / BYTE;
        if (value > held) held = value;
        if (held >= 1) break;
      }
    }
    return held;
  }
  for (let ago = 0; ago <= reach && frame - ago >= 0; ago++) {
    const value = data.at(frame - ago).peak;
    if (value > held) held = value;
    if (held >= 1) break;
  }
  return held;
}

function drawMeter(
  cx: CanvasRenderingContext2D,
  size: { width: number; height: number },
  orientation: "vertical" | "horizontal",
  level: number,
  peak: number,
  color: string,
): void {
  const { width, height } = size;
  const along = orientation === "vertical" ? height : width;
  const across = orientation === "vertical" ? width : height;
  const radius = across / 2;
  const track = (x: number, y: number, w: number, h: number) => {
    cx.beginPath();
    cx.roundRect(x, y, w, h, radius);
    cx.fill();
  };
  cx.fillStyle = "rgba(255, 255, 255, 0.08)";
  track(0, 0, width, height);
  const fill = Math.min(along, Math.max(level * along, 0));
  const gradient =
    orientation === "vertical"
      ? cx.createLinearGradient(0, height, 0, 0)
      : cx.createLinearGradient(0, 0, width, 0);
  gradient.addColorStop(0, color);
  gradient.addColorStop(1, interpolateColors(0.55, [0, 1], [color, "#ffffff"]));
  cx.fillStyle = gradient;
  if (fill >= 1 && orientation === "vertical") track(0, along - fill, across, fill);
  else if (fill >= 1) track(0, 0, fill, across);
  const marker = Math.min(along - 3, Math.max(0, peak * along));
  cx.fillStyle = "#ffffff";
  if (orientation === "vertical") cx.fillRect(0, along - marker - 2, across, 3);
  else cx.fillRect(marker - 1, 0, 3, across);
}

export type WaveformProps = {
  src: string;
  points?: number;
  color?: string;
  progress?: () => number;
  style?: ViewStyle;
};

type WaveformAnswer = { points: number; seconds: number; peaks: string };

const NO_WAVEFORM: WaveformAnswer = { points: 0, seconds: 0, peaks: "" };

export function Waveform(props: WaveformProps): JSX.Element {
  if (isAudioPass()) return null;
  const points = wholeCount(props.points ?? 160, "Waveform", "points", 4096);
  const answer = useKit<WaveformAnswer>("audio-waveform", { src: props.src, points }, NO_WAVEFORM);
  let decoded: { raw: WaveformAnswer; peaks: Uint8Array } | undefined;
  return (
    <Canvas
      style={{ width: 960, height: 160, ...props.style }}
      draw={(cx, size) => {
        const raw = answer();
        if (decoded?.raw !== raw) decoded = { raw, peaks: Buffer.from(raw.peaks, "base64") };
        const played = props.progress ? Math.min(1, Math.max(0, props.progress())) : 1;
        drawWaveform(cx, size, decoded.peaks, played, props.color ?? "#38bdf8");
      }}
    />
  );
}

function drawWaveform(
  cx: CanvasRenderingContext2D,
  size: { width: number; height: number },
  peaks: Uint8Array,
  played: number,
  color: string,
): void {
  const { width, height } = size;
  const count = peaks.length / 2;
  if (count === 0) return;
  const middle = height / 2;
  const slot = width / count;
  const bar = slot * 0.6;
  cx.fillStyle = color;
  for (let index = 0; index < count; index++) {
    const low = (peaks[index * 2] / BYTE) * 2 - 1;
    const high = (peaks[index * 2 + 1] / BYTE) * 2 - 1;
    const top = middle - high * middle * 0.92;
    const bottom = middle - low * middle * 0.92;
    const reached = (index + 0.5) / count <= played;
    cx.globalAlpha = reached ? 1 : 0.3;
    cx.beginPath();
    cx.roundRect(index * slot + (slot - bar) / 2, top, bar, Math.max(MIN_BAR, bottom - top), bar / 2);
    cx.fill();
  }
  cx.globalAlpha = 1;
}

export type BeatPulseProps = {
  src: string;
  size?: number;
  color?: string;
  style?: ViewStyle;
};

export function BeatPulse(props: BeatPulseProps): JSX.Element {
  if (isAudioPass()) return null;
  const size = positive(props.size ?? 240, "BeatPulse", "size");
  const beats = useBeats(props.src);
  const frame = FrameContext().frame;
  return (
    <Canvas
      style={{ width: size, height: size, ...props.style }}
      draw={(cx, canvas) => {
        const pulse = beats.pulse(frame());
        drawPulse(cx, canvas, pulse, props.color ?? "#f472b6");
      }}
    />
  );
}

function drawPulse(cx: CanvasRenderingContext2D, size: { width: number; height: number }, pulse: number, color: string): void {
  const radius = (Math.min(size.width, size.height) / 2) * 0.55 * (1 + 0.2 * pulse);
  const centreX = size.width / 2;
  const centreY = size.height / 2;
  cx.fillStyle = color;
  cx.globalAlpha = 0.35 + 0.65 * pulse;
  cx.beginPath();
  cx.arc(centreX, centreY, radius, 0, TAU);
  cx.fill();
  cx.globalAlpha = 0.5 * pulse;
  cx.strokeStyle = color;
  cx.lineWidth = 3 + 6 * pulse;
  cx.beginPath();
  cx.arc(centreX, centreY, radius * 1.3, 0, TAU);
  cx.stroke();
  cx.globalAlpha = 1;
}

function wholeCount(value: number, who: string, name: string, max: number = MAX_BANDS): number {
  if (!Number.isInteger(value) || value < 1 || value > max) {
    throw new Error(`${who}: ${name} must be a whole number from 1 to ${max}, got ${value}`);
  }
  return value;
}

function positive(value: number, who: string, name: string): number {
  if (!Number.isFinite(value) || value <= 0) throw new Error(`${who}: ${name} must be finite and above 0, got ${value}`);
  return value;
}

function releasedBands(data: AudioData, frame: number, fps: number, release: number, bands: number): number[] {
  const held = new Array<number>(bands).fill(0);
  const reach = Math.ceil(release * fps * RELEASE_SPAN);
  const decay = Math.exp(-1 / (release * fps));
  const raw = rawAnalysis.get(data);
  let fade = 1;
  if (raw !== undefined && raw.bands === bands) {
    const { analysis } = raw;
    const scale = 1 / BYTE;
    for (let ago = 0; ago <= reach && frame - ago >= 0; ago++) {
      const index = frame - ago;
      if (index < analysis.frames) {
        const start = index * bands;
        const factor = fade * scale;
        for (let band = 0; band < bands; band++) {
          const value = analysis.spectrum[start + band] * factor;
          if (value > held[band]) held[band] = value;
        }
      }
      fade *= decay;
    }
    return held;
  }
  for (let ago = 0; ago <= reach && frame - ago >= 0; ago++) {
    const levels = data.at(frame - ago).bands;
    for (let band = 0; band < bands; band++) {
      const value = levels[band] * fade;
      if (value > held[band]) held[band] = value;
    }
    fade *= decay;
  }
  return held;
}
