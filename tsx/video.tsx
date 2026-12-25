import { effect, Image, untracked, Video as NshVideo } from "nsh";
import type { ImageStyle, VideoRef } from "nsh";

import { clipWindows, postClip, postCutClip, soundOf, type AudioClip, type ClipWindow, type SoundProps } from "./gain";
import { ConfigContext, DEFAULT_CONFIG, FrameContext, isAudioPass, isLive, postStudio, send, type FrameInfo } from "./host";
import { useKit } from "./kit";

export type MediaInfo = {
  duration: number;
  hasAudio: boolean;
  hasVideo: boolean;
  width: number;
  height: number;
  fps: number | null;
};

export function useMediaInfo(src: string): () => MediaInfo | null {
  if (typeof src !== "string" || src.length === 0) {
    throw new Error(`useMediaInfo: src must be a non-empty string, not ${JSON.stringify(src)}`);
  }
  return useKit<MediaInfo | null>("media-info", { src }, null);
}

export type VideoSource = string | { readonly url: string };

export type VideoProps = Omit<SoundProps, "playbackRate"> & {
  src: VideoSource;
  style?: ImageStyle;
  trimStart?: number;
  trimEnd?: number;
  playbackRate?: number | ((frame: number) => number);
  muted?: boolean;
  loop?: boolean;
  reverse?: boolean;
  freezeAt?: number;
  resizeMode?: "fill" | "contain" | "cover" | "none" | "scale-down";
  toneMapping?: "auto" | "none" | "aces" | "neutral";
};

export type AnimatedImageProps = Pick<VideoProps, "src" | "style" | "trimStart" | "trimEnd" | "playbackRate" | "loop" | "reverse" | "freezeAt" | "resizeMode">;

const VIDEO_URL = "asset:/.supermotion-video/";
const TONE_TAGS = new Map<unknown, string>([["auto", ""], ["none", ".plain"], ["aces", ".aces"], ["neutral", ".neutral"]]);
const HOLD_MICROS = 10;
const REVERSE_INSET_SECONDS = 0.0005;
const TOLERANCE = 1e-9;
const MAX_PASSES = 1000;
const ANIMATED_IMAGE = /\.(gif|webp|apng)$/i;
const REMOTE_SOURCE = /^https?:\/\//i;

function sourceOf(source: VideoSource, component: string): string {
  const url = typeof source === "string" ? source : source.url;
  if (typeof url !== "string" || url.length === 0) {
    throw new Error(`${component}: src must be a file path, an asset URL or an imported asset, not ${JSON.stringify(url)}`);
  }
  return url;
}

function animatedPath(src: string): string {
  return REMOTE_SOURCE.test(src) ? src.replace(/[?#].*$/, "") : src;
}

function escapeSource(src: string): string {
  return encodeURIComponent(src).replace(/~/g, "%7E").replace(/%/g, "~");
}

function sequenceFrames(info: FrameInfo, durationInFrames: number): number {
  const end = durationInFrames > 0 ? Math.min(info.end, durationInFrames) : info.end;
  return Number.isFinite(end) ? Math.max(0, end - info.start) : Infinity;
}

function cumulativeRates(rate: (frame: number) => number, frames: number): (frame: number) => number {
  const table = [0];
  const extend = (frame: number): void => {
    while (table.length <= frame) {
      const index = table.length - 1;
      const value = untracked(() => rate(index));
      if (!Number.isFinite(value) || value <= 0) {
        throw new Error(`<Video>: playbackRate returned ${value} at frame ${index}: it must be a positive number`);
      }
      table.push(table[index] + value);
    }
  };
  extend(frames);
  return (frame) => {
    extend(frame);
    return table[frame];
  };
}

function elapsedSeconds(
  rate: number | ((frame: number) => number),
  frames: number,
  fps: number,
  freezeAt: number | undefined,
): (frame: number) => number {
  const held = (frame: number): number => Math.max(0, freezeAt === undefined ? frame : Math.min(frame, freezeAt));
  if (typeof rate === "number") return (frame) => (held(frame) * rate) / fps;
  const total = cumulativeRates(rate, frames);
  return (frame) => {
    const position = held(frame);
    const whole = Math.floor(position);
    const before = total(whole);
    return (before + (total(whole + 1) - before) * (position - whole)) / fps;
  };
}

function clipSeconds(elapsed: number, start: number, end: number | undefined, loop: boolean, reverse: boolean): number {
  const span = end === undefined ? 0 : end - start;
  const offset = loop && span > 0 ? Math.max(0, elapsed - span * Math.floor(elapsed / span + TOLERANCE)) : elapsed;
  if (reverse && end !== undefined) return Math.max(start, end - offset - REVERSE_INSET_SECONDS);
  return start + offset;
}

function clipMicros(seconds: number, end: number | undefined): number {
  const micros = Math.round(seconds * 1e6);
  return Math.max(0, end === undefined ? micros : Math.min(micros, Math.round(end * 1e6) - HOLD_MICROS));
}

function failRender(message: string): void {
  send("supermotion:cancel-render", { message });
}

type Pass = { window: Omit<ClipWindow, "cut">; trimStart: number; frame: number };

function loopedWindows(
  window: ClipWindow,
  durationInFrames: number,
  firstOffset: number,
  span: number,
  rate: number,
  fps: number,
): Pass[] {
  const bound = Math.min(window.end ?? Infinity, durationInFrames);
  const passes: Pass[] = [];
  let at = window.start;
  let skipped = firstOffset;
  while (at < bound - TOLERANCE) {
    const length = ((span - skipped) / rate) * fps;
    passes.push({ window: { start: at, end: Math.min(at + length, bound) }, trimStart: skipped, frame: at - window.start + window.cut });
    if (passes.length > MAX_PASSES) break;
    at += length;
    skipped = 0;
  }
  return passes;
}

export function Video(props: VideoProps) {
  const src = sourceOf(props.src, "<Video>");
  const info = FrameContext();
  const config = ConfigContext();
  const fps = config.fps > 0 ? config.fps : DEFAULT_CONFIG.fps;
  const rate = props.playbackRate ?? 1;
  const trimStart = props.trimStart ?? 0;
  const trimEnd = props.trimEnd;
  const loop = props.loop ?? false;
  const reverse = props.reverse ?? false;
  const freezeAt = props.freezeAt;
  const toneMapping = props.toneMapping ?? "auto";
  if (!TONE_TAGS.has(toneMapping)) {
    throw new Error(`<Video>: toneMapping must be "auto", "none", "aces" or "neutral", not ${JSON.stringify(toneMapping)}`);
  }
  if (typeof rate === "number" && (!Number.isFinite(rate) || rate <= 0)) {
    throw new Error("<Video>: playbackRate must be a positive number");
  }
  if (!Number.isFinite(trimStart) || trimStart < 0) {
    throw new Error("<Video>: trimStart must be a finite number, not below 0");
  }
  if (trimEnd !== undefined && (!Number.isFinite(trimEnd) || trimEnd <= trimStart)) {
    throw new Error("<Video>: trimEnd must be a finite number after trimStart");
  }
  if (freezeAt !== undefined && (!Number.isFinite(freezeAt) || freezeAt < 0)) {
    throw new Error("<Video>: freezeAt must be a finite frame, not below 0");
  }
  const frames = sequenceFrames(info, config.durationInFrames);
  if (typeof rate !== "number" && !(frames >= 1 && Number.isFinite(frames))) {
    throw new Error("<Video>: a playbackRate function needs a sequence with a duration of at least one frame");
  }
  const muted = props.muted ?? false;
  const silent = muted || reverse || freezeAt !== undefined;
  postStudio({
    kind: "video",
    name: src.slice(src.lastIndexOf("/") + 1),
    from: info.start,
    end: Number.isFinite(info.end) ? info.end : null,
    depth: (info.depth ?? 0) + 1,
    sound: !silent,
  });
  if (!silent && typeof rate !== "number") {
    throw new Error("<Video>: a playbackRate function plays no sound: set muted");
  }
  if (!silent && !Number.isFinite(frames) && loop) {
    throw new Error("<Video>: sound with loop needs a sequence with a duration");
  }
  const audioPass = isAudioPass();
  if (audioPass && silent) return null;
  const media = loop || (!audioPass && reverse && trimEnd === undefined) ? useMediaInfo(src) : undefined;
  const clipEnd = (): number | undefined => {
    const duration = media?.()?.duration;
    const end = trimEnd ?? duration;
    if (end !== undefined && end <= trimStart) {
      failRender(`<Video>: the clip ends at ${end} s, no later than its trimStart of ${trimStart} s`);
      return undefined;
    }
    if (loop && trimEnd !== undefined && duration !== undefined && trimEnd > duration) {
      failRender(`<Video>: trimEnd ${trimEnd} s is past the end of ${JSON.stringify(src)}, which is ${duration} s long`);
      return undefined;
    }
    return end;
  };
  if (!silent && !isLive() && typeof rate === "number") {
    const sound = soundOf("<Video>", { ...props, playbackRate: rate }, info.rate);
    const shift = (info.trimBefore / fps) * rate;
    const windows = clipWindows("<Video>", info, 0, config.durationInFrames);
    const clip: AudioClip = { src, trimStart: trimStart + shift, trimEnd, sound, loop: false, video: true };
    if (loop) {
      effect(() => {
        const end = clipEnd();
        if (end === undefined) return;
        const span = end - trimStart;
        for (const window of windows) {
          const skipped = shift + (window.cut / fps) * sound.playbackRate;
          const offset = span > 0 ? skipped - span * Math.floor(skipped / span + TOLERANCE) : 0;
          const passes = loopedWindows(window, config.durationInFrames, Math.max(0, offset), span, sound.playbackRate, fps);
          if (passes.length > MAX_PASSES) {
            failRender(`<Video loop>: sound needs more than ${MAX_PASSES} passes: set muted`);
            return;
          }
          for (const pass of passes) {
            postClip({ ...clip, trimStart: trimStart + pass.trimStart, trimEnd: end }, pass.window, fps, config.durationInFrames, pass.frame);
          }
        }
      });
    } else {
      for (const window of windows) postCutClip(clip, window, fps, config.durationInFrames);
    }
  }
  if (audioPass) return null;
  const localFrames = Number.isFinite(frames) ? Math.ceil(info.trimBefore + frames * info.rate) : 0;
  const elapsed = elapsedSeconds(rate, localFrames, fps, freezeAt);
  const seconds = (end: number | undefined): number =>
    clipSeconds(elapsed(info.frame()), trimStart, end, loop, reverse);
  const box = (): ImageStyle => ({ objectFit: props.resizeMode ?? "contain", width: "100%", height: "100%", ...props.style });
  if (isLive()) {
    let player: VideoRef | undefined;
    effect(() => {
      player?.seek(seconds(clipEnd()));
    });
    return (
      <NshVideo
        src={src}
        ref={(node: VideoRef | null) => {
          player = node ?? undefined;
          node?.seek(seconds(clipEnd()));
        }}
        paused
        muted
        style={box()}
      />
    );
  }
  const picture = (): string => {
    const end = clipEnd();
    const tone = TONE_TAGS.get(toneMapping);
    return `${VIDEO_URL}${clipMicros(seconds(end), end)}${tone}/${escapeSource(src)}`;
  };
  return <Image src={picture()} style={box()} />;
}

export type TrackFile = {
  kind: string;
  version: number;
  width: number;
  height: number;
  duration: number;
  times: readonly number[];
  points: readonly { start: readonly number[]; lostAt: number | null; xy: readonly (readonly number[])[] }[];
};

export type TrackedPointOptions = Pick<VideoProps, "trimStart" | "trimEnd" | "playbackRate" | "loop" | "reverse" | "freezeAt" | "resizeMode"> & {
  point?: number;
  width: number;
  height: number;
  smooth?: boolean;
};

export type TrackedPoint = { x: number; y: number; lost: boolean };

function fitScale(mode: NonNullable<VideoProps["resizeMode"]>, across: number, down: number): [number, number] {
  if (mode === "fill") return [across, down];
  const scale = mode === "cover" ? Math.max(across, down) : mode === "none" ? 1 : Math.min(across, down, mode === "scale-down" ? 1 : Infinity);
  return [scale, scale];
}

export function useTrackedPoint(track: TrackFile, options: TrackedPointOptions): () => TrackedPoint {
  if (track?.kind !== "supermotion-track") {
    throw new Error("useTrackedPoint: the file is not a supermotion-track file; make one with supermotion prep track");
  }
  if (track.version !== 1) {
    throw new Error(`useTrackedPoint: unknown supermotion-track version ${track.version}`);
  }
  const index = options.point ?? 0;
  const point = track.points[index];
  if (point === undefined) {
    throw new Error(`useTrackedPoint: point ${index} is out of range: the file has ${track.points.length}`);
  }
  const info = FrameContext();
  const config = ConfigContext();
  const fps = config.fps > 0 ? config.fps : DEFAULT_CONFIG.fps;
  const rate = options.playbackRate ?? 1;
  const trimStart = options.trimStart ?? 0;
  const loop = options.loop ?? false;
  const reverse = options.reverse ?? false;
  const end = options.trimEnd ?? (loop || reverse ? track.duration : undefined);
  const frames = sequenceFrames(info, config.durationInFrames);
  const elapsed = elapsedSeconds(rate, Number.isFinite(frames) ? Math.ceil(info.trimBefore + frames * info.rate) : 0, fps, options.freezeAt);
  const [across, down] = fitScale(options.resizeMode ?? "contain", options.width / track.width, options.height / track.height);
  const left = (options.width - track.width * across) / 2;
  const top = (options.height - track.height * down) / 2;
  const { times } = track;
  return () => {
    const seconds = clipMicros(clipSeconds(elapsed(info.frame()), trimStart, end, loop, reverse), end) / 1e6;
    let low = 0;
    let high = times.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (times[middle] <= seconds + 1e-6) low = middle + 1;
      else high = middle;
    }
    const at = Math.max(0, low - 1);
    let [x, y] = point.xy[at];
    const next = point.xy[at + 1];
    if (options.smooth && next !== undefined) {
      const part = Math.min(1, Math.max(0, (seconds - times[at]) / (times[at + 1] - times[at])));
      x += (next[0] - x) * part;
      y += (next[1] - y) * part;
    }
    return { x: left + x * across, y: top + y * down, lost: point.lostAt !== null && at >= point.lostAt };
  };
}

export function AnimatedImage(props: AnimatedImageProps) {
  const src = sourceOf(props.src, "<AnimatedImage>");
  if (!ANIMATED_IMAGE.test(animatedPath(src))) {
    throw new Error(`<AnimatedImage>: src ${JSON.stringify(src)} must be a .gif, .webp or .apng file`);
  }
  return <Video {...props} muted loop={props.loop ?? true} />;
}
