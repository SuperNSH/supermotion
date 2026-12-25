import { mount, View } from "nsh";
import {
  AbsoluteFill,
  Composition,
  circlePlaces,
  gridPlaces,
  nearPairs,
  parsePath,
  pathPlaces,
  phyllotaxisPlaces,
  scatterPlaces,
  type Place,
} from "supermotion";

const BOX = { width: 200, height: 200 };

function check(ok: boolean, what: string): void {
  if (!ok) throw new Error(`motion places: ${what}`);
}

function near(a: number, b: number): boolean {
  return Math.abs(a - b) < 1e-6;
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

function closest(places: readonly Place[]): number {
  let smallest = Infinity;
  places.forEach((a, i) => places.slice(i + 1).forEach((b) => (smallest = Math.min(smallest, Math.hypot(a.x - b.x, a.y - b.y)))));
  return smallest;
}

function ordered(places: readonly Place[]): void {
  places.forEach((place, i) => {
    check(place.index === i, `index ${place.index} at ${i}`);
    check(near(place.t, places.length === 1 ? 0 : i / (places.length - 1)), `t ${place.t} at ${i}`);
  });
}

function grids(): void {
  const places = gridPlaces(3, 2, { x: 10, y: 20, width: 60, height: 40 });
  ordered(places);
  check(places.map((p) => `${p.x},${p.y}`).join(" ") === "20,30 40,30 60,30 20,50 40,50 60,50", "cell centres row by row");
  check(places.every((p) => p.angle === 0), "a grid is not turned");
}

function circles(): void {
  const ring = circlePlaces(4, { radius: 10 });
  ordered(ring);
  check(near(ring[0].x, 10) && near(ring[0].y, 0) && near(ring[1].x, 0) && near(ring[1].y, 10), "a ring starts east and runs clockwise");
  check(ring[0].angle === 90 && ring[1].angle === 180, "a ring is turned along the circle");
  const half = circlePlaces(3, { radius: 10, start: 180, sweep: 180 });
  check(near(half[0].x, -10) && near(half[1].y, -10) && near(half[2].x, 10), "an arc holds both ends");
  check(circlePlaces(3, { radius: 1, sweep: -90 })[0].angle === -90, "a backwards arc is turned backwards");
}

function paths(): void {
  const down = pathPlaces("M 0 0 L 0 100", 3, { from: 0.2, to: 0.8 });
  ordered(down);
  check(near(down[0].y, 20) && near(down[1].y, 50) && near(down[2].y, 80) && near(down[0].angle, 90), "from and to");
  const moved = pathPlaces("M 0 0 L 100 0", 3, { offset: 0.25 });
  check(near(moved[0].x, 25) && near(moved[1].x, 75) && near(moved[2].x, 25), "offset wraps round the path");
  const square = "M 0 0 L 10 0 L 10 10 L 0 10 Z";
  const corners = pathPlaces(square, 4);
  check(near(corners[3].x, 0) && near(corners[3].y, 10), "a closed path does not repeat its start");
  check(near(pathPlaces(parsePath(square), 4)[3].y, 10), "path data works like a string");
  check(pathPlaces(square, 1).length === 1, "one place");
}

function spirals(): void {
  const seeds = phyllotaxisPlaces(50, { spacing: 3, x: 1, y: 2 });
  ordered(seeds);
  seeds.forEach((p, i) => check(near(Math.hypot(p.x - 1, p.y - 2), 3 * Math.sqrt(i)), `spiral radius at ${i}`));
  check(near(seeds[1].angle, 180 * (3 - Math.sqrt(5))), "the golden angle");
}

function scatters(): void {
  const places = scatterPlaces(BOX, { distance: 12, seed: "a" });
  ordered(places);
  check(places.length > 120, `only ${places.length} places fill the box`);
  check(closest(places) >= 12, `two places are ${closest(places)} apart`);
  check(places.every((p) => p.x >= 0 && p.x < 200 && p.y >= 0 && p.y < 200), "places stay in the box");
  const some = scatterPlaces(BOX, { distance: 12, seed: "a", count: 30 });
  ordered(some);
  check(some.length === 30 && closest(some) >= 12, "count keeps that many, still apart");
  check(Math.max(...some.map((p) => p.x)) - Math.min(...some.map((p) => p.x)) > 100, "count picks from the whole box");
  check(scatterPlaces({ width: 10, height: 10 }, { distance: 50, count: 9 }).length === 1, "count is at most");
}

function pairs(): void {
  const points = [{ x: 9, y: 0 }, { x: 0, y: 0 }, { x: 4, y: 3 }, { x: 100, y: 0 }];
  const found = nearPairs(points, 6).map((p) => `${p.a}-${p.b}:${p.distance.toFixed(3)}`).join(" ");
  check(found === "0-2:5.831 1-2:5.000", `near pairs, got ${found}`);
}

function refusals(): void {
  refuses(() => gridPlaces(0, 2, BOX), "gridPlaces: columns must be a positive whole number, got 0");
  refuses(() => gridPlaces(100, 51, BOX), "gridPlaces: columns x rows must be at most 5000, got 5100");
  refuses(() => circlePlaces(5001, { radius: 1 }), "circlePlaces: count must be a whole number from 1 to 5000, got 5001");
  refuses(() => circlePlaces(2, { radius: NaN }), "circlePlaces: radius must be a finite number, got NaN");
  refuses(() => pathPlaces("M 0 0 L 1 0", 2, { from: 2 }), "pathPlaces: from and to must run from 0 to 1, got 2 and 1");
  refuses(() => phyllotaxisPlaces(2, { spacing: 0 }), "phyllotaxisPlaces: spacing must be a positive number, got 0");
  refuses(() => scatterPlaces(BOX, { distance: 0 }), "scatterPlaces: distance must be a positive number, got 0");
  refuses(() => scatterPlaces({ width: 0, height: 1 }, { distance: 1 }), "scatterPlaces: box.width must be a positive number, got 0");
  refuses(() => scatterPlaces(BOX, { distance: 1 }), "scatterPlaces: the box must hold at most 5000 places, distance 1 is too small");
  refuses(() => nearPairs([], -1), "nearPairs: maxDistance must be a positive number, got -1");
  refuses(() => nearPairs([{ x: 0, y: NaN }], 1), "nearPairs: points[0].y must be a finite number, got NaN");
}

function layoutOf(layout: string, seed: string): Place[] {
  if (layout === "grid") return gridPlaces(4, 2, { y: 50, width: 200, height: 100 });
  if (layout === "circle") return circlePlaces(4, { radius: 80, x: 100, y: 100 });
  if (layout === "path") return pathPlaces("M 20 100 L 180 100", 5);
  if (layout === "phyllotaxis") return phyllotaxisPlaces(40, { spacing: 12, x: 100, y: 100 });
  return scatterPlaces(BOX, { distance: 20, seed });
}

function Scene({ layout = "grid", seed = "a" }: { layout?: string; seed?: string }) {
  grids();
  circles();
  paths();
  spirals();
  scatters();
  pairs();
  refusals();
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      {layoutOf(layout, seed).map((place) => (
        <View style={{ position: "absolute", left: place.x - 2, top: place.y - 2, width: 5, height: 5, backgroundColor: "#ffffff" }} />
      ))}
    </AbsoluteFill>
  );
}

mount(() => <Composition id="places" width={200} height={200} fps={30} durationInFrames={1} component={Scene} />);
