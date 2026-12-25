import type { Vec3 } from "./three";

export type PhysicsShape =
  | { shape: "box"; size: Vec3 }
  | { shape: "sphere"; radius: number }
  | { shape: "capsule" | "cylinder" | "cone"; radius: number; height: number }
  | { shape: "hull"; points: Vec3[] };

export type PhysicsBodies = PhysicsShape & {
  type?: "dynamic" | "fixed";
  positions: Vec3 | Vec3[];
  rotations?: Vec3 | Vec3[];
  velocity?: Vec3 | Vec3[];
  spin?: Vec3 | Vec3[];
  density?: number;
  friction?: number;
  restitution?: number;
  start?: number | number[];
  ccd?: boolean;
};

export type PhysicsEvents = { minStrength?: number; limit?: number; cooldownFrames?: number };

export type PhysicsOptions = {
  gravity?: Vec3;
  stepsPerSecond?: number;
  ground?: boolean;
  events?: PhysicsEvents;
  bodies: Record<string, PhysicsBodies>;
};

export function physics(options: PhysicsOptions): PhysicsOptions & { kind: "physics" } {
  return { ...options, kind: "physics" };
}
