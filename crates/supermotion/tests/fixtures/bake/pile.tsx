import { AbsoluteFill, Composition, Light, Mesh, physics, Scene3D, useBake, useCurrentFrame, type Vec3 } from "supermotion";
import { mount } from "nsh";

const blocks: Vec3[] = Array.from({ length: 500 }, (_, item) => [
  (item % 10) * 0.45 - 2 + ((item * 7) % 13) * 0.01,
  0.3 + Math.floor(item / 50) * 0.5,
  (Math.floor(item / 10) % 5) * 0.45 - 1 + ((item * 5) % 13) * 0.01,
]);

function Pile() {
  const pile = useBake("pile");
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#101018" }}>
      <Scene3D width={320} height={180} camera={{ position: [0, 4, 9], target: [0, 1, 0] }} environment="none">
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh geometry="box" instances={pile.instances("blocks", frame())} />
        <Mesh geometry="sphere" instances={pile.instances("ball", frame())} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="pile"
    width={320}
    height={180}
    fps={30}
    durationInFrames={60}
    component={Pile}
    bakes={() => ({
      pile: physics({
        ground: true,
        bodies: {
          blocks: { shape: "box", size: [0.4, 0.4, 0.4], positions: blocks, restitution: 0.1 },
          ball: { shape: "sphere", radius: 0.6, positions: [-6, 1, 0], velocity: [14, 0, 0], start: 15 },
        },
      }),
    })}
  />
));
