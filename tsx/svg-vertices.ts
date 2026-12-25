import { lineCurve, walkPath } from "./path-grammar";
import type { PathCurve } from "./path";

export type Vertex = {
  readonly x: number;
  readonly y: number;
  readonly before: number;
  into?: number;
  out?: number;
};

export type Vertices = { readonly vertices: readonly Vertex[]; readonly curves: readonly (readonly [number, number, PathCurve])[] };

function heading(points: readonly number[], from: number, step: 2 | -2): number | undefined {
  for (let at = from + step; at >= 0 && at < points.length; at += step) {
    const dx = step > 0 ? points[at] - points[from] : points[from] - points[at];
    const dy = step > 0 ? points[at + 1] - points[from + 1] : points[from + 1] - points[at + 1];
    if (dx !== 0 || dy !== 0) return Math.atan2(dy, dx);
  }
  return undefined;
}

export function verticesOf(d: string): Vertices {
  const vertices: Vertex[] = [];
  const curves: [number, number, PathCurve][] = [];
  let segment: number[] = [];
  let first = 0;
  let closed = false;
  const add = (x0: number, y0: number, curve: PathCurve, inside = false): void => {
    curves.push([x0, y0, curve]);
    if (segment.length === 0) segment.push(x0, y0);
    segment.push(...curve);
    if (inside) return;
    const start = vertices[vertices.length - 1];
    start.out = heading(segment, 0, 2);
    vertices.push({ x: curve[4], y: curve[5], before: curves.length, into: heading(segment, segment.length - 2, -2) });
    segment = [];
  };
  walkPath("svgPaths", d, {
    move: (x, y, implied) => {
      if (!(implied === true && closed)) {
        first = vertices.length;
        vertices.push({ x, y, before: curves.length });
      }
      closed = false;
    },
    line: (x0, y0, x, y) => add(x0, y0, lineCurve(x0, y0, x, y)),
    quad: (x0, y0, cx, cy, x, y) =>
      add(x0, y0, [x0 + (2 / 3) * (cx - x0), y0 + (2 / 3) * (cy - y0), x + (2 / 3) * (cx - x), y + (2 / 3) * (cy - y), x, y]),
    cubic: add,
    close: (x0, y0, x, y) => {
      if (x0 !== x || y0 !== y) add(x0, y0, lineCurve(x0, y0, x, y));
      const start = vertices[first];
      const end = vertices[vertices.length - 1];
      start.into = end.into;
      end.out = start.out;
      closed = true;
    },
  });
  return { vertices, curves };
}

export function bisector({ into, out }: Vertex): number {
  if (into === undefined || out === undefined) return into ?? out ?? 0;
  return into + Math.atan2(Math.sin(out - into), Math.cos(out - into)) / 2;
}
