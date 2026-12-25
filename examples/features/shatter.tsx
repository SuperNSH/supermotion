import {
  AbsoluteFill,
  Composition,
  Extrude3D,
  Light,
  Mesh,
  physics,
  Scene3D,
  shatter,
  useBake,
  useCurrentFrame,
  type PhysicsBodies,
  type Vec3,
} from "supermotion";
import { mount, Text, View } from "nsh";

const PANE = { width: 5, height: 3, depth: 0.06, bottom: 0.8 };
const HIT = 13;
const IMPACT: [number, number] = [2.2, 1.3];

const pane = shatter({ width: PANE.width, height: PANE.height, pieces: 48, seed: "pane", impact: IMPACT });
const placed = (center: [number, number]): Vec3 => [center[0] - PANE.width / 2, PANE.bottom + PANE.height - center[1], 0];

const shards = Object.fromEntries(
  pane.map((piece, item): [string, PhysicsBodies] => [
    `shard${item}`,
    {
      shape: "hull",
      points: [0, PANE.depth].flatMap((z) => piece.outline.map(([x, y]): Vec3 => [x, y, z])),
      positions: placed(piece.center),
      release: HIT + Math.round(Math.hypot(piece.center[0] - IMPACT[0], piece.center[1] - IMPACT[1]) * 3),
      density: 2,
    },
  ]),
);

const target = placed(IMPACT);
const scene = physics({
  ground: true,
  bodies: {
    ...shards,
    ball: { shape: "sphere", radius: 0.3, density: 6, positions: [target[0], target[1], 5], velocity: [0, 2.5, -10] },
  },
});

function Pane() {
  const world = useBake("world");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1120" }}>
      <Scene3D width={1280} height={720} camera={{ position: [3, 2.6, 7], target: [0, 1.4, 0], fov: 42 }} environment="studio">
        <Light type="directional" position={[3, 6, 4]} intensity={1.4} />
        <Mesh geometry="plane" args={[60, 60]} rotation={[-90, 0, 0]} material={{ color: "#1e293b", roughness: 0.9 }} />
        {pane.map((piece, item) => (
          <Extrude3D
            contours={[piece.outline]}
            depth={PANE.depth}
            instances={world.instances(`shard${item}`, frame())}
            material={{ color: "#7dd3fc", roughness: 0.15, metalness: 0.2 }}
          />
        ))}
        <Mesh geometry="sphere" instances={world.instances("ball", frame())} material={{ color: "#f87171" }} />
      </Scene3D>
    </AbsoluteFill>
  );
}

const CARD = { width: 720, height: 400 };
const card = shatter({ ...CARD, pieces: 30, seed: 4, impact: [250, 160] });

function Face(props: { clipPath: string }) {
  return (
    <View
      style={{
        width: CARD.width,
        height: CARD.height,
        clipPath: props.clipPath,
        backgroundColor: "#f8fafc",
        alignItems: "center",
        justifyContent: "center",
      }}
    >
      <Text style={{ fontSize: 110, fontWeight: 800, color: "#0f172a" }}>SHATTER</Text>
    </View>
  );
}

function Card() {
  const frame = useCurrentFrame();
  const fallen = () => Math.max(0, frame() - HIT) / 30;
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1120" }}>
      <View style={{ position: "absolute", left: 280, top: 160, width: CARD.width, height: CARD.height }}>
        {frame() < HIT ? (
          <Face clipPath="none" />
        ) : (
          card.map((piece) => {
          const across = (piece.center[0] - 250) * 0.9;
          const down = (piece.center[1] - 160) * 0.9;
          return (
            <View
              style={{
                position: "absolute",
                left: 0,
                top: 0,
                width: CARD.width,
                height: CARD.height,
                transformOrigin: `${piece.center[0]}px ${piece.center[1]}px`,
                transform: `translate(${across * fallen()}px, ${down * fallen() + 900 * fallen() * fallen()}px) rotate(${across * fallen() * 0.3}deg)`,
              }}
            >
              <Face clipPath={piece.clipPath} />
            </View>
          );
          })
        )}
      </View>
    </AbsoluteFill>
  );
}

mount(() => (
  <>
    <Composition id="pane" width={1280} height={720} fps={30} durationInFrames={75} component={Pane} bakes={{ world: scene }} />
    <Composition id="card" width={1280} height={720} fps={30} durationInFrames={45} component={Card} />
  </>
));
