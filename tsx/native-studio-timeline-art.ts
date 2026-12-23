import type { CanvasRenderingContext2D } from "nsh";

import { fadeFactor, isSilent, propAt } from "./native-studio-eval";
import { baseValue, type StudioLayer } from "./native-studio-model";
import { trackOf } from "./native-studio-reducer";
import type { HostFilmstrip } from "./native-studio-host";
import { clipBands, hasVolumeLine, soundIn, transitionPx, volumeY, type Band } from "./native-studio-timeline-hit";
import { columnsOf, filmChunks, missingFile, noFfmpeg, noSound, PEAK_PX, peakChunks, PEAKS_PER_CHUNK, peakRate, stripHeight, TILES_PER_CHUNK, tileSeconds, type StripSpan } from "./native-studio-timeline-media";
import type { Timeline } from "./native-studio-timeline-model";
import { animatedProps, hasAnimatedProps, type LayerRow } from "./native-studio-timeline-rows";
import { TRACKS, TRACK_TONE_OF, UI, type TrackTone } from "./native-studio-kit";

export type Shown = { offset: number; width: number };
type Cx = CanvasRenderingContext2D;

const LEVELS = [1, 2, 4, 8, 0.5, 0.25];
const MIN_TILE = 20;
const TICK = 3;
const CUE_GAP = 1;
const CUE_TEXT_ROOM = 26;
const TROUBLE: Record<string, string> = { [noFfmpeg]: "Install ffmpeg to see this clip", [missingFile]: "File not found" };

export function toneOf(layer: StudioLayer): TrackTone {
  return TRACK_TONE_OF[layer.kind === "caption" ? "captions" : layer.kind];
}

function stripSpan(tl: Timeline, layer: StudioLayer, shown: Shown): StripSpan | null {
  if (layer.media === null || layer.src === null) return null;
  const { trim, rate, loop, reverse } = layer.media;
  const perPx = ((reverse ? -1 : 1) * rate) / tl.fps() / tl.px();
  const info = tl.strips.info(layer.src);
  const seconds = info.status === "ready" ? info.value.seconds : undefined;
  const loopLength = loop && seconds !== undefined && seconds > trim ? seconds - trim : null;
  const start = reverse ? trim + (loopLength ?? (layer.duration * rate) / tl.fps()) : trim;
  return { time: start + shown.offset * perPx, perPx, width: shown.width, offset: shown.offset, loopFrom: trim, loopLength };
}

export function tileWidth(tl: Timeline, src: string, height: number): number {
  const info = tl.strips.info(src);
  const { width, height: tall } = info.status === "ready" ? info.value : { width: undefined, height: undefined };
  return Math.max(MIN_TILE, Math.round(height * (width !== undefined && tall !== undefined && tall > 0 ? width / tall : 16 / 9)));
}

type ClipAsks = { film: { chunks: ReturnType<typeof filmChunks>; height: number; tile: number } | null; peaks: ReturnType<typeof peakChunks> };

export function clipAsks(tl: Timeline, row: LayerRow, shown: Shown): ClipAsks {
  const { layer } = row;
  const span = shown.width > 0 && tl.px() > 0 ? stripSpan(tl, layer, shown) : null;
  if (span === null || layer.src === null) return { film: null, peaks: [] };
  const bands = clipBands(layer, row.height, soundIn(tl, layer));
  const peaks = bands.wave === null ? [] : peakChunks(layer.src, span);
  if (bands.film === null) return { film: null, peaks };
  const tile = tileWidth(tl, layer.src, bands.film.height);
  const height = stripHeight(bands.film.height);
  return { film: { chunks: filmChunks(layer.src, span, tile, height), height, tile }, peaks };
}

function drawTile(cx: Cx, sheet: HostFilmstrip, tile: number, x: number, band: Band, width: number): void {
  const left = (tile % sheet.columns) * sheet.width;
  const top = Math.floor(tile / sheet.columns) * sheet.height;
  cx.drawImage(sheet.url, left, top, sheet.width, sheet.height, x, band.top, width, band.height);
}

function filmAt(tl: Timeline, path: string, height: number, seconds: number, time: number): { sheet: HostFilmstrip; tile: number } | null {
  for (const level of LEVELS) {
    const each = seconds * level;
    const index = Math.floor(Math.max(0, time) / each);
    const sheet = tl.strips.loaded<HostFilmstrip>(`film/${path}/${height}/${each * TILES_PER_CHUNK}/${Math.floor(index / TILES_PER_CHUNK)}`);
    if (sheet !== null) return { sheet, tile: index % TILES_PER_CHUNK };
  }
  return null;
}

function drawFilm(cx: Cx, tl: Timeline, layer: StudioLayer, span: StripSpan, band: Band, asks: NonNullable<ClipAsks["film"]>, ink: string): void {
  const path = layer.src as string;
  const states = asks.chunks.map((chunk) => tl.strips.film(path, chunk, asks.height));
  const failed = states.find((state) => state.status === "failed");
  if (failed?.status === "failed" && states.every((state) => state.status === "failed")) {
    drawNote(cx, TROUBLE[failed.code] ?? "No preview", band, span.width, ink);
    return;
  }
  const seconds = tileSeconds(span, asks.tile);
  cx.fillStyle = `${UI.sunken}66`;
  cx.fillRect(0, band.top, span.width, band.height);
  for (const { x, time } of columnsOf(span, asks.tile)) {
    const found = filmAt(tl, path, asks.height, seconds, time);
    if (found !== null) drawTile(cx, found.sheet, found.tile, x, band, asks.tile);
    cx.fillStyle = `${UI.sunken}8c`;
    cx.fillRect(x + asks.tile - 1, band.top, 1, band.height);
  }
}

function drawNote(cx: Cx, text: string, band: Band, width: number, ink: string): void {
  if (width < 60) return;
  cx.globalAlpha = 0.8;
  cx.fillStyle = ink;
  cx.font = "10px sans-serif";
  cx.textBaseline = "middle";
  cx.fillText(text, 8, band.top + band.height / 2);
  cx.globalAlpha = 1;
}

function peakAt(tl: Timeline, path: string, rate: number, time: number): number | null {
  for (const level of LEVELS) {
    const each = rate / level;
    const chunk = PEAKS_PER_CHUNK / each;
    const index = Math.floor(Math.max(0, time) / chunk);
    const peaks = tl.strips.loaded<number[]>(`peaks/${path}/${chunk}/${index}`);
    if (peaks !== null) return peaks[Math.min(peaks.length - 1, Math.floor((Math.max(0, time) - index * chunk) * each))] ?? 0;
  }
  return null;
}

function loudness(layer: StudioLayer, local: number): number {
  const { media } = layer;
  if (media === null) return 1;
  const at = Math.min(layer.duration - 1, Math.max(0, local));
  return propAt(layer, "volume", at) * fadeFactor(at, media.fadeIn) * fadeFactor(layer.duration - 1 - at, media.fadeOut);
}

function drawWave(cx: Cx, tl: Timeline, layer: StudioLayer, span: StripSpan, band: Band, chunks: ClipAsks["peaks"], ink: string): void {
  const path = layer.src as string;
  const states = chunks.map((chunk) => tl.strips.peaks(path, chunk));
  const middle = band.top + band.height - 1;
  const failed = states.find((state) => state.status === "failed");
  if (failed?.status === "failed" && layer.kind === "audio") drawNote(cx, TROUBLE[failed.code] ?? (failed.code === noSound ? "No sound" : "No waveform"), band, span.width, ink);
  const rate = peakRate(span);
  const px = tl.px();
  cx.beginPath();
  for (const { x, time } of columnsOf(span, PEAK_PX)) {
    const peak = peakAt(tl, path, rate, time);
    const height = peak === null ? 0 : Math.min(1, peak * loudness(layer, (x + span.offset) / px)) * (band.height - 2);
    cx.rect(x, middle - Math.max(0.5, height), PEAK_PX - 0.6, Math.max(0.5, height));
  }
  cx.globalAlpha = layer.media !== null && isSilent(layer.media) ? 0.25 : 0.75;
  cx.fillStyle = ink;
  cx.fill();
  cx.globalAlpha = 1;
}

function drawFades(cx: Cx, layer: StudioLayer, band: Band, px: number, shown: Shown, width: number): void {
  const { media } = layer;
  if (media === null) return;
  const edges = [
    { fade: media.fadeIn, at: (away: number): number => away - shown.offset },
    { fade: media.fadeOut, at: (away: number): number => width - away - shown.offset },
  ];
  for (const { fade, at } of edges) {
    const reach = Math.min(fade * px, width);
    if (reach <= 1) continue;
    cx.beginPath();
    cx.moveTo(at(0), band.top);
    for (let step = 0; step <= 16; step++) cx.lineTo(at((reach * step) / 16), band.top + band.height * (1 - fadeFactor(step, 16)));
    cx.closePath();
    cx.fillStyle = `${UI.sunken}99`;
    cx.fill();
  }
}

function drawVolume(cx: Cx, layer: StudioLayer, band: Band, px: number, shown: Shown, bold: boolean): void {
  const keys = layer.keyframes.volume ?? [];
  cx.beginPath();
  if (keys.length === 0) {
    const y = volumeY(band, baseValue(layer, "volume"));
    cx.moveTo(0, y);
    cx.lineTo(shown.width, y);
  } else {
    for (let x = 0; x <= shown.width; x += 4) cx.lineTo(x, volumeY(band, propAt(layer, "volume", (x + shown.offset) / px)));
  }
  cx.strokeStyle = `${UI.text}${bold ? "d9" : "80"}`;
  cx.lineWidth = 1;
  cx.stroke();
}

function drawCues(cx: Cx, layer: StudioLayer, height: number, px: number, shown: Shown, tone: TrackTone): void {
  const top = height > 34 ? 17 : 2;
  const tall = height - top - 3;
  cx.font = "10px sans-serif";
  cx.textBaseline = "middle";
  for (const cue of layer.caption?.cues ?? []) {
    const left = cue.from * px - shown.offset;
    const width = Math.max(1, (Math.min(cue.to, layer.duration) - cue.from) * px - CUE_GAP);
    if (left > shown.width || left + width < 0 || cue.from >= layer.duration) continue;
    cx.fillStyle = `${TRACKS[tone].line}59`;
    cx.beginPath();
    cx.roundRect(left, top, width, tall, 2);
    cx.fill();
    if (width < CUE_TEXT_ROOM || tall < 12) continue;
    cx.save();
    cx.clip();
    cx.fillStyle = TRACKS[tone].text;
    cx.fillText(cue.text.replace(/\s+/g, " "), Math.max(left, 0) + 4, top + tall / 2);
    cx.restore();
  }
}

function drawTicks(cx: Cx, layer: StudioLayer, height: number, px: number, shown: Shown): void {
  if (!hasAnimatedProps(layer)) return;
  const frames = new Set(animatedProps(layer).flatMap((prop) => trackOf(layer, prop).map(({ frame }) => frame)));
  cx.fillStyle = UI.keyframe;
  for (const frame of frames) {
    const x = frame * px - shown.offset;
    if (x < -TICK || x > shown.width + TICK) continue;
    drawDiamond(cx, x, height - TICK - 1.5, TICK);
    cx.fill();
  }
}

export function drawDiamond(cx: Cx, x: number, y: number, reach: number): void {
  cx.beginPath();
  cx.moveTo(x, y - reach);
  cx.lineTo(x + reach, y);
  cx.lineTo(x, y + reach);
  cx.lineTo(x - reach, y);
  cx.closePath();
}

function drawWedge(cx: Cx, from: number, to: number, height: number, ink: string): void {
  cx.beginPath();
  cx.moveTo(from, 0);
  cx.lineTo(to, 0);
  cx.lineTo(from, height);
  cx.closePath();
  cx.fillStyle = `${UI.sunken}a6`;
  cx.fill();
  cx.strokeStyle = ink;
  cx.globalAlpha = 0.7;
  cx.lineWidth = 1;
  cx.beginPath();
  cx.moveTo(to, 0);
  cx.lineTo(from, height);
  cx.stroke();
  cx.globalAlpha = 1;
}

function drawPictures(cx: Cx, tl: Timeline, src: string, band: Band, shown: Shown, ink: string): void {
  const picture = tl.strips.thumbnail(src, 256);
  if (picture.status === "failed") return drawNote(cx, TROUBLE[picture.code] ?? "No preview", band, shown.width, ink);
  if (picture.status !== "ready") return;
  const width = tileWidth(tl, src, band.height);
  for (let x = -(shown.offset % width); x < shown.width; x += width) cx.drawImage(picture.value.url, x, band.top, width - 1, band.height);
}

export function drawClip(cx: Cx, tl: Timeline, row: LayerRow, shown: Shown, asks: ClipAsks, active: boolean): void {
  const { layer, height } = row;
  const px = tl.px();
  if (px <= 0 || shown.width <= 0) return;
  const tone = toneOf(layer);
  const ink = TRACKS[tone].line;
  const width = layer.duration * px;
  const bands = clipBands(layer, height, soundIn(tl, layer));
  cx.strokeStyle = `${ink}40`;
  cx.lineWidth = 1;
  cx.strokeRect(0.5 - shown.offset, 0.5, width - 1, height - 1);
  const span = stripSpan(tl, layer, shown);
  if (span !== null && bands.film !== null && asks.film !== null) drawFilm(cx, tl, layer, span, bands.film, asks.film, ink);
  if (layer.kind === "image" && layer.src !== null && bands.film !== null) drawPictures(cx, tl, layer.src, bands.film, shown, ink);
  if (span !== null && bands.wave !== null) {
    drawWave(cx, tl, layer, span, bands.wave, asks.peaks, ink);
    drawFades(cx, layer, bands.wave, px, shown, width);
    if (hasVolumeLine(layer, height, bands)) drawVolume(cx, layer, bands.wave, px, shown, active);
  }
  if (layer.kind === "caption") drawCues(cx, layer, height, px, shown, tone);
  const into = transitionPx(layer, "in", px);
  const out = transitionPx(layer, "out", px);
  if (into !== null) drawWedge(cx, into.near - shown.offset, into.far - shown.offset, height, ink);
  if (out !== null) drawWedge(cx, width - out.near - shown.offset, width - out.far - shown.offset, height, ink);
  if (!row.expanded) drawTicks(cx, layer, height, px, shown);
}
