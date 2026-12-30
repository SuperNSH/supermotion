import {
  AbsoluteFill,
  cameraPath3D,
  carry,
  Composition,
  Easing,
  Effects,
  faceRig,
  Freeze,
  Fx,
  Group3D,
  GroupLook3D,
  hitStop,
  Ink3D,
  interpolate,
  Light,
  Mesh,
  Portal3D,
  RegionLook3D,
  Scene3D,
  shake3,
  spring,
  Trail3D,
  useCurrentFrame,
  useVideoConfig,
  visemes,
  type CaptionWord,
  type FaceLook3D,
  type FaceMood3D,
  type Material3D,
  type PortalDoor3D,
  type PortalEnd3D,
  type Shot3D,
  type Vec3,
} from "supermotion";
import { mount } from "nsh";

const SIZE = { width: 1280, height: 720 };
const SKY = "#8fd0ee";
const SAND = "#d9c7a6";
const INK = "#14101a";

type Outfit = { skin: string; hair: string; sleeve: string; cuff: string; top: string; legs: string; shoes: string; accent: string };

const MIA: Outfit = { skin: "#c98a62", hair: "#17120f", sleeve: "#ddd8cf", cuff: "#e8b25c", top: "#dc6548", legs: "#c9523c", shoes: "#f3ead8", accent: "#e2574c" };
const DEX: Outfit = { skin: "#f0c8a4", hair: "#38bcd0", sleeve: "#1d2c5c", cuff: "#f2f4f8", top: "#24386f", legs: "#3f6aa0", shoes: "#e9eef5", accent: "#38bcd0" };
const BEA: Outfit = { skin: "#e9b894", hair: "#6d3f28", sleeve: "#9a72cc", cuff: "#8259b8", top: "#a57fd6", legs: "#33507f", shoes: "#f4f4f6", accent: "#7a452b" };

type PersonProps = {
  outfit: Outfit;
  position?: Vec3;
  rotation?: Vec3;
  objectId?: number;
  stride?: number;
  seed?: number;
  mood?: FaceMood3D | Partial<Record<FaceMood3D, number>>;
  look?: FaceLook3D;
  cues?: ReturnType<typeof visemes>;
  clipPlane?: Material3D["clipPlane"];
};

function Person(props: PersonProps) {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const matte = (color: string): Material3D => ({ color, roughness: 0.85, clipPlane: props.clipPlane ?? null });
  const swing = (side: number) => side * 32 * Math.sin((props.stride ?? 0) * Math.PI * 2);
  const face = (): Material3D => {
    const { map } = faceRig({
      part: "face",
      frame: frame(),
      fps,
      cues: props.cues,
      look: props.look,
      mood: props.mood,
      seed: props.seed ?? 1,
      skin: props.outfit.skin,
      brow: props.outfit.hair,
    }).face;
    return { ...matte("#ffffff"), map: typeof map === "object" && map !== null ? { ...map, flipY: true } : map };
  };
  return (
    <Group3D position={props.position ?? [0, 0, 0]} rotation={props.rotation ?? [0, 0, 0]} objectId={props.objectId}>
      {[-1, 1].map((side) => (
        <>
          <Group3D position={[side * 0.34, 1.45, 0]} rotation={[swing(side), 0, 0]}>
            <Mesh geometry="roundedBox" args={[0.62, 1.3, 0.62, 0.05]} position={[0, -0.6, 0]} material={matte(props.outfit.legs)} />
            <Mesh geometry="roundedBox" args={[0.64, 0.3, 0.74, 0.08]} position={[0, -1.3, 0.05]} material={matte(props.outfit.shoes)} />
          </Group3D>
          <Group3D position={[side * 1.02, 2.72, 0]} rotation={[-swing(side), 0, side * 7]}>
            <Mesh geometry="roundedBox" args={[0.56, 1.5, 0.58, 0.07]} position={[0, -0.6, 0]} material={matte(props.outfit.sleeve)} />
            {[-0.25, -0.62, -0.99].map((y) => (
              <Mesh geometry="roundedBox" args={[0.58, 0.13, 0.6, 0.03]} position={[0, y, 0]} material={matte(props.outfit.cuff)} />
            ))}
          </Group3D>
        </>
      ))}
      <Mesh geometry="roundedBox" args={[1.42, 1.5, 0.72, 0.08]} position={[0, 2.12, 0]} material={matte(props.outfit.top)} />
      <Mesh geometry="roundedBox" args={[0.5, 0.34, 0.06, 0.02]} position={[0, 2.2, 0.38]} material={matte(props.outfit.accent)} />
      <Mesh geometry="roundedBox" args={[1.24, 1.16, 1.08, 0.12]} position={[0, 3.46, 0]} material={matte(props.outfit.skin)} />
      <Mesh geometry="plane" args={[1, 1]} position={[0, 3.42, 0.545]} material={face()} />
      <Mesh geometry="roundedBox" args={[1.4, 0.42, 1.24, 0.14]} position={[0, 4.04, -0.04]} material={matte(props.outfit.hair)} />
      <Mesh geometry="roundedBox" args={[1.4, 1.2, 0.5, 0.14]} position={[0, 3.55, -0.42]} material={matte(props.outfit.hair)} />
      <Mesh geometry="roundedBox" args={[0.44, 0.24, 0.2, 0.05]} position={[0.36, 4.3, 0.12]} rotation={[0, 0, 18]} material={matte(props.outfit.accent)} />
    </Group3D>
  );
}

function Daylight() {
  return (
    <>
      <Light type="hemisphere" intensity={1.2} />
      <Light type="directional" position={[5, 12, 9]} intensity={3} castShadow />
      <Mesh geometry="plane" args={[80, 80]} rotation={[-90, 0, 0]} material={{ color: SAND, roughness: 0.95 }} />
    </>
  );
}

function Trio() {
  return (
    <>
      <Daylight />
      <Person outfit={DEX} position={[-3.1, 0, -1.2]} seed={2} mood="happy" />
      <Person outfit={BEA} position={[3.1, 0, -1.2]} seed={3} mood="wow" />
      <Person outfit={MIA} position={[0, 0, 1]} seed={5} mood="happy" objectId={1} />
    </>
  );
}

const TRIO_SHOT: Shot3D = { ...SIZE, camera: { position: [0, 3.2, 13.5], target: [0, 2.25, 0], fov: 30 }, shadows: true, background: SKY };

function OneInColor() {
  return (
    <GroupLook3D scene={TRIO_SHOT} ids={[1]} rest={[Fx.saturate(0), Fx.posterize(3)]}>
      <Trio />
    </GroupLook3D>
  );
}

function FrozenCircle() {
  const frame = useCurrentFrame();
  const radius = () => 3.4 * spring({ frame: frame() - 6, fps: 30, config: { damping: 16, stiffness: 90 } });
  return (
    <RegionLook3D
      scene={TRIO_SHOT}
      region={{ kind: "disc", position: [0.8, 2.7, 0], radius: radius() }}
      look={[Fx.saturate(0), Fx.tint({ color: "#6fa0ff", amount: 0.5 })]}
    >
      <Trio />
    </RegionLook3D>
  );
}

function InkLines() {
  return (
    <Ink3D scene={TRIO_SHOT} width={2.2} color={INK} wobble={0.4} boil={8} seed={4}>
      <Trio />
    </Ink3D>
  );
}

const DOOR: PortalDoor3D = { a: { at: [-2.9, 0, 0], yaw: 25 }, b: { at: [3.3, 0, -1], yaw: -30 }, size: [2.6, 4.6] };
const DOOR_SHOT: Shot3D = { ...SIZE, camera: { position: [0, 3.4, 15], target: [0, 2.4, 0], fov: 34 }, shadows: true, background: SKY };
const POST = 0.3;

function DoorFrame(props: { end: PortalEnd3D; color: string }) {
  const [width, height] = DOOR.size;
  return (
    <Group3D position={props.end.at} rotation={[0, props.end.yaw, 0]}>
      {[-1, 1].map((side) => (
        <Mesh geometry="box" args={[POST, height + POST, 0.4]} position={[(side * (width + POST)) / 2, (height + POST) / 2, 0]} material={{ color: props.color }} />
      ))}
      <Mesh geometry="box" args={[width + POST * 2, POST, 0.4]} position={[0, height + POST / 2, 0]} material={{ color: props.color }} />
    </Group3D>
  );
}

function Rooms() {
  const frame = useCurrentFrame();
  const stepped = () => interpolate(frame(), [0, 90], [1.9, -1.9]);
  const walk = () => {
    const turn = (DOOR.a.yaw * Math.PI) / 180;
    const position: Vec3 = [DOOR.a.at[0] + Math.sin(turn) * stepped(), 0, DOOR.a.at[2] + Math.cos(turn) * stepped()];
    return carry({ position, rotation: [0, DOOR.a.yaw + 180, 0] }, DOOR);
  };
  return (
    <>
      <Daylight />
      <Mesh geometry="box" args={[60, 12, 0.5]} position={[0, 6, -9]} material={{ color: "#6fb7c9" }} />
      <Mesh geometry="sphere" args={[1.6]} position={[-6, 1.6, 9]} material={{ color: "#e2574c", roughness: 0.5 }} />
      <Mesh geometry="box" args={[2, 2, 2]} position={[4.6, 1, 7]} rotation={[0, 30, 0]} material={{ color: "#f0b93a" }} />
      <Person outfit={BEA} position={[0.4, 0, -5]} seed={3} mood="wow" look={{ from: [0.4, 3.4, -5], to: walk().here.position }} />
      <Person outfit={MIA} {...walk().here} stride={frame() / 24} seed={5} />
      <Person outfit={MIA} {...walk().there} stride={frame() / 24} seed={5} />
      <DoorFrame end={DOOR.a} color="#ff8a2a" />
      <DoorFrame end={DOOR.b} color="#2a8aff" />
    </>
  );
}

function TwoDoors() {
  return (
    <Portal3D scene={DOOR_SHOT} doors={[DOOR]} depth={2}>
      <Rooms />
    </Portal3D>
  );
}

const LINE: CaptionWord[] = [
  { text: "what", startMs: 200, endMs: 460 },
  { text: "a", startMs: 460, endMs: 540 },
  { text: "big", startMs: 540, endMs: 820 },
  { text: "octopus", startMs: 820, endMs: 1600 },
  { text: "it", startMs: 2100, endMs: 2260 },
  { text: "waved", startMs: 2260, endMs: 2700 },
  { text: "back", startMs: 2700, endMs: 3050 },
];
const LINE_CUES = visemes(LINE);

function TalkingFace() {
  const frame = useCurrentFrame();
  const joy = () => interpolate(frame(), [58, 68], [0, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  const fly = (): Vec3 => [2.2 * Math.sin(frame() / 20), 3.6 + 0.5 * Math.sin(frame() / 13), 3];
  const camera = { position: [0, 3.6, 6.2] as Vec3, target: [0, 3.15, 0] as Vec3, fov: 30 };
  return (
    <Scene3D {...SIZE} camera={camera} shadows background="#7ac0e0">
      <Light type="hemisphere" intensity={1.1} />
      <Light type="directional" position={[3, 6, 7]} intensity={2.4} castShadow />
      <Person outfit={MIA} cues={LINE_CUES} mood={{ wow: 1 - joy(), happy: joy() }} look={{ from: [0, 3.4, 0], to: fly() }} seed={3} />
      <Mesh geometry="sphere" args={[0.07]} position={fly()} material={{ color: "#fde047", emissive: "#fde047" }} />
    </Scene3D>
  );
}

const STRIKES = [
  { frame: 16, strength: 0.8 },
  { frame: 44, strength: 1 },
];
const HOLD = 4;
const INKED_FRAMES = 2;
const FELT = STRIKES.map((strike, index) => ({ ...strike, frame: strike.frame + index * HOLD }));
const RUSH = shake3({ seed: 7, amp: 0.55, freq: 0.7, roll: 4, hits: FELT });
const FLIGHT = cameraPath3D([
  { frame: 0, position: [-6, 2.2, 10], target: [0, 2, 0], fov: 38 },
  { frame: 30, position: [0, 3, 9], target: [0, 1.9, 0], fov: 34, easing: Easing.inOut(Easing.quad) },
  { frame: 90, position: [6.5, 4.4, 9], target: [0, 1.6, 0], fov: 38 },
]);
const SWING_KEYS = [0, 11, 19, 38, 48, 90];
const SWING_ANGLES = [-60, -78, 74, 96, -58, -62];

function bladePoint(reach: number): (frame: number) => Vec3 {
  return (frame) => {
    const angle = (interpolate(frame, SWING_KEYS, SWING_ANGLES, { easing: Easing.inOut(Easing.cubic) }) * Math.PI) / 180;
    return [Math.sin(angle) * reach, 2 + Math.cos(angle) * reach * 0.55, 1.1 + Math.cos(angle) * reach * 0.75];
  };
}

const BLADE_BASE = bladePoint(1);
const BLADE_TIP = bladePoint(3);

function Blade() {
  const frame = useCurrentFrame();
  const along = () => Array.from({ length: 13 }, (_, index) => bladePoint(1 + (index / 12) * 2)(frame()));
  return (
    <>
      {Array.from({ length: 13 }, (_, index) => (
        <Mesh geometry="sphere" args={[0.09 * (1 - (index / 12) * 0.6)]} position={along()[index]} material={{ color: "#f8fafc", metalness: 0.4, roughness: 0.2 }} />
      ))}
      <Trail3D base={BLADE_BASE} tip={BLADE_TIP} frames={9} fade={1.4} color="#7dd3fc" />
    </>
  );
}

function Crate() {
  const frame = useCurrentFrame();
  const jolt = () => STRIKES.reduce((sum, { frame: at, strength }) => sum + (frame() < at ? 0 : strength * Math.exp((at - frame()) / 7) * Math.cos((frame() - at) * 0.9)), 0);
  return <Mesh geometry="roundedBox" args={[1.7, 1.7, 1.7, 0.08]} position={[0, 0.85, 0]} rotation={[jolt() * -9, 20 + jolt() * 12, jolt() * 6]} material={{ color: "#e8a13a", roughness: 0.7 }} />;
}

function Fight() {
  return (
    <>
      <Light type="hemisphere" intensity={0.7} />
      <Light type="directional" position={[4, 9, 6]} intensity={2.8} castShadow />
      <Mesh geometry="plane" args={[80, 80]} rotation={[-90, 0, 0]} material={{ color: "#33415f", roughness: 0.9 }} />
      <Crate />
      <Blade />
    </>
  );
}

function isInked(frame: number): boolean {
  return FELT.some((hit) => frame >= hit.frame && frame < hit.frame + INKED_FRAMES);
}

function Impact() {
  const frame = useCurrentFrame();
  const shot: Shot3D = { ...SIZE, camera: () => RUSH(frame(), FLIGHT(frame())), shadows: true, background: "#182033" };
  return (
    <Freeze frame={hitStop(frame(), STRIKES, HOLD)}>
      {() =>
        isInked(frame()) ? (
          <Effects chain={[Fx.saturate(0), Fx.posterize(2)]}>
            <Ink3D scene={shot} width={4}>
              <Fight />
            </Ink3D>
          </Effects>
        ) : (
          <Scene3D {...shot}>
            <Fight />
          </Scene3D>
        )
      }
    </Freeze>
  );
}

const SHOWN = { ...SIZE, fps: 30 };

mount(() => (
  <>
    <Composition id="one-in-color" {...SHOWN} durationInFrames={60} component={OneInColor} />
    <Composition id="frozen-circle" {...SHOWN} durationInFrames={60} component={FrozenCircle} />
    <Composition id="ink-lines" {...SHOWN} durationInFrames={60} component={InkLines} />
    <Composition id="two-doors" {...SHOWN} durationInFrames={90} component={TwoDoors} />
    <Composition id="talking-face" {...SHOWN} durationInFrames={100} component={TalkingFace} />
    <Composition id="impact" {...SHOWN} durationInFrames={90} component={Impact} />
  </>
));
