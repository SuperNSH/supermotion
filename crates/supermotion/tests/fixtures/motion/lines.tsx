import { mount } from "nsh";
import {
  AbsoluteFill,
  Composition,
  attractorPoints,
  blobPaths,
  contourLines,
  delaunayEdges,
  hypotrochoid,
  lissajous,
  pathBounds,
  pathLength,
  rose,
  superformula,
  voronoiCells,
  type PathData,
} from "supermotion";

const BOX = { width: 200, height: 200 };

function check(ok: boolean, what: string): void {
  if (!ok) throw new Error(`motion lines: ${what}`);
}

function near(a: number, b: number, within = 1e-6): boolean {
  return Math.abs(a - b) < within;
}

function refuses(run: () => unknown, message: string): void {
  let found = "no error";
  try {
    run();
  } catch (error) {
    found = (error as Error).message;
  }
  check(found === message, `expected "${message}", got "${found}"`);
}

function ends(path: PathData): { x: number; y: number }[] {
  return path.flatMap((sub) => [{ x: sub.x, y: sub.y }, ...sub.curves.map((c) => ({ x: c[4], y: c[5] }))]);
}

function area(path: PathData): number {
  return path.reduce((sum, sub) => {
    const points = ends([sub]);
    return sum + points.slice(1).reduce((a, p, i) => a + (points[i].x * p.y - p.x * points[i].y) / 2, 0);
  }, 0);
}

function contours(): void {
  const distance = (x: number, y: number) => Math.hypot(x - 100, y - 100);
  const [inner, outer, none] = contourLines(distance, BOX, { levels: [40, 70, 500], cell: 4 });
  check(inner.length === 1 && inner[0].closed, "a distance has one closed ring per level");
  check(ends(inner).every((p) => near(distance(p.x, p.y), 40, 0.2)), "the ring is a circle");
  check(near(pathLength(outer), 2 * Math.PI * 70, 1), "the ring has a circle's length");
  check(none.length === 0, "a level nothing reaches draws nothing");
  const [cut] = contourLines((x) => x, { x: 10, y: 20, width: 40, height: 30 }, { levels: [25] });
  check(cut.length === 1 && !cut[0].closed, "a line that leaves the box is open");
  check(ends(cut).every((p) => near(p.x, 25)), "the box offset is kept");
  check(near(pathBounds(cut).y, 20) && near(pathBounds(cut).height, 30), "the line spans the box");
  const ring = contourLines((x, y) => -Math.abs(distance(x, y) - 50), BOX, { levels: [-10], cell: 4 })[0];
  check(ring.length === 2 && area([ring[0]]) * area([ring[1]]) < 0, "a hole is wound the other way");
}

function blobs(): void {
  const one = blobPaths([{ x: 100, y: 100, radius: 30 }], BOX, { cell: 2 });
  check(one.length === 1 && near(area(one), Math.PI * 900, 20), "one ball is a clockwise circle of its radius");
  const two = (gap: number) =>
    blobPaths([{ x: 100 - gap / 2, y: 100, radius: 20 }, { x: 100 + gap / 2, y: 100, radius: 20 }], BOX, { cell: 2 });
  check(two(46).length === 1, "close balls merge");
  check(two(100).length === 2, "far balls stay apart");
  const edge = blobPaths([{ x: 0, y: 100, radius: 30 }], BOX);
  check(edge.length === 1 && edge[0].closed && pathBounds(edge).x >= 0, "a ball on the edge is closed inside the box");
  check(blobPaths([], BOX).length === 0, "no balls, no outline");
}

function cells(): void {
  const points = [{ x: 50, y: 50 }, { x: 150, y: 50 }, { x: 50, y: 150 }, { x: 150, y: 150 }];
  const found = voronoiCells(points, BOX);
  check(found.length === 4, "four points give four cells");
  found.forEach((cell, i) => {
    check(cell.length === 1 && cell[0].closed && near(area(cell), 10000), `cell ${i} is a quarter`);
    const bounds = pathBounds(cell);
    check(near(bounds.x, points[i].x - 50) && near(bounds.y, points[i].y - 50), `cell ${i} is around its point`);
  });
  const many = Array.from({ length: 200 }, (_, i) => ({ x: (i * 73) % 197, y: (i * 131) % 193 }));
  check(near(voronoiCells(many, BOX).reduce((sum, cell) => sum + area(cell), 0), 40000, 1e-3), "cells fill the box");
  check(voronoiCells([{ x: 10, y: 10 }, { x: 900, y: 10 }], BOX)[1].length === 0, "a point far outside has no cell");
  const edges = delaunayEdges(points, BOX).map((e) => `${e.a}-${e.b}:${e.distance}`).join(" ");
  check(edges === "0-1:100 0-2:100 1-3:100 2-3:100", `square edges, got ${edges}`);
  const middle = delaunayEdges([...points, { x: 100, y: 100 }], BOX).filter((e) => e.b === 4);
  check(middle.length === 4, "the middle point joins all four");
}

function curves(): void {
  const figure = lissajous({ a: 1, b: 2 });
  check(near(figure(0)[0], 1) && near(figure(0)[1], 0) && near(figure(Math.PI / 4)[1], 1), "lissajous");
  const petals = rose({ k: 2, radius: 10 });
  check(near(petals(0)[0], 10) && near(petals(Math.PI / 2)[1], -10), "rose");
  const spiro = hypotrochoid({ fixed: 5, rolling: 3, pen: 5 });
  check(near(spiro(0)[0], 7) && near(spiro(0)[1], 0), "hypotrochoid");
  const round = superformula({ m: 0, radius: 3 });
  check(near(Math.hypot(...round(1.234)), 3), "a superformula with m 0 is a circle");
  const star = superformula({ m: 4, n1: 1, n2: 1, n3: 1 });
  check(near(Math.hypot(...star(Math.PI / 4)), 1 / Math.SQRT2), "superformula");
}

function attractors(): void {
  const clifford = attractorPoints({ kind: "clifford", count: 2 });
  check(clifford[0].x === Math.sin(-1.4 * 0.1) + Math.cos(-1.4 * 0.1), "the first clifford step from 0.1, 0.1");
  for (const kind of ["clifford", "dejong", "lorenz"] as const) {
    const points = attractorPoints({ kind, count: 3000 });
    check(points.length === 3000, `${kind} count`);
    check(points.every((p) => Math.abs(p.x) < 60 && Math.abs(p.y) < 60 && Math.abs(p.z) < 60), `${kind} stays bounded`);
    check(new Set(points.map((p) => p.x)).size > 2900, `${kind} does not settle`);
  }
  check(attractorPoints({ kind: "dejong", count: 1, params: { a: 0 } })[0].x === -Math.cos(-2.3 * 0.1), "params");
}

function refusals(): void {
  const flat = () => 0;
  refuses(() => contourLines(flat, BOX, { levels: [] }), "contourLines: levels must hold at least one number, got none");
  refuses(() => contourLines(flat, BOX, { levels: [0], cell: 0 }), "contourLines: cell must be a positive number, got 0");
  refuses(
    () => contourLines(flat, BOX, { levels: [0], cell: 0.25 }),
    "contourLines: cells must be at most 250000, got 640000",
  );
  refuses(
    () => contourLines(flat, BOX, { levels: Array.from({ length: 21 }, () => 1), cell: 0.4 }),
    "contourLines: cells x levels must be at most 5000000, got 5250000",
  );
  refuses(() => contourLines(() => NaN, BOX, { levels: [0] }), "contourLines: value(0, 0) must be a finite number, got NaN");
  refuses(() => blobPaths([{ x: 0, y: 0, radius: 0 }], BOX), "blobPaths: balls[0].radius must be a positive number, got 0");
  refuses(() => voronoiCells([{ x: 1, y: 1 }, { x: 1, y: 1 }], BOX), "voronoiCells: points[1] repeats points[0]");
  refuses(
    () => delaunayEdges(Array.from({ length: 2001 }, (_, i) => ({ x: i, y: 0 })), BOX),
    "delaunayEdges: points must be at most 2000, got 2001",
  );
  refuses(() => hypotrochoid({ fixed: 5, rolling: 0, pen: 1 }), "hypotrochoid: rolling must be a positive number, got 0");
  refuses(() => superformula({ m: 4, n1: 0 }), "superformula: n1 must be a positive number, got 0");
  refuses(
    () => attractorPoints({ kind: "lorenz", count: 200001 }),
    "attractorPoints: count must be a whole number from 1 to 200000, got 200001",
  );
  refuses(
    () => attractorPoints({ kind: "henon" as "lorenz", count: 1 }),
    'attractorPoints: kind must be "clifford", "dejong" or "lorenz", got henon',
  );
  refuses(
    () => attractorPoints({ kind: "lorenz", count: 1, params: { a: 1 } }),
    "attractorPoints: lorenz takes sigma, rho, beta, dt, got a",
  );
}

function Scene() {
  contours();
  blobs();
  cells();
  curves();
  attractors();
  refusals();
  return <AbsoluteFill />;
}

mount(() => <Composition id="lines" width={200} height={200} fps={30} durationInFrames={1} component={Scene} />);
