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
