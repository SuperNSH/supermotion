import { AbsoluteFill, Composition, Img, Mesh, Scene3D, gridSim, physics, useBake, useCurrentFrame, useVideoConfig, type BakeSpec } from "supermotion";
import { mount } from "nsh";

type Props = { kind: string; seed?: string; image?: string };

const POOL = { rule: "ripple", width: 80, height: 80 } as const;
const MARK = { rule: "ripple", width: 16, height: 16, speed: 0, damping: 0, colors: ["#000000", "#ffffff"] } as const;
const moving = [{ radius: 5, path: [{ frame: 0, position: [16, 40] }, { frame: 30, position: [60, 40] }] }];
const standing = [{ radius: 5, path: [{ frame: 0, position: [40, 40] }] }];

function water(props: Props): BakeSpec {
  if (props.kind === "img" || props.kind === "map" || props.kind === "nan") return gridSim({ ...MARK, start: { circles: [[4.5, 4.5, 3]] } });
  if (props.kind === "picture") return gridSim({ ...MARK, start: { image: props.image } });
  if (props.kind === "drops") return gridSim({ ...POOL, seed: props.seed, drops: { rate: 20, strength: 1 } });
  if (props.kind === "wake") return gridSim({ ...POOL, obstacles: moving });
  if (props.kind === "standing") return gridSim({ ...POOL, obstacles: standing });
  if (props.kind === "calm") return gridSim(POOL);
  if (props.kind === "poses") return physics({ bodies: { water: { shape: "sphere", radius: 1, positions: [0, 1, 0] } } });
  const wrong: Record<string, object> = {
    crowded: { width: 800, height: 600 },
    narrow: { width: 8 },
    rule: { rule: "lenia" },
    field: { feed: 0.05 },
    fast: { speed: 0.9 },
    eager: { stepsPerFrame: 65 },
    lost: { obstacles: [{ radius: 5, path: [] }] },
    sizeless: { obstacles: [{ path: [{ frame: 0, position: [40, 40] }] }] },
    rateless: { drops: { strength: 2 } },
    weak: { drops: { rate: 5 } },
    colour: { colors: ["#000000", "wet"] },
  };
  return { ...gridSim(POOL), ...wrong[props.kind] };
}

function Water(props: Props) {
  const bake = useBake("water");
  const frame = useCurrentFrame();
  const { width, height } = useVideoConfig();
  const source = () => bake.image(props.kind === "poses" ? "water" : "grid", props.kind === "nan" ? NaN : frame());
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      {props.kind === "map" ? (
        <Scene3D width={width} height={height} camera={{ position: [0, 0, 5], target: [0, 0, 0], fov: 45 }} environment="none">
          <Mesh geometry="plane" args={[4.142, 4.142]} material={{ map: { src: source(), filter: "nearest" }, unlit: true }} />
        </Scene3D>
      ) : (
        <Img src={source()} style={{ width, height }} />
      )}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="water" width={160} height={160} fps={30} durationInFrames={40} component={Water} bakes={(props: Props) => ({ water: water(props) })} />
));
