import { hashSeed, mulberry32, shownNumber } from "./math";

export type FbmOptions = { octaves?: number; lacunarity?: number; gain?: number; seed?: number };

export type WiggleOptions = { freq?: number; amp?: number; seed?: number };

export type Seed = string | number;

export type FieldSpec =
  | { type: "wind"; x: number; y: number; z?: number }
  | { type: "noise"; scale: number; strength: number; speed?: number; seed?: Seed }
  | { type: "vortex" | "point"; x: number; y: number; z?: number; strength: number; radius: number };

export type Field = (x: number, y: number, z: number, time: number) => { x: number; y: number; z: number };

export type Random = {
  next(): number;
  int(min: number, max: number): number;
  pick<T>(items: readonly T[]): T;
  shuffle<T>(items: readonly T[]): T[];
  gaussian(mean?: number, deviation?: number): number;
};

const GRADIENTS_2D: [number, number][] = [
  [1, 1],
  [-1, 1],
  [1, -1],
  [-1, -1],
  [1, 0],
  [-1, 0],
  [0, 1],
  [0, -1],
];

const GRADIENTS_3D: [number, number, number][] = [
  [1, 1, 0],
  [-1, 1, 0],
  [1, -1, 0],
  [-1, -1, 0],
  [1, 0, 1],
  [-1, 0, 1],
  [1, 0, -1],
  [-1, 0, -1],
  [0, 1, 1],
  [0, -1, 1],
  [0, 1, -1],
  [0, -1, -1],
  [1, 1, 0],
  [-1, 1, 0],
  [0, -1, 1],
  [0, -1, -1],
];

const GRADIENTS_1D = [2, -2];

const GRADIENTS_4D: readonly (readonly number[])[] = Array.from({ length: 32 }, (_, index) => {
  const zero = index >> 3;
  const signs = [1, 2, 4].map((bit) => (index & bit ? -1 : 1));
  const gradient: number[] = [...signs];
  gradient.splice(zero, 0, 0);
  return gradient;
});

const OFF_LATTICE_PHASE = (Math.sqrt(5) - 1) / 2;

const PERMUTATION_CACHE_CAP = 64;
const permutations = new Map<number, number[]>();

const MAX_SEED = 0xffffffff;

const CURL_STEP = 1e-4;

function requireSeed(name: string, seed: number): number {
  if (!Number.isInteger(seed) || seed < 0 || seed > MAX_SEED) {
    throw new Error(`${name}: seed must be an integer from 0 to ${MAX_SEED}, got ${seed}`);
  }
  return seed;
}

function permutationOf(seed: number): number[] {
  const cached = permutations.get(seed);
  if (cached !== undefined) return cached;
  const next = mulberry32(hashSeed(seed));
  const base = Array.from({ length: 256 }, (_, index) => index);
  for (let i = 255; i > 0; i--) {
    const j = Math.floor(next() * (i + 1));
    [base[i], base[j]] = [base[j], base[i]];
  }
  const table = Array.from({ length: 512 }, (_, index) => base[index & 255]);
  if (permutations.size >= PERMUTATION_CACHE_CAP) {
    const oldest = permutations.keys().next().value;
    if (oldest !== undefined) permutations.delete(oldest);
  }
  permutations.set(seed, table);
  return table;
}

function fade(t: number): number {
  return t * t * t * (t * (t * 6 - 15) + 10);
}

function lerp(t: number, a: number, b: number): number {
  return a + t * (b - a);
}

export function noise2D(x: number, y: number, seed: number = 0): number {
  if (!Number.isFinite(x) || !Number.isFinite(y)) throw new Error(`noise2D: x and y must be finite, got ${x}, ${y}`);
  const perm = permutationOf(requireSeed("noise2D", seed));
  const xi = Math.floor(x);
  const yi = Math.floor(y);
  const xf = x - xi;
  const yf = y - yi;
  const X = xi & 255;
  const Y = yi & 255;
  const gradient = (hash: number, dx: number, dy: number) => {
    const [gx, gy] = GRADIENTS_2D[hash & 7];
    return gx * dx + gy * dy;
  };
  const n00 = gradient(perm[perm[X] + Y], xf, yf);
  const n10 = gradient(perm[perm[X + 1] + Y], xf - 1, yf);
  const n01 = gradient(perm[perm[X] + Y + 1], xf, yf - 1);
  const n11 = gradient(perm[perm[X + 1] + Y + 1], xf - 1, yf - 1);
  return lerp(fade(yf), lerp(fade(xf), n00, n10), lerp(fade(xf), n01, n11));
}

function noise1D(x: number, seed: number): number {
  const perm = permutationOf(seed);
  const xi = Math.floor(x);
  const xf = x - xi;
  const X = xi & 255;
  const left = GRADIENTS_1D[perm[X] & 1] * xf;
  const right = GRADIENTS_1D[perm[X + 1] & 1] * (xf - 1);
  return lerp(fade(xf), left, right);
}

export function noise3D(x: number, y: number, z: number, seed: number = 0): number {
  if (!Number.isFinite(x) || !Number.isFinite(y) || !Number.isFinite(z)) {
    throw new Error(`noise3D: x, y and z must be finite, got ${x}, ${y}, ${z}`);
  }
  const perm = permutationOf(requireSeed("noise3D", seed));
  const xi = Math.floor(x);
  const yi = Math.floor(y);
  const zi = Math.floor(z);
  const xf = x - xi;
  const yf = y - yi;
  const zf = z - zi;
  const X = xi & 255;
  const Y = yi & 255;
  const Z = zi & 255;
  const gradient = (hash: number, dx: number, dy: number, dz: number) => {
    const [gx, gy, gz] = GRADIENTS_3D[hash & 15];
    return gx * dx + gy * dy + gz * dz;
  };
  const u = fade(xf);
  const v = fade(yf);
  const w = fade(zf);
  const a = perm[X] + Y;
  const b = perm[X + 1] + Y;
  const aa = perm[a] + Z;
  const ab = perm[a + 1] + Z;
  const ba = perm[b] + Z;
  const bb = perm[b + 1] + Z;
  const plane0 = lerp(
    v,
    lerp(u, gradient(perm[aa], xf, yf, zf), gradient(perm[ba], xf - 1, yf, zf)),
    lerp(u, gradient(perm[ab], xf, yf - 1, zf), gradient(perm[bb], xf - 1, yf - 1, zf)),
  );
  const plane1 = lerp(
    v,
    lerp(u, gradient(perm[aa + 1], xf, yf, zf - 1), gradient(perm[ba + 1], xf - 1, yf, zf - 1)),
    lerp(u, gradient(perm[ab + 1], xf, yf - 1, zf - 1), gradient(perm[bb + 1], xf - 1, yf - 1, zf - 1)),
  );
  return lerp(w, plane0, plane1);
}

function seedOf(name: string, seed: Seed): number {
  return typeof seed === "string" ? hashSeed(seed) : requireSeed(name, seed);
}

function requireFinite(name: string, argument: string, value: unknown): void {
  if (!Number.isFinite(value)) throw new Error(`${name}: ${argument} must be a finite number, got ${shownNumber(value)}`);
}

export function noise4D(seed: string | number, x: number, y: number, z: number, w: number): number {
  const point = [x, y, z, w];
  if (!point.every(Number.isFinite)) throw new Error(`noise4D: x, y, z and w must be finite, got ${point.join(", ")}`);
  const perm = permutationOf(seedOf("noise4D", seed));
  const cells = point.map(Math.floor);
  const offsets = point.map((value, axis) => value - cells[axis]);
  const lattice = cells.map((cell) => cell & 255);
  let corners: number[] = [];
  for (let corner = 0; corner < 16; corner++) {
    const bits = [0, 1, 2, 3].map((axis) => (corner >> axis) & 1);
    const hash = bits.reduce((at, bit, axis) => perm[at + lattice[axis] + bit], 0);
    const gradient = GRADIENTS_4D[hash & 31];
    corners.push(gradient.reduce((sum, component, axis) => sum + component * (offsets[axis] - bits[axis]), 0));
  }
  for (let axis = 0; axis < 4; axis++) {
    const t = fade(offsets[axis]);
    corners = Array.from({ length: corners.length / 2 }, (_, index) => lerp(t, corners[2 * index], corners[2 * index + 1]));
  }
  return Math.max(-1, Math.min(1, corners[0]));
}

function octaveSeed(seed: number, octave: number): number {
  return octave === 0 ? seed : hashSeed(`${seed}:${octave}`);
}

export function fbm(x: number, y: number, options: FbmOptions = {}): number {
  const octaves = options.octaves ?? 4;
  const lacunarity = options.lacunarity ?? 2;
  const gain = options.gain ?? 0.5;
  const seed = requireSeed("fbm", options.seed ?? 0);
  if (!Number.isInteger(octaves) || octaves < 1 || octaves > 16) {
    throw new Error(`fbm: octaves must be an integer from 1 to 16, got ${octaves}`);
  }
  if (!Number.isFinite(lacunarity) || lacunarity <= 0) throw new Error(`fbm: lacunarity must be positive, got ${lacunarity}`);
  if (!Number.isFinite(gain) || gain <= 0) throw new Error(`fbm: gain must be positive, got ${gain}`);
  let sum = 0;
  let amplitude = 1;
  let frequency = 1;
  let total = 0;
  for (let octave = 0; octave < octaves; octave++) {
    sum += amplitude * noise2D(x * frequency, y * frequency, octaveSeed(seed, octave));
    total += amplitude;
    amplitude *= gain;
    frequency *= lacunarity;
  }
  return sum / total;
}

export function wiggle(frame: number, options: WiggleOptions = {}): number {
  const freq = options.freq ?? 0.05;
  const amp = options.amp ?? 1;
  if (!Number.isFinite(frame)) throw new Error(`wiggle: frame must be a finite number, got ${shownNumber(frame)}`);
  if (!Number.isFinite(freq) || freq <= 0) throw new Error(`wiggle: freq must be finite and positive, got ${freq}`);
  if (!Number.isFinite(amp)) throw new Error(`wiggle: amp must be a finite number, got ${amp}`);
  return amp * noise1D(frame * freq + OFF_LATTICE_PHASE, requireSeed("wiggle", options.seed ?? 0));
}

export function createRandom(seed: string | number): Random {
  if (typeof seed === "number") requireSeed("createRandom", seed);
  const next = mulberry32(hashSeed(seed));
  return {
    next,
    int(min: number, max: number): number {
      if (!Number.isInteger(min) || !Number.isInteger(max) || max < min) {
        throw new Error(`createRandom: int needs integers with min <= max, got ${min} and ${max}`);
      }
      return min + Math.floor(next() * (max - min + 1));
    },
    pick<T>(items: readonly T[]): T {
      if (items.length === 0) throw new Error("createRandom: pick needs at least one item");
      return items[Math.floor(next() * items.length)];
    },
    shuffle<T>(items: readonly T[]): T[] {
      const copy = [...items];
      for (let i = copy.length - 1; i > 0; i--) {
        const j = Math.floor(next() * (i + 1));
        [copy[i], copy[j]] = [copy[j], copy[i]];
      }
      return copy;
    },
    gaussian(mean: number = 0, deviation: number = 1): number {
      if (!Number.isFinite(mean) || !Number.isFinite(deviation) || deviation < 0) {
        throw new Error(`createRandom: gaussian needs a finite mean and a deviation not below 0, got ${mean}, ${deviation}`);
      }
      const u = 1 - next();
      const v = next();
      return mean + deviation * Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * v);
    },
  };
}

export function curlNoise2D(x: number, y: number, options: { z?: number; seed?: Seed } = {}): { x: number; y: number } {
  const z = options.z ?? 0;
  requireFinite("curlNoise2D", "x", x);
  requireFinite("curlNoise2D", "y", y);
  requireFinite("curlNoise2D", "z", z);
  const seed = seedOf("curlNoise2D", options.seed ?? 0);
  const h = CURL_STEP;
  return {
    x: (noise3D(x, y + h, z, seed) - noise3D(x, y - h, z, seed)) / (2 * h),
    y: -(noise3D(x + h, y, z, seed) - noise3D(x - h, y, z, seed)) / (2 * h),
  };
}

export function curlNoise3D(x: number, y: number, z: number, seed: Seed = 0): { x: number; y: number; z: number } {
  requireFinite("curlNoise3D", "x", x);
  requireFinite("curlNoise3D", "y", y);
  requireFinite("curlNoise3D", "z", z);
  const a = seedOf("curlNoise3D", seed);
  const b = hashSeed(`${seed}:1`);
  const c = hashSeed(`${seed}:2`);
  const h = CURL_STEP;
  const dx = (s: number) => (noise3D(x + h, y, z, s) - noise3D(x - h, y, z, s)) / (2 * h);
  const dy = (s: number) => (noise3D(x, y + h, z, s) - noise3D(x, y - h, z, s)) / (2 * h);
  const dz = (s: number) => (noise3D(x, y, z + h, s) - noise3D(x, y, z - h, s)) / (2 * h);
  return { x: dy(c) - dz(b), y: dz(a) - dx(c), z: dx(b) - dy(a) };
}

export function worley2D(x: number, y: number, seed: Seed = 0): { f1: number; f2: number; id: number } {
  requireFinite("worley2D", "x", x);
  requireFinite("worley2D", "y", y);
  const base = hashSeed(seedOf("worley2D", seed));
  const xi = Math.floor(x);
  const yi = Math.floor(y);
  let f1 = Infinity;
  let f2 = Infinity;
  let id = 0;
  for (let cy = yi - 2; cy <= yi + 2; cy++) {
    for (let cx = xi - 2; cx <= xi + 2; cx++) {
      const cell = hashSeed((hashSeed((base ^ cx) >>> 0) ^ cy) >>> 0);
      const next = mulberry32(cell);
      const dx = cx + next() - x;
      const dy = cy + next() - y;
      const distance = Math.sqrt(dx * dx + dy * dy);
      if (distance < f1) {
        f2 = f1;
        f1 = distance;
        id = cell;
      } else if (distance < f2) {
        f2 = distance;
      }
    }
  }
  return { f1, f2, id };
}

function fieldPart(spec: FieldSpec, index: number): Field {
  const need = (argument: string, value: unknown) => requireFinite("fieldOf", `specs[${index}].${argument}`, value);
  switch (spec.type) {
    case "wind": {
      const { x, y, z = 0 } = spec;
      need("x", x);
      need("y", y);
      need("z", z);
      return () => ({ x, y, z });
    }
    case "noise": {
      const { scale, strength, speed = 0 } = spec;
      need("scale", scale);
      need("strength", strength);
      need("speed", speed);
      const seed = seedOf("fieldOf", spec.seed ?? 0);
      return (x, y, _z, time) => {
        const curl = curlNoise2D(x * scale, y * scale, { z: time * speed, seed });
        return { x: curl.x * strength, y: curl.y * strength, z: 0 };
      };
    }
    case "vortex":
    case "point": {
      const { type, x: cx, y: cy, z: cz = 0, strength, radius } = spec;
      need("x", cx);
      need("y", cy);
      need("z", cz);
      need("strength", strength);
      if (!Number.isFinite(radius) || radius <= 0) {
        throw new Error(`fieldOf: specs[${index}].radius must be a positive number, got ${shownNumber(radius)}`);
      }
      return (x, y, z) => {
        const dx = x - cx;
        const dy = y - cy;
        const dz = type === "point" ? z - cz : 0;
        const d = Math.sqrt(dx * dx + dy * dy + dz * dz);
        if (d === 0 || d >= radius) return { x: 0, y: 0, z: 0 };
        const pull = (strength * (1 - d / radius)) / d;
        return type === "point" ? { x: -dx * pull, y: -dy * pull, z: -dz * pull } : { x: -dy * pull, y: dx * pull, z: 0 };
      };
    }
    default:
      throw new Error(
        `fieldOf: specs[${index}].type must be "wind", "noise", "vortex" or "point", got ${(spec as { type: unknown }).type}`,
      );
  }
}

export function fieldOf(specs: readonly FieldSpec[]): Field {
  const parts = specs.map(fieldPart);
  return (x, y, z, time) => {
    const sum = { x: 0, y: 0, z: 0 };
    for (const part of parts) {
      const at = part(x, y, z, time);
      sum.x += at.x;
      sum.y += at.y;
      sum.z += at.z;
    }
    return sum;
  };
}
