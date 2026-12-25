import { AbsoluteFill, Composition, Img, gridSim, useBake, useCurrentFrame, useVideoConfig, type BakeSpec } from "supermotion";
import { mount } from "nsh";

type Props = { kind: string; seed?: string };

const CELLS = { rule: "life", width: 16, height: 16, colors: ["#000000", "#ffffff"] } as const;
const row = (columns: number[]) => columns.map((column): [number, number, number] => [column + 0.5, 7.5, 0.6]);
const sweep = [{ radius: 1.6, path: [{ frame: 0, position: [3, 3] }, { frame: 10, position: [13, 3] }] }];

function cells(props: Props): BakeSpec {
  if (props.kind === "blinker") return gridSim({ ...CELLS, start: { circles: row([6, 7, 8]) } });
  if (props.kind === "across") return gridSim({ ...CELLS, start: { circles: row([15, 0, 1]) } });
  if (props.kind === "fenced") return gridSim({ ...CELLS, wrap: false, start: { circles: row([15, 0, 1]) } });
  if (props.kind === "barren") return gridSim({ ...CELLS, birth: [], survive: [], start: { circles: row([6, 7, 8]) } });
  if (props.kind === "soup") return gridSim({ ...CELLS, seed: props.seed, start: { density: 0.4 } });
  if (props.kind === "stamped") return gridSim({ ...CELLS, obstacles: sweep });
  const dish = { rule: "reaction-diffusion", width: 64, height: 64, colors: ["#000000", "#ffffff"] } as const;
  const drop: [number, number, number][] = [[32, 32, 5]];
  if (props.kind === "coral") return gridSim({ ...dish, start: { circles: drop } });
  if (props.kind === "starved") return gridSim({ ...dish, feed: 0.01, kill: 0.1, start: { circles: drop } });
  if (props.kind === "sterile") return gridSim(dish);
  if (props.kind === "trailed") return gridSim({ ...dish, obstacles: [{ radius: 4, path: [{ frame: 0, position: [12, 12] }, { frame: 19, position: [52, 12] }] }] });
  if (props.kind === "rich") return gridSim({ ...dish, feed: 0.2 });
  if (props.kind === "deadly") return gridSim({ ...dish, kill: -1 });
  const room = { rule: "smoke", width: 64, height: 64, stepsPerFrame: 3, colors: ["#000000", "#ffffff"] } as const;
  const chimney = { radius: 5, emit: 1, path: [{ frame: 0, position: [32, 54] }] };
  const wall = { radius: 8, path: [{ frame: 0, position: [32, 34] }] };
  const paddle = { radius: 5, path: [{ frame: 0, position: [8, 32] }, { frame: 19, position: [56, 32] }] };
  const puff: [number, number, number][] = [[32, 32, 6]];
  if (props.kind === "rising") return gridSim({ ...room, obstacles: [chimney] });
  if (props.kind === "deflected") return gridSim({ ...room, obstacles: [chimney, wall] });
  if (props.kind === "hanging") return gridSim({ ...room, buoyancy: 0, dissipation: 1, start: { circles: puff } });
  if (props.kind === "fading") return gridSim({ ...room, buoyancy: 0, dissipation: 0.95, start: { circles: puff } });
  if (props.kind === "swept") return gridSim({ ...room, buoyancy: 0, dissipation: 1, start: { circles: puff }, obstacles: [paddle] });
  const smoky: Record<string, object> = {
    loud: { obstacles: [{ ...chimney, emit: 2 }] },
    hasty: { iterations: 0 },
    eternal: { dissipation: 1.5 },
    heavy: { buoyancy: 50 },
    wrapped: { wrap: true },
  };
  if (smoky[props.kind] !== undefined) return { ...gridSim(room), ...smoky[props.kind] };
  if (props.kind === "born") return gridSim({ ...dish, birth: [3] });
  const wrong: Record<string, object> = {
    crowd: { birth: [9] },
    listless: { survive: 3 },
    round: { wrap: "yes" },
    water: { damping: 0.1 },
    thick: { start: { density: 2 } },
    smoky: { obstacles: [{ radius: 2, emit: 1, path: [{ frame: 0, position: [4, 4] }] }] },
  };
  return { ...gridSim(CELLS), ...wrong[props.kind] };
}

function Cells(_: Props) {
  const bake = useBake("cells");
  const frame = useCurrentFrame();
  const { width, height } = useVideoConfig();
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Img src={bake.image("grid", frame())} style={{ width, height }} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="cells" width={160} height={160} fps={30} durationInFrames={20} component={Cells} bakes={(props: Props) => ({ cells: cells(props) })} />
));
