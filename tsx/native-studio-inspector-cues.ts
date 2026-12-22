import { clamp, MAX_CUES } from "./native-studio-model";
import { cueSpans, type Cue, type CueWord } from "./text-motion";

export const NEW_CUE_SECONDS = 2;

function words(list: readonly CueWord[] | undefined): { words?: CueWord[] } {
  return list === undefined || list.length === 0 ? {} : { words: [...list] };
}

export function firstCueAfter(cues: readonly Cue[], frame: number): number {
  const index = cues.findIndex((cue) => cue.from > frame);
  return index < 0 ? cues.length : index;
}

export function addCue(cues: readonly Cue[], at: number, length: number, end: number): { cues: Cue[]; index: number } | null {
  if (cues.length >= MAX_CUES) return null;
  const inside = cues.find((cue) => at >= cue.from && at < cue.to);
  const from = inside?.to ?? at;
  const index = firstCueAfter(cues, from - 1);
  const room = Math.min(cues[index]?.from ?? end, end);
  if (room - from < 1) return null;
  const cue: Cue = { from, to: Math.min(room, from + Math.max(1, length)), text: "New caption" };
  return { cues: [...cues.slice(0, index), cue, ...cues.slice(index)], index };
}

export function setCueSpan(cues: readonly Cue[], index: number, edge: "from" | "to", frame: number): Cue[] {
  const cue = cues[index];
  const least = cues[index - 1]?.to ?? 0;
  const most = cues[index + 1]?.from ?? Number.MAX_SAFE_INTEGER;
  const at = edge === "from" ? clamp(Math.round(frame), least, cue.to - 1) : clamp(Math.round(frame), cue.from + 1, most);
  if (cue[edge] === at) return [...cues];
  const { words: timed, ...rest } = { ...cue, [edge]: at };
  const pace = (rest.to - rest.from) / (cue.to - cue.from);
  const moved = (time: number): number => rest.from + Math.round((time - cue.from) * pace);
  const next: Cue = { ...rest, ...words(timed?.map((word) => ({ ...word, from: moved(word.from), to: moved(word.to) }))) };
  return cues.map((other, position) => (position === index ? next : other));
}

export function setCueText(cues: readonly Cue[], index: number, text: string): Cue[] {
  const { words: _timed, ...rest } = cues[index];
  return cues.map((other, position) => (position === index ? { ...rest, text } : other));
}

function partOf(cue: Cue, spans: readonly CueWord[], from: number, to: number, text: string): Cue {
  if (cue.words === undefined) return { from, to, text };
  const inside = spans.filter((word) => word.from >= from && word.from < to).map(({ text: word, ...at }) => ({ from: Math.max(from, Math.round(at.from)), to: Math.min(to, Math.round(at.to)), text: word }));
  return { from, to, text, ...words(inside) };
}

export function splitCue(cues: readonly Cue[], index: number, at: number): Cue[] | null {
  const cue = cues[index];
  if (cue === undefined || at <= cue.from || at >= cue.to || cues.length >= MAX_CUES) return null;
  const spans = cueSpans(cue);
  const next = spans.find((word) => word.from >= at);
  const cut = next?.start ?? cue.text.length;
  const halves = [partOf(cue, spans, cue.from, at, cue.text.slice(0, cut).trim()), partOf(cue, spans, at, cue.to, cue.text.slice(cut).trim())];
  return [...cues.slice(0, index), ...halves, ...cues.slice(index + 1)];
}

export function mergeCues(cues: readonly Cue[], index: number): Cue[] | null {
  const cue = cues[index];
  const next = cues[index + 1];
  if (cue === undefined || next === undefined) return null;
  const timed = cue.words !== undefined && next.words !== undefined ? [...cue.words, ...next.words] : undefined;
  const merged: Cue = { from: cue.from, to: next.to, text: [cue.text, next.text].filter((text) => text !== "").join(" "), ...words(timed) };
  return [...cues.slice(0, index), merged, ...cues.slice(index + 2)];
}

export function removeCue(cues: readonly Cue[], index: number): Cue[] {
  return cues.filter((_, position) => position !== index);
}
