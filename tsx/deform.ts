import type { Vec3 } from "./three";

export type Bend3D = { kind: "bend"; at: Vec3; along: Vec3; toward: Vec3; angle: number; length: number };
export type Dent3D = { kind: "dent"; at: Vec3; radius: number; push: Vec3 };
export type Squash3D = { kind: "squash"; at: Vec3; axis: Vec3; amount: number };
export type Smear3D = {
  kind: "smear";
  at: Vec3;
  along: Vec3;
  amount: number;
  ragged?: { width: number; seed?: number };
};
export type Wave3D = { kind: "wave"; at: Vec3; radius: number; width: number; height: number };
export type Twist3D = { kind: "twist"; at: Vec3; axis: Vec3; perUnit: number };
export type Lattice3D = { kind: "lattice"; box: [low: Vec3, high: Vec3]; points: Vec3[][][] };
export type Cage3D = { baked: string; of: string; at?: number; box?: [low: Vec3, high: Vec3] };

export type DeformStep3D = Bend3D | Dent3D | Squash3D | Smear3D | Wave3D | Twist3D | Lattice3D | Cage3D;
export type Deform3D = DeformStep3D | DeformStep3D[];

export function bend(options: Omit<Bend3D, "kind">): Bend3D {
  return { kind: "bend", ...options };
}

export function dent(options: Omit<Dent3D, "kind">): Dent3D {
  return { kind: "dent", ...options };
}

export function squash(options: Omit<Squash3D, "kind">): Squash3D {
  return { kind: "squash", ...options };
}

export function smear(options: Omit<Smear3D, "kind">): Smear3D {
  return { kind: "smear", ...options };
}

export function wave(options: Omit<Wave3D, "kind">): Wave3D {
  return { kind: "wave", ...options };
}

export function twist(options: Omit<Twist3D, "kind">): Twist3D {
  return { kind: "twist", ...options };
}

export function lattice(options: Omit<Lattice3D, "kind">): Lattice3D {
  return { kind: "lattice", ...options };
}
