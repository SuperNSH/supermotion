import { BakePending } from "./bake";
import type { Plane3D } from "./cut";
import { shownNumber } from "./math";
import { sharedCall } from "./kit";
import type { Seed } from "./noise";
import type { PhysicsBodies, PhysicsRelease } from "./physics";
import type { Vec3 } from "./three";

export type FractureOptions = {
  name?: string;
  pieces?: number;
  at?: Vec3;
  spread?: number | Vec3;
  size?: Vec3;
  grain?: Vec3;
  seed?: Seed;
  thickness?: number;
  fill?: boolean;
};

export type FracturePiece = {
  name: string;
  center: Vec3;
  points: Vec3[];
  planes: Plane3D[];
  volume: number;
  neighbors: string[];
};

export type FractureBodies = {
  density?: number;
  friction?: number;
  restitution?: number;
  drag?: number;
  ccd?: boolean;
  velocity?: Vec3;
  spin?: Vec3;
  release?: number | PhysicsRelease;
  supports?: boolean;
  fixedBelow?: number;
};

export type Fracture = {
  src: string;
  thickness: number;
  fill: boolean;
  readonly pieces: FracturePiece[];
  bodies: (options?: FractureBodies) => Record<string, PhysicsBodies>;
};

type CutPiece = Omit<FracturePiece, "name" | "neighbors"> & { neighbors: number[] };

const made = new Map<string, Fracture>();

function named(src: string, cut: CutPiece[], prefix: string | undefined): FracturePiece[] {
  const file = src.split(/[\\/]/).pop() ?? src;
  const stem = prefix ?? file.replace(/\.[^.]*$/, "");
  const name = (index: number) => `${stem}-${index}`;
  return cut.map((piece, index) => ({ ...piece, name: name(index), neighbors: piece.neighbors.map(name) }));
}

export function fracture(src: string, options: FractureOptions = {}): Fracture {
  if (typeof src !== "string" || src.length === 0) {
    throw new Error(`fracture: src must be a non-empty string, got ${JSON.stringify(src)}`);
  }
  for (const [name, value] of Object.entries(options)) {
    for (const part of Array.isArray(value) ? value : [value]) {
      if (typeof part === "number" && !Number.isFinite(part)) {
        throw new Error(`fracture: ${name} must be finite, got ${shownNumber(part)}`);
      }
    }
  }
  const { name: prefix, ...cutting } = options;
  const request = { src, ...cutting };
  const key = JSON.stringify([prefix, request]);
  const known = made.get(key);
  if (known !== undefined) return known;
  let answer: { pieces: FracturePiece[] } | { error: Error } | undefined;
  const settled = Promise.resolve()
    .then(() => sharedCall<CutPiece[]>("fracture", request))
    .then(
      (cut) => {
        answer = { pieces: named(src, cut, prefix) };
      },
      (reason: unknown) => {
        answer = { error: reason instanceof Error ? reason : new Error(String(reason)) };
      },
    );
  const pieces = (): FracturePiece[] => {
    if (answer === undefined) {
      throw new BakePending(`fracture: ${src} is not cut yet; call fracture() at the top of the file and pass bakes={() => ({ ... })} as a function`, settled);
    }
    if ("error" in answer) throw answer.error;
    return answer.pieces;
  };
  const result: Fracture = {
    src,
    thickness: options.thickness ?? 0,
    fill: options.fill ?? false,
    get pieces() {
      return pieces();
    },
    bodies: ({ fixedBelow = -Infinity, release = 0, supports, velocity, spin, ...look } = {}) =>
      Object.fromEntries(
        pieces().map(({ name, center, points, neighbors }): [string, PhysicsBodies] => {
          const body = { ...look, shape: "hull" as const, points, positions: center, neighbors };
          if (center[1] < fixedBelow) return [name, { ...body, type: "fixed" }];
          return [name, { ...body, release, supports, velocity, spin }];
        }),
      ),
  };
  made.set(key, result);
  return result;
}
