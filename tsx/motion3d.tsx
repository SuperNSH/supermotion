import { FrameContext } from "./host";
import { noise } from "./math";
import { finite, point, type ShotChildren3D, viewOf, within } from "./shot3d";
import { type Camera3D, catmullRom3, CustomMesh3D, type Material3D, Scene3D, type Vec3 } from "./three";

export type ShakeHit3D = { frame: number; strength: number };

export type Shake3DOptions = {
  seed: number;
  amp: number;
  freq?: number;
  roll?: number;
  hits?: readonly ShakeHit3D[];
  fade?: number;
};

export type Shake3DProps = ShotChildren3D & Shake3DOptions;

export type CameraKey3D = {
  frame: number;
  position: Vec3;
  target: Vec3;
  fov?: number;
  easing?: (progress: number) => number;
};

export type Trail3DProps = {
  base: (frame: number) => Vec3;
  tip: (frame: number) => Vec3;
  frames?: number;
  fade?: number;
  color?: string;
  material?: Material3D;
};

const TARGET_SHARE = 0.4;
const PATH_SEGMENTS = 32;
const TRAIL_STEPS_PER_FRAME = 4;
const MAX_TRAIL_FRAMES = 120;

function scaled(a: Vec3, amount: number): Vec3 {
  return [a[0] * amount, a[1] * amount, a[2] * amount];
}

function added(a: Vec3, b: Vec3): Vec3 {
  return [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
}

function mixed(a: Vec3, b: Vec3, amount: number): Vec3 {
  return [a[0] + (b[0] - a[0]) * amount, a[1] + (b[1] - a[1]) * amount, a[2] + (b[2] - a[2]) * amount];
}

function crossed(a: Vec3, b: Vec3): Vec3 {
  return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
}

function rolledUp({ position, target, up = [0, 1, 0] }: Camera3D, degrees: number): Vec3 {
  const ahead = added(target, scaled(position, -1));
  const axis = scaled(ahead, 1 / Math.max(Math.hypot(...ahead), 1e-9));
  const angle = (degrees * Math.PI) / 180;
  const along = axis[0] * up[0] + axis[1] * up[1] + axis[2] * up[2];
  const turned = added(scaled(up, Math.cos(angle)), scaled(crossed(axis, up), Math.sin(angle)));
  return added(turned, scaled(axis, along * (1 - Math.cos(angle))));
}

export function shake3(options: Shake3DOptions): (frame: number, camera: Camera3D) => Camera3D {
  const component = "shake3";
  const { seed, hits } = options;
  if (!Number.isInteger(seed)) throw new Error(`${component}: seed must be a whole number, got ${seed}`);
  const amp = within(component, "amp", options.amp, 0);
  const freq = within(component, "freq", options.freq ?? 0.5, 1e-6);
  const roll = within(component, "roll", options.roll ?? 1, 0, 180);
  const fade = within(component, "fade", options.fade ?? 20, 1e-6);
  hits?.forEach((hit, index) => {
    finite(component, `hits[${index}].frame`, hit.frame);
    within(component, `hits[${index}].strength`, hit.strength, 0);
  });
  const strengthAt = (frame: number): number => {
    if (hits === undefined) return 1;
    const left = hits.reduce((sum, hit) => {
      const since = frame - hit.frame;
      return since < 0 || since >= fade ? sum : sum + hit.strength * (1 - since / fade);
    }, 0);
    return Math.min(1, left) ** 2;
  };
  return (frame, camera) => {
    const at = finite(component, "frame", frame) * freq;
    const strength = strengthAt(frame);
    if (strength === 0) return camera;
    const channel = (index: number) => noise(at, seed + index * 101) * strength;
    const push: Vec3 = [channel(0) * amp, channel(1) * amp, channel(2) * amp];
    const aim: Vec3 = [channel(3) * amp * TARGET_SHARE, channel(4) * amp * TARGET_SHARE, channel(5) * amp * TARGET_SHARE];
    const moved = { ...camera, position: added(camera.position, push), target: added(camera.target, aim) };
    return { ...moved, up: rolledUp(moved, channel(6) * roll) };
  };
}

export function Shake3D(props: Shake3DProps) {
  const frame = FrameContext().frame;
  const camera = () => {
    const { seed, amp, freq, roll, hits, fade } = props;
    return shake3({ seed, amp, freq, roll, hits, fade })(frame(), viewOf("Shake3D", props.scene).camera);
  };
  return (
    <Scene3D {...props.scene} camera={camera()}>
      {props.children}
    </Scene3D>
  );
}

export function cameraPath3D(keys: readonly CameraKey3D[]): (frame: number) => Camera3D {
  const component = "cameraPath3D";
  if (keys.length === 0) throw new Error(`${component}: needs at least one key`);
  const fovs: (number | undefined)[] = [];
  keys.forEach((key, index) => {
    finite(component, `keys[${index}].frame`, key.frame);
    if (index > 0 && !(key.frame > keys[index - 1].frame)) {
      throw new Error(`${component}: key ${index} at frame ${key.frame} must come after frame ${keys[index - 1].frame}`);
    }
    point(component, `keys[${index}].position`, key.position);
    point(component, `keys[${index}].target`, key.target);
    fovs.push(key.fov === undefined ? fovs[index - 1] : within(component, `keys[${index}].fov`, key.fov, 1e-3, 179));
  });
  const curve = (points: Vec3[]) => (points.length === 1 ? points : catmullRom3(points, { segments: PATH_SEGMENTS }));
  const positions = curve(keys.map((key) => key.position));
  const targets = curve(keys.map((key) => key.target));
  const last = keys.length - 1;
  const firstFov = fovs.find((fov) => fov !== undefined);
  const fovAt = (index: number) => fovs[index] ?? firstFov;
  const along = (points: Vec3[], at: number): Vec3 => {
    const start = Math.min(Math.max(Math.floor(at), 0), points.length - 1);
    const end = Math.min(start + 1, points.length - 1);
    return mixed(points[start], points[end], at - start);
  };
  return (frame) => {
    finite(component, "frame", frame);
    const held = Math.min(Math.max(frame, keys[0].frame), keys[last].frame);
    let index = 0;
    while (index < last - 1 && held >= keys[index + 1].frame) index++;
    const next = Math.min(index + 1, last);
    const linear = next === index ? 0 : (held - keys[index].frame) / (keys[next].frame - keys[index].frame);
    const progress = keys[index].easing?.(linear) ?? linear;
    const at = Math.min(Math.max(index + progress, 0), last) * PATH_SEGMENTS;
    const [from, to] = [fovAt(index), fovAt(next)];
    return {
      position: along(positions, at),
      target: along(targets, at),
      ...(from === undefined || to === undefined ? {} : { fov: from + (to - from) * progress }),
    };
  };
}

export function hitStop(frame: number, hits: readonly (number | { frame: number })[], hold: number): number {
  const component = "hitStop";
  finite(component, "frame", frame);
  within(component, "hold", hold, 0);
  const at = hits.map((hit, index) => finite(component, `hits[${index}]`, typeof hit === "number" ? hit : hit.frame));
  const moments = [...new Set(at)].sort((a, b) => a - b);
  const waited = moments.reduce((sum, hit, index) => sum + Math.min(Math.max(frame - hit - index * hold, 0), hold), 0);
  return frame - waited;
}

export function Trail3D(props: Trail3DProps) {
  const component = "Trail3D";
  const frame = FrameContext().frame;
  const steps = () => Math.max(1, Math.ceil(within(component, "frames", props.frames ?? 8, 1, MAX_TRAIL_FRAMES) * TRAIL_STEPS_PER_FRAME));
  const samples = () => Array.from({ length: steps() + 1 }, (_, index) => index);
  const positions = (): Vec3[] =>
    samples().flatMap((index) => {
      const at = Math.max(0, frame() - (index * (props.frames ?? 8)) / steps());
      return [point(component, "base", props.base(at)), point(component, "tip", props.tip(at))];
    });
  const indices = () => samples().slice(1).flatMap((index) => [2 * index - 2, 2 * index - 1, 2 * index, 2 * index - 1, 2 * index + 1, 2 * index]);
  const colors = () => {
    const fade = within(component, "fade", props.fade ?? 1.5, 0);
    return samples().flatMap((index): [number, number, number, number][] => {
      const alpha = (1 - index / steps()) ** fade;
      return [
        [1, 1, 1, alpha],
        [1, 1, 1, alpha],
      ];
    });
  };
  const material = (): Material3D => ({
    color: props.color ?? "#ffffff",
    unlit: true,
    doubleSided: true,
    alphaMode: "blend",
    depthWrite: false,
    ...props.material,
  });
  return <CustomMesh3D positions={positions()} indices={indices()} colors={colors()} material={material()} castShadow={false} receiveShadow={false} />;
}
