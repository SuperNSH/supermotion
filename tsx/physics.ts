import type { FieldSpec } from "./noise";
import type { BakedModel } from "./springs";
import type { Vec3 } from "./three";

export type PhysicsPoint = Vec3 | [number, number];

export type PhysicsAngle = Vec3 | number;

export type PhysicsShape =
  | { shape: "box"; size: PhysicsPoint }
  | { shape: "sphere"; radius: number }
  | { shape: "capsule" | "cylinder" | "cone"; radius: number; height: number }
  | { shape: "hull"; points: PhysicsPoint[] }
  | { shape: { hull: string } };

export type PhysicsPathKey = { frame: number; position: PhysicsPoint; rotation?: PhysicsAngle };

export type PhysicsGoal = { anchor?: PhysicsPoint; path: { frame: number; position: PhysicsPoint }[] };

export type PhysicsRelease = { hit: string; minStrength?: number };

export type PhysicsBurst = {
  frame: number;
  position: PhysicsPoint;
  strength: number;
  radius: number;
  lineOfSight?: boolean;
};

export type PhysicsBodies = PhysicsShape & {
  density?: number;
  friction?: number;
  restitution?: number;
  start?: number | number[];
  ccd?: boolean;
  drag?: number;
  goal?: PhysicsGoal;
  neighbors?: string[];
} & (
    | {
        type?: "dynamic" | "fixed";
        release?: number | number[] | PhysicsRelease;
        supports?: boolean;
        positions: PhysicsPoint | PhysicsPoint[];
        rotations?: PhysicsAngle | PhysicsAngle[];
        velocity?: PhysicsPoint | PhysicsPoint[];
        spin?: PhysicsAngle | PhysicsAngle[];
      }
    | { type: "kinematic"; path: PhysicsPathKey[] }
  );

export type PhysicsRig = BakedModel & {
  rig: string;
  bones?: string[];
  thickness?: number;
  release?: number | { hit: string; minStrength?: number };
  rise?: { after: number; frames?: number };
  density?: number;
  friction?: number;
  restitution?: number;
  drag?: number;
  ccd?: boolean;
};

export type PhysicsRigOptions = Omit<PhysicsRig, "rig"> & { prefix: string };

type Ends = { a: string; b: string; anchorA?: PhysicsPoint; anchorB?: PhysicsPoint };

type Driven = { axis?: PhysicsPoint; limits?: [number, number]; motor?: { speed: number; maxForce?: number } };

export type PhysicsJoint = Ends &
  (
    | ({ type: "hinge" | "slider"; multibody?: boolean } & Driven)
    | { type: "ball" | "fixed"; multibody?: boolean }
    | { type: "rope"; length?: number }
    | { type: "spring"; length?: number; stiffness?: number; damping?: number }
  );

export type PhysicsEvents = { minStrength?: number; limit?: number; cooldownFrames?: number };

export type PhysicsAttachment<Point extends string> = { point: Point | number; to: string };

type Soft<Point extends string> = {
  density?: number;
  friction?: number;
  stiffness?: number;
  damping?: number;
  drag?: number;
  pins?: (Point | number)[];
  attach?: PhysicsAttachment<Point>[];
};

export type PhysicsClothPoint =
  | "top"
  | "bottom"
  | "left"
  | "right"
  | "topLeft"
  | "topRight"
  | "bottomLeft"
  | "bottomRight";

export type PhysicsCloth = Soft<PhysicsClothPoint> & {
  size: [number, number];
  position: Vec3;
  rotation?: Vec3;
  segments?: [number, number];
  thickness?: number;
  tearStrain?: number;
};

export type PhysicsRope = Soft<"start" | "end"> & { from: Vec3; to: Vec3; segments?: number; radius?: number };

export type PhysicsJelly = Soft<"top" | "bottom" | "left" | "right" | "front" | "back"> & {
  size: Vec3;
  position: Vec3;
  rotation?: Vec3;
  segments?: Vec3;
  thickness?: number;
};

export type PhysicsBalloon = Soft<"top" | "bottom"> & {
  radius: number;
  position: Vec3;
  segments?: number;
  thickness?: number;
  pressure?: number;
};

export type PhysicsVehicle = {
  chassis: string;
  wheels: { position: Vec3; radius: number }[];
  throttle: { frame: number; value: number }[];
};

export type PhysicsWater = {
  fill:
    | { box: Vec3; position: Vec3 }
    | { ball: number; position: Vec3 }
    | { cylinder: [radius: number, height: number]; position: Vec3 }
    | { spout: { at: Vec3; direction: Vec3; radius: number; speed: number; until: number } };
  drop?: number;
  thickness?: number;
  start?: number;
  settle?: number;
  smooth?: number;
};

export type PhysicsOptions = {
  frames?: number;
  gravity?: Vec3;
  stepsPerSecond?: number;
  ground?: boolean;
  walls?: false | { x?: [number, number]; y?: [number, number]; z?: [number, number] };
  wind?: FieldSpec[];
  plane?: { pixelsPerMetre: number };
  bodies?: Record<string, PhysicsBodies | PhysicsRig>;
  water?: Record<string, PhysicsWater>;
  cloth?: Record<string, PhysicsCloth>;
  softRope?: Record<string, PhysicsRope>;
  jelly?: Record<string, PhysicsJelly>;
  balloon?: Record<string, PhysicsBalloon>;
  joints?: PhysicsJoint[];
  events?: PhysicsEvents;
  vehicle?: PhysicsVehicle;
  burst?: PhysicsBurst[];
};

export function rig(src: string, options: PhysicsRigOptions): Record<string, PhysicsRig> {
  const { prefix, ...rest } = options;
  return { [prefix]: { ...rest, rig: src } };
}

export function physics(options: PhysicsOptions): PhysicsOptions & { kind: "physics" } {
  return { ...options, kind: "physics" };
}
