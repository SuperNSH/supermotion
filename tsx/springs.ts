import type { FieldSpec } from "./noise";
import type { AnimationLayer3D, Vec3 } from "./three";

export type BakedClip = Omit<AnimationLayer3D, "time" | "weight"> & {
  time?: number;
  weight?: number | [number, number][];
};

export type BakedModel = {
  clips?: BakedClip[];
  at?: { position?: Vec3; rotation?: Vec3; scale?: number };
  path?: { frame: number; position: Vec3; rotation?: Vec3 }[];
};

export type SpringChain = {
  from: string;
  to?: string;
  tail?: number;
  stiffness?: number;
  damping?: number;
  gravity?: number;
  radius?: number;
  drag?: number;
  limit?: number;
};

export type SpringCollider =
  | string
  | { node: string; radius?: number }
  | { position: Vec3; radius: number }
  | { from: Vec3; to: Vec3; radius: number }
  | { normal: Vec3; distance?: number };

export type SpringsOptions = BakedModel & {
  frames?: number;
  model: string;
  chains: Record<string, SpringChain>;
  colliders?: SpringCollider[];
  wind?: FieldSpec[];
};

export function springs(options: SpringsOptions): SpringsOptions & { kind: "springs" } {
  return { ...options, kind: "springs" };
}

function weightAt(weight: number | [number, number][], frame: number): number {
  if (typeof weight === "number") return weight;
  const later = weight.findIndex(([key]) => key > frame);
  const last = weight.length - 1;
  const from = weight[later === -1 ? last : Math.max(0, later - 1)];
  const to = weight[later === -1 ? last : later];
  if (from === undefined || to === undefined) throw new Error("playClips: a list of weights needs a [frame, weight]");
  const span = to[0] - from[0];
  return span > 0 ? from[1] + ((to[1] - from[1]) * (frame - from[0])) / span : from[1];
}

export function playClips(clips: BakedClip[], frame: number, fps: number): AnimationLayer3D[] {
  return clips.map(({ time = 0, weight = 1, ...clip }) => ({
    ...clip,
    time: time + frame / fps,
    weight: weightAt(weight, frame),
  }));
}
