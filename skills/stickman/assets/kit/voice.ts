export type Loudness = Record<string, number[]>;
type Spoken = { id: string; from: number; text: string };

export function mouthOpen(line: Spoken, frame: number, loudness: Loudness) {
  const at = frame - line.from;
  if (at < 0) return 0;
  const heard = loudness[line.id];
  if (heard) return heard[at] ?? 0;
  const spoken = line.text.length * 1.7;
  return at < spoken ? Math.abs(Math.sin(at * 0.9)) * 0.8 : 0;
}
