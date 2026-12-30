import {
  AbsoluteFill,
  Composition,
  Light,
  Mesh,
  physics,
  playClips,
  rig,
  Scene3D,
  springs,
  useCurrentFrame,
  type BakedClip,
} from "supermotion";
import { mount } from "nsh";

const FPS = 30;
const clips: BakedClip[] = [{ clip: "Wave" }];

function Stage(props: { baked?: string }) {
  const frame = useCurrentFrame();
  const nodes = props.baked === undefined ? undefined : { baked: props.baked };
  return (
    <AbsoluteFill style={{ backgroundColor: "#101018" }}>
      <Scene3D width={240} height={180} camera={{ position: [2.2, 1.4, 3.2], target: [0, 0.8, 0] }} environment="none">
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh src="puppet.gltf" animations={playClips(clips, frame(), FPS)} nodes={nodes} />
      </Scene3D>
    </AbsoluteFill>
  );
}

const size = { width: 240, height: 180, fps: FPS, durationInFrames: 45 };
const bakes = () => ({
  fall: physics({
    ground: true,
    bodies: {
      ...rig("puppet.gltf", { clips, prefix: "mia", release: { hit: "ball" } }),
      ball: { shape: "sphere", radius: 0.15, density: 60, positions: [0, 1.35, 2], velocity: [0, 1, -8] },
    },
    softRope: { lead: { from: [-0.3, 1.3, -0.2], to: [-0.3, 0.7, -0.2], attach: [{ point: "start", to: "mia.Spine2" }] } },
  }),
  hair: springs({
    model: "puppet.gltf",
    clips,
    chains: { tail: { from: "Hair_01", to: "Hair_04", stiffness: 0.35, damping: 0.5, gravity: 0.3, radius: 0.02 } },
    colliders: ["Head"],
    wind: [{ type: "wind", x: 3, y: 0 }],
  }),
});

mount(() => (
  <>
    <Composition id="fall" {...size} component={Stage} defaultProps={{ baked: "fall" }} bakes={bakes} />
    <Composition id="hair" {...size} component={Stage} defaultProps={{ baked: "hair" }} bakes={bakes} />
    <Composition id="clip" {...size} component={Stage} />
  </>
));
