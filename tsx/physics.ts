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

export type PhysicsBodies = PhysicsShape & {
  density?: number;
  friction?: number;
  restitution?: number;
  start?: number | number[];
  ccd?: boolean;
  goal?: PhysicsGoal;
} & (
    | {
        type?: "dynamic" | "fixed";
        release?: number | number[];
        positions: PhysicsPoint | PhysicsPoint[];
        rotations?: PhysicsAngle | PhysicsAngle[];
        velocity?: PhysicsPoint | PhysicsPoint[];
        spin?: PhysicsAngle | PhysicsAngle[];
      }
    | { type: "kinematic"; path: PhysicsPathKey[] }
  );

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

export type PhysicsVehicle = {
  chassis: string;
  wheels: { position: Vec3; radius: number }[];
  throttle: { frame: number; value: number }[];
};

export type PhysicsOptions = {
  gravity?: Vec3;
  stepsPerSecond?: number;
  ground?: boolean;
  walls?: false | { x?: [number, number]; y?: [number, number]; z?: [number, number] };
  plane?: { pixelsPerMetre: number };
  bodies: Record<string, PhysicsBodies>;
  joints?: PhysicsJoint[];
  events?: PhysicsEvents;
  vehicle?: PhysicsVehicle;
};

export function physics(options: PhysicsOptions): PhysicsOptions & { kind: "physics" } {
  return { ...options, kind: "physics" };
}
