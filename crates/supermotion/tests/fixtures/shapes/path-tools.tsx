import { mount, View } from "nsh";
import {
  AbsoluteFill,
  Composition,
  Path,
  pathBounds,
  useCurrentFrame,
  usePathBoolean,
  usePathOffset,
  useRoundedPath,
  useTextOutline,
  type PathData,
} from "supermotion";

const square = "M 0 0 L 40 0 L 40 40 L 0 40 Z";
const ring = "M 0 0 L 60 0 L 60 60 L 0 60 Z M 20 20 L 20 40 L 40 40 L 40 20 Z";
const left = "M -50 0 A 50 50 0 1 0 50 0 A 50 50 0 1 0 -50 0 Z";
const right = "M 0 0 A 50 50 0 1 0 100 0 A 50 50 0 1 0 0 0 Z";

function areas(d: PathData): number[] {
  return d.map((sub) => {
    let area = 0;
    let [px, py] = [sub.x, sub.y];
    const to = (x: number, y: number) => {
      area += (px * y - x * py) / 2;
      [px, py] = [x, y];
    };
    for (const [ax, ay, bx, by, x, y] of sub.curves) {
      const [x0, y0] = [px, py];
      for (let step = 1; step <= 32; step++) {
        const t = step / 32;
        const u = 1 - t;
        to(
          u * u * u * x0 + 3 * u * u * t * ax + 3 * u * t * t * bx + t * t * t * x,
          u * u * u * y0 + 3 * u * u * t * ay + 3 * u * t * t * by + t * t * t * y,
        );
      }
    }
    to(sub.x, sub.y);
    return area;
  });
}

const total = (d: PathData) => Math.abs(areas(d).reduce((sum, area) => sum + area, 0));
const near = (actual: number, expected: number, slack: number) => Math.abs(actual - expected) <= slack;

function Scene(props: { bad?: string }) {
  const frame = useCurrentFrame();
  const grown = usePathOffset(square, 10);
  const moving = usePathOffset(square, () => frame() * 2);
  const holed = usePathOffset(ring, 5);
  const cut = usePathBoolean(left, right, "difference");
  const soft = useRoundedPath(square, 8);
  const word = useTextOutline({ text: "I", fontSize: 100 });
  const halo = usePathOffset(() => word().d, 4, { join: "round" });
  if (props.bad === "amount") usePathOffset(square, () => (frame() * 0) / 0);
  if (props.bad === "radius") useRoundedPath(square, -1);
  if (props.bad === "operation") usePathBoolean(left, right, "minus" as "union");

  const checks = [
    () => {
      const bounds = grown().length > 0 && pathBounds(grown());
      return !!bounds && near(bounds.x, -10, 0.1) && near(bounds.width, 60, 0.1) && near(bounds.height, 60, 0.1);
    },
    () => moving().length > 0 && near(pathBounds(moving()).width, 40 + frame() * 4, 0.1),
    () => {
      const [outer, inner] = areas(holed());
      return holed().length === 2 && outer * inner < 0 && near(Math.abs(outer), 4900, 50) && near(Math.abs(inner), 100, 1);
    },
    () => near(total(cut()), Math.PI * 2500 - (5000 * Math.acos(0.5) - 25 * Math.sqrt(7500)), 30),
    () => near(total(soft()), 1600 - (4 - Math.PI) * 64, 1),
    () => halo().length > 0 && near(pathBounds(halo()).width, pathBounds(word().d).width + 8, 0.2),
  ];

  return (
    <AbsoluteFill>
      {checks.map((check, index) => (
        <View
          style={{ position: "absolute", left: index * 20, top: 0, width: 20, height: 20, backgroundColor: check() ? "#00ff00" : "#ff0000" }}
        />
      ))}
      <View style={{ position: "absolute", left: 20, top: 40 }}>
        <Path d={holed()} fill="#ffffff" />
      </View>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="path-tools" width={160} height={120} fps={30} durationInFrames={10} component={Scene} />);
