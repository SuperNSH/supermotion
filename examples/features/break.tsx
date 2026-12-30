import {
  AbsoluteFill,
  Audio,
  ballistic,
  Composition,
  createRandom,
  curlNoise3D,
  fracture,
  Light,
  Mesh,
  physics,
  Pieces3D,
  Points3D,
  Scene3D,
  Sequence,
  sfx,
  shake,
  svgTexture,
  useBake,
  useCurrentFrame,
  type BakeEvent,
  type Vec3,
} from "supermotion";
import { mount } from "nsh";

const FPS = 30;
const INSIDE = "#ffdf9a";
const DUST = 60;
const MARKS = 12;

const house = fracture("assets/house.glb", { pieces: 40, at: [0.9, 3, 2.5], spread: 1.4, seed: 4 });

const crash = () => ({
  crash: physics({
    ground: true,
    events: { minStrength: 1.5, limit: 80 },
    bodies: {
      ball: { shape: "sphere", radius: 0.55, density: 12, positions: [5, 3.6, 14], velocity: [-10, 1, -28], ccd: true },
      ...house.bodies({ density: 0.4, friction: 0.7, release: { hit: "ball" }, supports: true, fixedBelow: 1.2 }),
    },
    burst: [{ frame: 13, position: [0.9, 2.4, 0], strength: 6, radius: 4 }],
  }),
});

const smudge = svgTexture(
  `<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128"><radialGradient id="g"><stop offset="0" stop-color="#1c1917" stop-opacity="0.7"/><stop offset="1" stop-color="#1c1917" stop-opacity="0"/></radialGradient><rect width="128" height="128" fill="url(#g)"/></svg>`,
  128,
  128,
);

function Dust(props: { hit: BakeEvent; seed: number }) {
  const frame = useCurrentFrame();
  const random = createRandom(props.seed);
  const reach = 0.5 + Math.min(props.hit.strength, 20) * 0.12;
  const grains = Array.from({ length: DUST }, (): Vec3 => [
    (random.next() * 2 - 1) * reach,
    random.next() * reach,
    (random.next() * 2 - 1) * reach,
  ]);
  const age = () => (frame() - props.hit.frame) / FPS;
  const cloud = (): Vec3[] =>
    grains.map((velocity) => {
      const [x, y, z] = ballistic(age(), { from: props.hit.position, velocity, gravity: 0.6, drag: 1.8 });
      const drift = curlNoise3D(x, y, z, props.seed);
      return [x + drift.x * age() * 0.1, Math.max(0.03, y + drift.y * age() * 0.1), z + drift.z * age() * 0.1];
    });
  const shown = () => age() >= 0 && age() < 1.5;
  return (
    <Points3D
      positions={shown() ? cloud() : null}
      color={INSIDE}
      size={0.07}
      opacity={shown() ? 0.55 * (1 - age() / 1.5) : 0}
    />
  );
}

const tremble = shake({ seed: 7, amp: 0.05, freq: 0.6 });

function House() {
  const world = useBake("crash");
  const frame = useCurrentFrame();
  const hits = world.events({ kind: "hit" });
  const strong = hits.filter((hit) => hit.strength > 4).slice(0, 16);
  const landed = hits.filter((hit) => hit.b === null && hit.a !== "ball[0]").slice(0, MARKS);
  const [first] = world.events({ kind: "release" });
  const since = (hit: BakeEvent) => frame() - hit.frame;
  const jolt = () => strong.reduce((sum, hit) => sum + (since(hit) >= 0 ? Math.exp(-since(hit) / 5) : 0), 0);
  const camera = () => {
    const { x, y } = tremble(frame());
    const by = Math.min(jolt(), 4);
    return { position: [6.5 + x * by, 4.2 + y * by, 13] as Vec3, target: [0, 2.3, 0] as Vec3, fov: 40 };
  };
  const flash = () => (first !== undefined && since(first) >= 0 ? 60 * Math.exp(-since(first) / 3) : 0);
  const marks = () =>
    landed
      .filter((hit) => since(hit) >= 0)
      .map(({ position: [x, , z] }) => ({ map: smudge, position: [x, -z, 0] as Vec3, size: [1.8, 1.8, 0.4] as Vec3 }));
  return (
    <AbsoluteFill style={{ backgroundColor: "#cbd5e1" }}>
      <Scene3D width={1280} height={720} camera={camera()} environment="studio" shadows>
        <Light type="directional" position={[6, 10, 7]} intensity={1.8} />
        <Light type="point" position={first?.position ?? [0, 3, 3]} color="#ffd9a0" intensity={flash()} />
        <Mesh
          geometry="plane"
          args={[80, 80]}
          rotation={[-90, 0, 0]}
          decals={marks()}
          material={{ color: "#9caf88", roughness: 0.95 }}
        />
        <Mesh geometry="sphere" instances={world.instances("ball", frame())} material={{ color: "#1f2937", roughness: 0.4 }} />
        <Pieces3D of={house} baked="crash" inside={{ color: INSIDE, roughness: 0.9 }} />
        {strong.map((hit, index) => (
          <Dust hit={hit} seed={index + 1} />
        ))}
      </Scene3D>
      {hits.map((hit) => (
        <Sequence from={hit.frame} durationInFrames={15}>
          <Audio src={sfx("impact")} volume={Math.min(1, hit.strength / 12)} />
        </Sequence>
      ))}
    </AbsoluteFill>
  );
}

mount(() => <Composition id="break" width={1280} height={720} fps={FPS} durationInFrames={100} component={House} bakes={crash} />);
