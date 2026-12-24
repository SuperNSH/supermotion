import { computed } from "nsh";
import { useKit } from "./kit";
import { lineCurve } from "./path-grammar";
import type { PathCurve, PathData, PathSubpath } from "./path";

export type TextOutlineOptions = {
  text: string;
  fontFamily?: string;
  fontWeight?: number;
  fontSize: number;
};

export type TextOutlineData = {
  d: PathData;
  advance: number;
  glyphs: PathData[];
};

type OutlineAnswer = { contours: number[][]; glyphEnds: number[]; advance: number };

const NO_OUTLINE: OutlineAnswer = { contours: [], glyphEnds: [], advance: 0 };

function contourOf(points: readonly number[]): PathSubpath {
  const curves: PathCurve[] = [];
  for (let at = 2; at < points.length; at += 2) {
    curves.push(lineCurve(points[at - 2], points[at - 1], points[at], points[at + 1]));
  }
  return { x: points[0], y: points[1], curves, closed: true };
}

export function useTextOutline(options: TextOutlineOptions): () => TextOutlineData {
  const { text, fontFamily, fontWeight, fontSize } = options;
  const answer = useKit<OutlineAnswer>("text-outline", { text, fontFamily, fontWeight, fontSize }, NO_OUTLINE);
  return computed(() => {
    const { contours, glyphEnds, advance } = answer();
    const d = contours.map(contourOf);
    const glyphs = glyphEnds.map((end, index) => d.slice(glyphEnds[index - 1] ?? 0, end));
    return { d, advance, glyphs };
  });
}
