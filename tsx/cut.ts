import type { Material3D, Vec3 } from "./three";

export type Plane3D = [nx: number, ny: number, nz: number, d: number];

export type Tool3D =
  | { kind: "planes"; planes: Plane3D[] }
  | { kind: "ball"; center: Vec3; radius: number }
  | { kind: "cylinder"; from: Vec3; to: Vec3; radius: number }
  | { kind: "block"; size: Vec3; position?: Vec3; rotation?: Vec3 }
  | { kind: "wedge"; from: number; to: number; axis?: "x" | "y" | "z"; at?: Vec3 };

export type Cut3D = {
  away?: Tool3D | Tool3D[];
  keep?: Tool3D | null;
  inside?: Material3D;
  insideScale?: number;
  thickness?: number;
  fill?: boolean;
  space?: "object" | "world";
};

type Options<Kind extends Tool3D["kind"]> = Omit<Extract<Tool3D, { kind: Kind }>, "kind">;

export function planes(list: Plane3D[]): Tool3D {
  return { kind: "planes", planes: list };
}

export function ball(center: Vec3, radius: number): Tool3D {
  return { kind: "ball", center, radius };
}

export function cylinder(from: Vec3, to: Vec3, radius: number): Tool3D {
  return { kind: "cylinder", from, to, radius };
}

export function block(size: Vec3, options: Omit<Options<"block">, "size"> = {}): Tool3D {
  return { kind: "block", size, ...options };
}

export function wedge(options: Options<"wedge">): Tool3D {
  return { kind: "wedge", ...options };
}
