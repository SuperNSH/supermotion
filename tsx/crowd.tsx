import type { JSX } from "nsh";
import { useBake } from "./bake";
import { ConfigContext, FrameContext } from "./host";
import {
  Mesh,
  useModelInfo,
  type AnimationLayer3D,
  type ModelInfo3D,
  type PosedInstance3D,
  type ShadowFlags3D,
  type Vec3,
} from "./three";

export type CrowdPoint = [number, number] | Vec3;

export type CrowdPathKey = { frame: number; position: CrowdPoint };

export type CrowdObstacle =
  | CrowdPathKey[]
  | { path: CrowdPathKey[]; radius?: number }
  | { circle: CrowdPoint; radius: number };

export type CrowdEvent = {
  frame: number;
  at: CrowdPoint;
  react: string;
  speed?: number;
  radius?: number;
  delay?: number;
  seconds?: number;
  then?: "back" | "away";
};

export type CrowdOptions = {
  frames?: number;
  people: number;
  area: [CrowdPoint, CrowdPoint];
  speed?: number | [number, number];
  seed?: number;
  radius?: number;
  goals?: "wander" | CrowdPoint[] | CrowdPoint[][];
  avoid?: Record<string, CrowdObstacle>;
  events?: CrowdEvent[];
};

export function crowd(options: CrowdOptions): CrowdOptions & { kind: "crowd" } {
  return { ...options, kind: "crowd" };
}

export type CrowdClip = string | { clip: string; stride?: number };

export type CrowdClips = {
  walk: CrowdClip;
  run?: CrowdClip;
  idle?: CrowdClip;
  [reaction: string]: CrowdClip | undefined;
};

export type Crowd3DProps = ShadowFlags3D & {
  baked: string;
  cast: string[];
  clips: CrowdClips;
  scale?: number;
  runFrom?: number;
};

const RUN_FROM = 2.2;
const STILL_BELOW = 0.5;
const BLEND_STEPS = 4;
const IDLE_SPREAD = 0.618;

type Clip = ModelInfo3D["clips"][number];

function clipOf(src: string, info: ModelInfo3D, wanted: CrowdClip): Clip {
  const name = typeof wanted === "string" ? wanted : wanted.clip;
  const found = info.clips.find((clip) => clip.name === name);
  if (found !== undefined) return found;
  const names = info.clips.map((clip) => clip.name ?? "unnamed").join(", ");
  throw new Error(`Crowd3D: ${src} has no clip "${name}"; it has ${names === "" ? "none" : names}`);
}

function strideOf(src: string, clip: Clip, wanted: CrowdClip): number {
  const stride = (typeof wanted === "string" ? undefined : wanted.stride) ?? clip.stride;
  if (stride === null) {
    throw new Error(`Crowd3D: ${src} has no foot nodes to measure "${clip.name}" by; give { clip, stride } in meters per loop`);
  }
  if (!Number.isFinite(stride) || stride <= 0) throw new Error(`Crowd3D: stride must be above 0, got ${stride}`);
  return stride;
}

function stepped(share: number): number {
  return Math.round(Math.min(Math.max(share, 0), 1) * BLEND_STEPS) / BLEND_STEPS;
}

export function Crowd3D(props: Crowd3DProps): JSX.Element {
  const bake = useBake(props.baked);
  const poses = bake.useTrack("people");
  const motion = bake.useTrack("motion");
  const { frame } = FrameContext();
  const { fps } = ConfigContext();
  const scale = props.scale ?? 1;
  const { cast, clips } = props;
  if (cast.length === 0) throw new Error("Crowd3D: cast needs at least one model file");
  if (!Number.isFinite(scale) || scale <= 0) throw new Error(`Crowd3D: scale must be above 0, got ${scale}`);
  const infos = cast.map((src) => useModelInfo(src));
  const reactions = new Map<string, { at: number; clip: string }[]>();
  for (const event of bake.events()) {
    if (event.a === null) continue;
    const seen = reactions.get(event.a) ?? [];
    seen.push({ at: event.frame + event.sub, clip: event.kind });
    reactions.set(event.a, seen);
  }

  const layers = (src: string, info: ModelInfo3D, person: number, now: number, row: number[]): AnimationLayer3D[] => {
    const [walked, speed, pace, acting, started] = row;
    const wanted = clips.run !== undefined && pace >= (props.runFrom ?? RUN_FROM) ? clips.run : clips.walk;
    const gait = clipOf(src, info, wanted);
    const time = (walked / (strideOf(src, gait, wanted) * scale)) * gait.duration;
    const moving = clips.idle === undefined ? 1 : stepped(speed / STILL_BELOW);
    const out: AnimationLayer3D[] = [];
    if (moving > 0) out.push({ clip: gait.name ?? 0, time, weight: moving });
    if (moving < 1 && clips.idle !== undefined) {
      const idle = clipOf(src, info, clips.idle);
      out.push({ clip: idle.name ?? 0, time: now / fps + person * IDLE_SPREAD * idle.duration, weight: 1 - moving });
    }
    const share = stepped(acting);
    const reaction = reactions.get(`people[${person}]`)?.filter((event) => event.at <= now + 1e-3).at(-1);
    const played = reaction === undefined ? undefined : clips[reaction.clip];
    if (share === 0 || played === undefined) return out;
    for (const layer of out) layer.weight = (layer.weight ?? 1) * (1 - share);
    const clip = clipOf(src, info, played);
    out.push({ clip: clip.name ?? 0, time: Math.max(now - started, 0) / fps, loop: false, weight: share });
    return out.filter((layer) => layer.weight !== 0);
  };

  const people = (member: number) => (): PosedInstance3D[] => {
    const info = infos[member]();
    if (info.parts === 0) return [];
    const now = frame();
    const rows = motion(now);
    const copies: PosedInstance3D[] = [];
    poses(now).forEach((pose, person) => {
      const row = rows[person];
      if (person % cast.length !== member || pose === null || !row) return;
      copies.push({
        position: [pose[0], pose[1], pose[2]],
        rotation: [0, (Math.atan2(pose[4], pose[6]) * 360) / Math.PI, 0],
        scale,
        animations: layers(cast[member], info, person, now, row),
      });
    });
    return copies;
  };

  return (
    <>
      {cast.map((src, member) => (
        <Mesh
          src={src}
          instances={people(member)}
          castShadow={props.castShadow}
          receiveShadow={props.receiveShadow}
        />
      ))}
    </>
  );
}
