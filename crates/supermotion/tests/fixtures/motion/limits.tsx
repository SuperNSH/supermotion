import { mount } from "nsh";
import { AbsoluteFill, Composition, contourLines, delaunayEdges, voronoiCells, type PathData } from "supermotion";

const BOX = { width: 1920, height: 1080 };

const spread = (i: number, size: number) => ((i * size) % 1) * BOX.width;

const LAYOUTS: Record<string, (i: number) => { x: number; y: number }> = {
  scattered: (i) => ({ x: spread(i, Math.SQRT2), y: (spread(i, Math.sqrt(3)) * BOX.height) / BOX.width }),
  row: (i) => ({ x: (i * BOX.width) / 2000, y: 540 }),
  column: (i) => ({ x: 960, y: (i * BOX.height) / 2000 }),
  ring: (i) => ({ x: 960 + 500 * Math.cos((i * Math.PI) / 1000), y: 540 + 500 * Math.sin((i * Math.PI) / 1000) }),
};

function area(path: PathData): number {
  return path.reduce((sum, sub) => {
    const xs = [sub.x, ...sub.curves.map((curve) => curve[4])];
    const ys = [sub.y, ...sub.curves.map((curve) => curve[5])];
    return sum + xs.slice(1).reduce((twice, x, i) => twice + xs[i] * ys[i + 1] - x * ys[i], 0) / 2;
  }, 0);
}

function Scene({ kind = "scattered", call = "cells" }: { kind?: string; call?: string }) {
  if (kind === "levels") {
    const levels = Array.from({ length: 20 }, (_, i) => (i - 10) / 6);
    const found = contourLines((x, y) => Math.sin(x / 40) + Math.cos(y / 40), { width: 500, height: 500 }, { levels, cell: 1 });
    if (found.length !== 20) throw new Error("motion limits: one path per level");
  } else {
    const points = Array.from({ length: 2000 }, (_, i) => LAYOUTS[kind](i));
    if (call === "cells") {
      const cells = voronoiCells(points, BOX);
      const filled = cells.reduce((sum, cell) => sum + area(cell), 0);
      if (cells.length !== 2000 || Math.abs(filled - BOX.width * BOX.height) > 1) {
        throw new Error(`motion limits: the cells fill the box once, got ${filled}`);
      }
    } else if (delaunayEdges(points, BOX).length < 1999) {
      throw new Error("motion limits: the points are joined");
    }
  }
  return <AbsoluteFill />;
}

mount(() => <Composition id="limits" component={Scene} durationInFrames={1} fps={30} width={100} height={100} />);
