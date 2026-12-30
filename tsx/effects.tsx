import { Canvas, Image, Shader, ShaderEffect, Text, View, type AnimatedNode, type CanvasRenderingContext2D, type ImageAsset, type JSX, type ViewStyle } from "nsh";

import { ConfigContext, FrameContext, isAudioPass } from "./host";
import { hashSeed, interpolate } from "./math";
import { drift, type XY } from "./motion";
import { curlNoise2D, type Seed } from "./noise";
import { walkPath } from "./path-grammar";
import { Banded, bandedProgram, stackedProgram, Stacked, Tiled, tiledProgram, type Band } from "./stack";
import { ambientStyle } from "./styles";
import { blankWgslComments, checkShaderValue, checkWgsl, leakWgsl, smearWgsl, type ShaderParam } from "./wgsl";

type UniformInput = number | string | AnimatedNode | readonly (number | string | readonly number[])[];

type FieldType = "f32" | "vec2f" | "vec4f";

type Field = { readonly name: string; readonly wgsl: FieldType; readonly value: UniformInput };

type ShaderStep = {
  readonly kind: "head" | "color";
  readonly functions: string;
  readonly fields: readonly Field[];
  readonly alone?: true;
  readonly light?: string;
};

type NamedMap = readonly [string, () => JSX.Element];

type ProgramStep = {
  readonly kind: "program";
  readonly source: string;
  readonly uniforms: Readonly<Record<string, ShaderParam | AnimatedNode>>;
  readonly map?: () => JSX.Element;
  readonly maps?: readonly NamedMap[];
  readonly band?: Band;
};

export type EffectStep =
  | { readonly kind: "css"; readonly filter: string; readonly splitSteps?: readonly ShaderStep[]; readonly lightSteps?: readonly ShaderStep[] }
  | ShaderStep
  | ProgramStep;

export type Effect = { readonly steps: readonly EffectStep[] };

const FILL: ViewStyle = { position: "absolute", left: 0, top: 0, right: 0, bottom: 0 };

const COLOR = /^(#(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})|rgba?\([^()]*\)|transparent)$/i;

function number(who: string, label: string, value: number, min: number, max: number): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value < min || value > max) {
    throw new Error(`${who}: ${label} must be a number from ${min} to ${max}, got ${String(value)}`);
  }
  return value;
}

function integer(who: string, label: string, value: number, min: number, max: number): number {
  if (!Number.isInteger(value) || value < min || value > max) {
    throw new Error(`${who}: ${label} must be a whole number from ${min} to ${max}, got ${String(value)}`);
  }
  return value;
}

function colorOf(who: string, label: string, value: string): string {
  if (typeof value !== "string" || !COLOR.test(value.trim())) {
    throw new Error(`${who}: ${label} must be a CSS color such as #ff8800 or rgba(0, 0, 0, 0.5), got ${String(value)}`);
  }
  return value.trim();
}

function colorList(who: string, label: string, values: readonly string[]): string[] {
  if (!Array.isArray(values) || values.length < 1 || values.length > 4) {
    throw new Error(`${who}: ${label} takes from 1 to 4 colors, got ${String(values?.length ?? 0)}`);
  }
  return values.map((value) => colorOf(who, label, value));
}

function css(filter: string, splitSteps?: readonly ShaderStep[], lightSteps?: readonly ShaderStep[]): Effect {
  return { steps: [{ kind: "css", filter, splitSteps, lightSteps }] };
}

function wgsl(kind: "head" | "color", functions: string, fields: readonly Field[]): Effect {
  return { steps: [{ kind, functions, fields }] };
}

function solo(functions: string, fields: readonly Field[]): Effect {
  return { steps: [{ kind: "head", functions, fields, alone: true }] };
}

function averaging(functions: string, fields: readonly Field[], light: string = functions): Effect {
  return { steps: [{ kind: "head", functions, fields, light }] };
}

function field(name: string, type: FieldType, value: UniformInput): Field {
  return { name, wgsl: type, value };
}

const PRELUDE = String.raw`
fn fx_premul(c: vec4f) -> vec4f {
  return vec4f(c.rgb * c.a, c.a);
}

fn fx_unpremul(c: vec4f) -> vec4f {
  if (c.a <= 0.0) {
    return vec4f(0.0);
  }
  return vec4f(clamp(c.rgb / c.a, vec3f(0.0), vec3f(1.0)), c.a);
}

fn fx_luma(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn fx_hash(p: vec2f) -> f32 {
  var q = fract(p * vec2f(0.1031, 0.1030));
  q += dot(q, q.yx + vec2f(33.33));
  return fract((q.x + q.y) * q.x);
}

fn fx_vnoise(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  let bottom = mix(fx_hash(i), fx_hash(i + vec2f(1.0, 0.0)), u.x);
  let top = mix(fx_hash(i + vec2f(0.0, 1.0)), fx_hash(i + vec2f(1.0, 1.0)), u.x);
  return mix(bottom, top, u.y);
}

fn fx_fbm(p: vec2f) -> f32 {
  var sum = 0.0;
  var amp = 0.5;
  var q = p;
  for (var i = 0; i < 5; i++) {
    sum += amp * fx_vnoise(q);
    q = q * 2.03 + vec2f(17.1, 9.2);
    amp *= 0.5;
  }
  return sum;
}
`;

const SAMPLE = String.raw`
fn fx_sample(p: vec2f) -> vec4f {
  return sample_content(clamp(p, vec2f(0.0), vec2f(1.0)));
}
`;

const SPLIT_SAMPLE = String.raw`
fn fx_sample(p: vec2f) -> vec4f {
  let eps = 0.5 / max(nsh.size.x, 1.0);
  let min_x = select(select(0.0, min(uniforms.fx_split + eps, 1.0), uniforms.fx_split > 0.0), 0.0, uniforms.fx_split_side < 0.5);
  let max_x = select(1.0, select(1.0, max(uniforms.fx_split - eps, 0.0), uniforms.fx_split < 1.0), uniforms.fx_split_side < 0.5);
  return sample_content(vec2f(clamp(p.x, min_x, max_x), clamp(p.y, 0.0, 1.0)));
}
`;

const LIGHT_SAMPLE = String.raw`
fn fx_decode(c: vec3f) -> vec3f {
  return select(pow((c + vec3f(0.055)) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

fn fx_encode(c: vec3f) -> vec3f {
  return select(1.055 * pow(c, vec3f(1.0 / 2.4)) - vec3f(0.055), c * 12.92, c <= vec3f(0.0031308));
}

fn fx_light(p: vec2f) -> vec4f {
  return fx_sample(p);
}
`;

const MAX_BLUR_TAPS = 128;

function gaussWgsl(axis: string): string {
  return `
fn F.run(uv: vec2f) -> vec4f {
  let r = U.radius;
  if (r <= 0.001) {
    return sample_content(uv);
  }
  let taps = i32(clamp(ceil(r * 3.0), 1.0, ${MAX_BLUR_TAPS}.0));
  let reach = r * 3.0 / f32(taps);
  let step = ${axis} * reach / nsh.size;
  let k = exp(-(reach * reach) / (2.0 * r * r));
  let k2 = k * k;
  var sum = fx_premul(sample_content(uv));
  var weight = 1.0;
  var w = k;
  var dw = k2 * k;
  for (var i = 1; i <= taps; i++) {
    let off = step * f32(i);
    sum += (fx_premul(sample_content(uv - off)) + fx_premul(sample_content(uv + off))) * w;
    weight += 2.0 * w;
    w *= dw;
    dw *= k2;
  }
  return fx_unpremul(sum / weight);
}
`;
}

type CubeTable = {
  readonly dimensions: 1 | 3;
  readonly size: number;
  readonly low: readonly number[];
  readonly high: readonly number[];
  readonly rows: Float64Array;
};

const INLINE_CUBE = 15;
const TABLE_CUBE = 65;
const MAX_CURVE = 1024;
const MIN_DOMAIN = 0.00001;

function cubeTriple(line: string, words: readonly string[]): number[] {
  const values = words.slice(1).map(Number);
  if (values.length !== 3 || !values.every(Number.isFinite)) {
    throw new Error(`Fx.lut: the line "${line}" needs three numbers`);
  }
  return values;
}

function parseCube(text: string): CubeTable {
  if (typeof text !== "string") throw new Error(`Fx.lut: cube must be the text of a .cube file, got ${String(text)}`);
  let size1 = 0;
  let size3 = 0;
  let low = [0, 0, 0];
  let high = [1, 1, 1];
  let rows: Float64Array | null = null;
  let expected = 0;
  let dataLines = 0;
  let wordCount = 0;
  const len = text.length;
  let pos = 0;
  while (pos <= len) {
    let end = text.indexOf("\n", pos);
    if (end < 0) end = len;
    let start = pos;
    let stop = end;
    pos = end + 1;
    while (start < stop && text.charCodeAt(start) <= 32) start++;
    while (stop > start && text.charCodeAt(stop - 1) <= 32) stop--;
    if (start >= stop || text.charCodeAt(start) === 35) continue;
    const first = text.charCodeAt(start);
    if ((first >= 48 && first <= 57) || first === 45 || first === 43 || first === 46) {
      if (rows === null) {
        if ((size1 > 0) === (size3 > 0)) throw new Error("Fx.lut: a .cube needs exactly one of LUT_1D_SIZE or LUT_3D_SIZE");
        expected = size3 > 0 ? size3 ** 3 : size1;
        rows = new Float64Array(expected * 3);
      }
      dataLines++;
      let cursor = start;
      while (cursor < stop) {
        let next = cursor;
        while (next < stop && text.charCodeAt(next) > 32) next++;
        const token = text.slice(cursor, next);
        const value = Number(token);
        if (!Number.isFinite(value)) throw new Error(`Fx.lut: row ${dataLines} has ${token}, which is not a number`);
        if (wordCount < rows.length) rows[wordCount] = value;
        wordCount++;
        cursor = next;
        while (cursor < stop && text.charCodeAt(cursor) <= 32) cursor++;
      }
      continue;
    }
    const line = text.slice(start, stop);
    const words = line.split(/\s+/);
    const key = words[0].toUpperCase();
    if (key === "TITLE") continue;
    if (key === "LUT_3D_SIZE") size3 = integer("Fx.lut", "LUT_3D_SIZE", Number(words[1]), 2, 256);
    else if (key === "LUT_1D_SIZE") size1 = integer("Fx.lut", "LUT_1D_SIZE", Number(words[1]), 2, 65536);
    else if (key === "DOMAIN_MIN") low = cubeTriple(line, words);
    else if (key === "DOMAIN_MAX") high = cubeTriple(line, words);
    else if (key === "LUT_1D_INPUT_RANGE" || key === "LUT_3D_INPUT_RANGE") {
      const [from, to] = cubeTriple(line, [...words, "0"]);
      low = [from, from, from];
      high = [to, to, to];
    } else throw new Error(`Fx.lut: the line "${line}" is not a .cube keyword or three numbers`);
  }
  if ((size1 > 0) === (size3 > 0)) throw new Error("Fx.lut: a .cube needs exactly one of LUT_1D_SIZE or LUT_3D_SIZE");
  const size = size3 > 0 ? size3 : size1;
  expected = size3 > 0 ? size3 ** 3 : size1;
  if (dataLines !== expected) {
    const label = size3 > 0 ? "LUT_3D_SIZE" : "LUT_1D_SIZE";
    throw new Error(`Fx.lut: ${label} ${size} needs ${expected} rows, got ${dataLines}`);
  }
  if (rows === null || wordCount !== expected * 3) {
    throw new Error(`Fx.lut: every row needs three numbers, got ${wordCount} numbers for ${expected} rows`);
  }
  if (low.some((value, channel) => !(high[channel] - value >= MIN_DOMAIN))) {
    throw new Error(`Fx.lut: DOMAIN_MAX ${high.join(" ")} must be at least ${MIN_DOMAIN} above DOMAIN_MIN ${low.join(" ")}`);
  }
  return { dimensions: size3 > 0 ? 3 : 1, size, low, high, rows };
}

function resampleCurve(table: CubeTable): Float64Array {
  if (table.size <= MAX_CURVE) return table.rows;
  const out = new Float64Array(MAX_CURVE * 3);
  for (let index = 0; index < MAX_CURVE; index++) {
    const x = (index / (MAX_CURVE - 1)) * (table.size - 1);
    const at = Math.min(Math.floor(x), table.size - 2);
    const t = x - at;
    for (let channel = 0; channel < 3; channel++) {
      const a = table.rows[at * 3 + channel];
      out[index * 3 + channel] = a + (table.rows[at * 3 + 3 + channel] - a) * t;
    }
  }
  return out;
}

function resampleCube(table: CubeTable, side: number): Float64Array {
  const n = table.size;
  if (n <= side) return table.rows;
  const rows = table.rows;
  const out = new Float64Array(side ** 3 * 3);
  const step = (n - 1) / (side - 1);
  const base = new Int32Array(side);
  const frac = new Float64Array(side);
  for (let index = 0; index < side; index++) {
    const x = index * step;
    base[index] = Math.min(Math.floor(x), n - 2);
    frac[index] = x - base[index];
  }
  const dy = n * 3;
  const dz = n * n * 3;
  let o = 0;
  for (let b = 0; b < side; b++) {
    const fb = frac[b];
    const bz = base[b] * dz;
    for (let g = 0; g < side; g++) {
      const fg = frac[g];
      const byz = bz + base[g] * dy;
      for (let r = 0; r < side; r++) {
        const fr = frac[r];
        const at = byz + base[r] * 3;
        for (let channel = 0; channel < 3; channel++) {
          const p00 = at + channel;
          const p10 = p00 + dy;
          const p01 = p00 + dz;
          const p11 = p10 + dz;
          const c00 = rows[p00] + (rows[p00 + 3] - rows[p00]) * fr;
          const c10 = rows[p10] + (rows[p10 + 3] - rows[p10]) * fr;
          const c01 = rows[p01] + (rows[p01 + 3] - rows[p01]) * fr;
          const c11 = rows[p11] + (rows[p11 + 3] - rows[p11]) * fr;
          const near = c00 + (c10 - c00) * fg;
          const far = c01 + (c11 - c01) * fg;
          out[o + channel] = near + (far - near) * fb;
        }
        o += 3;
      }
    }
  }
  return out;
}

function tableEntries(rows: Float64Array): string {
  const level = (value: number) => Math.round(Math.min(1, Math.max(0, value)) * 1023);
  const entries: string[] = [];
  for (let index = 0; index < rows.length; index += 3) {
    entries.push(`${level(rows[index]) + level(rows[index + 1]) * 1024 + level(rows[index + 2]) * 1048576}u`);
  }
  return entries.join(",");
}

function wgslVec3(values: readonly number[]): string {
  return `vec3f(${values.map((value) => value.toPrecision(9)).join(", ")})`;
}

const UNPACK = `
  return vec3f(f32(v & 1023u), f32((v >> 10u) & 1023u), f32(v >> 20u)) / 1023.0;`;

const LUTS = new Map<string, (intensity: number) => Effect>();

function lutOf(cube: string): (intensity: number) => Effect {
  const known = LUTS.get(cube);
  if (known !== undefined) return known;
  const table = parseCube(cube);
  const build = table.dimensions === 3 && table.size > INLINE_CUBE ? bandedLut(table) : inlineLut(lutSource(table));
  LUTS.set(cube, build);
  return build;
}

function inlineLut(source: string): (intensity: number) => Effect {
  return (intensity) => solo(source, [field("intensity", "f32", intensity)]);
}

function lutDomain(table: CubeTable): string {
  const span = table.high.map((value, channel) => value - table.low[channel]);
  return `clamp((c.rgb - ${wgslVec3(table.low)}) / ${wgslVec3(span)}, vec3f(0.0), vec3f(1.0))`;
}

const TRILINEAR = (at: string, n: number) => `
  let x = DOMAIN * ${n - 1}.0;
  let i = min(vec3u(floor(x)), vec3u(${n - 2}u));
  let f = x - vec3f(i);
  let c00 = mix(${at}(i), ${at}(i + vec3u(1u, 0u, 0u)), f.x);
  let c10 = mix(${at}(i + vec3u(0u, 1u, 0u)), ${at}(i + vec3u(1u, 1u, 0u)), f.x);
  let c01 = mix(${at}(i + vec3u(0u, 0u, 1u)), ${at}(i + vec3u(1u, 0u, 1u)), f.x);
  let c11 = mix(${at}(i + vec3u(0u, 1u, 1u)), ${at}(i + vec3u(1u, 1u, 1u)), f.x);
  let graded = mix(mix(c00, c10, f.y), mix(c01, c11, f.y), f.z);`;

// why: BMP stores rows bottom-up as blue, green, red, and pads each to 4 bytes, so width must be a multiple of 4.
function bmpUri(rows: Float64Array, width: number, height: number): string {
  const size = width * height * 3;
  const file = new Uint8Array(54 + size);
  const view = new DataView(file.buffer);
  file.set([66, 77]);
  [[2, 54 + size], [10, 54], [14, 40], [18, width], [22, height], [34, size]].forEach(([at, value]) => view.setUint32(at, value, true));
  view.setUint16(26, 1, true);
  view.setUint16(28, 24, true);
  let to = 54;
  for (let y = height - 1; y >= 0; y--) {
    for (let at = y * width * 3; at < (y + 1) * width * 3; at += 3) {
      for (let channel = 2; channel >= 0; channel--) file[to++] = Math.round(Math.min(1, Math.max(0, rows[at + channel] ?? 0)) * 255);
    }
  }
  return `data:image/bmp;base64,${(file as Uint8Array & { toBase64(): string }).toBase64()}`;
}

function cubeAt(name: string, table: CubeTable, side: number): { n: number; code: string } {
  const n = Math.min(table.size, side);
  const code = `
const ${name}_table = array<u32, ${n * n * n}>(${tableEntries(resampleCube(table, side))});

fn ${name}(i: vec3u) -> vec3f {
  let v = ${name}_table[i.x + i.y * ${n}u + i.z * ${n * n}u];${UNPACK}
}
`;
  return { n, code };
}

function bandedLut(table: CubeTable): (intensity: number) => Effect {
  const n = Math.min(table.size, TABLE_CUBE);
  const columns = n <= 33 ? n * 4 : n * 8;
  const rows = Math.ceil(n ** 3 / columns);
  const height = rows * 2;
  const uri = bmpUri(resampleCube(table, TABLE_CUBE), columns, rows);
  const small = cubeAt("lut_small", table, INLINE_CUBE);
  const domain = lutDomain(table);
  const source = `
struct Uniforms { intensity: f32, band: f32 }
${small.code}
fn lut_band(pixels: vec2f) -> f32 {
  return pixels.y * uniforms.band / nsh.size.y;
}

fn lut_at(i: vec3u, pixels: vec2f, band: f32) -> vec3f {
  let index = i.x + i.y * ${n}u + i.z * ${n * n}u;
  let texel = vec2f(f32(index % ${columns}u), f32(index / ${columns}u)) + vec2f(0.5);
  let at = vec2f(0.0, pixels.y - band) + texel / vec2f(${columns}.0, ${rows}.0) * vec2f(pixels.x, band);
  return sample_content((floor(at) + vec2f(0.5)) / pixels).rgb;
}

fn lut_full(c: vec4f, pixels: vec2f, band: f32) -> vec3f {
  let x = ${domain} * ${n - 1}.0;
  let i = min(vec3u(floor(x)), vec3u(${n - 2}u));
  let f = x - vec3f(i);
  let c00 = mix(lut_at(i, pixels, band), lut_at(i + vec3u(1u, 0u, 0u), pixels, band), f.x);
  let c10 = mix(lut_at(i + vec3u(0u, 1u, 0u), pixels, band), lut_at(i + vec3u(1u, 1u, 0u), pixels, band), f.x);
  let c01 = mix(lut_at(i + vec3u(0u, 0u, 1u), pixels, band), lut_at(i + vec3u(1u, 0u, 1u), pixels, band), f.x);
  let c11 = mix(lut_at(i + vec3u(0u, 1u, 1u), pixels, band), lut_at(i + vec3u(1u, 1u, 1u), pixels, band), f.x);
  return mix(mix(c00, c10, f.y), mix(c01, c11, f.y), f.z);
}

fn lut_shrunk(c: vec4f) -> vec3f {${TRILINEAR("lut_small", small.n).replace("DOMAIN", domain)}
  return graded;
}

fn shade(uv: vec2f) -> vec4f {
  let pixels = round(nsh.size * nsh.scale);
  let band = lut_band(pixels);
  let content = pixels.y - band;
  let y = uv.y * pixels.y;
  if (y > content + 2.0) {
    return vec4f(0.0);
  }
  let last = (content - 0.5) / pixels.y;
  let sample_uv = vec2f(uv.x, select(uv.y, last, y > content));
  let c = sample_content(sample_uv);
  var graded: vec3f;
  if (pixels.x >= ${columns}.0 && band >= ${height}.0 - 0.5) {
    graded = lut_full(c, pixels, band);
  } else {
    graded = lut_shrunk(c);
  }
  return vec4f(mix(c.rgb, graded, uniforms.intensity), c.a);
}
`;
  const map = () => <Image src={uri} style={{ width: "100%", height: "100%", objectFit: "fill", imageRendering: "pixelated" }} />;
  const band: Band = { height, key: source + uri };
  return (intensity) => ({ steps: [{ kind: "program", source, uniforms: { intensity, band: 0 }, map, band }] });
}

function lutSource(table: CubeTable): string {
  const domain = lutDomain(table);
  const finish = `  return vec4f(mix(c.rgb, graded, U.intensity), c.a);
}
`;
  if (table.dimensions === 1) {
    const rows = resampleCurve(table);
    const last = rows.length / 3 - 1;
    return `
const F.table = array<u32, ${last + 1}>(${tableEntries(rows)});

fn F.entry(i: u32) -> vec3f {
  let v = F.table[i];${UNPACK}
}

fn F.run(uv: vec2f) -> vec4f {
  let c = sample_content(uv);
  let p = ${domain} * ${last}.0;
  let i = min(vec3u(floor(p)), vec3u(${last - 1}u));
  let f = p - vec3f(i);
  let r = mix(F.entry(i.r).r, F.entry(i.r + 1u).r, f.r);
  let g = mix(F.entry(i.g).g, F.entry(i.g + 1u).g, f.g);
  let b = mix(F.entry(i.b).b, F.entry(i.b + 1u).b, f.b);
  let graded = vec3f(r, g, b);
${finish}`;
  }
  const { n, code } = cubeAt("F.at", table, INLINE_CUBE);
  return `${code}
fn F.run(uv: vec2f) -> vec4f {
  let c = sample_content(uv);${TRILINEAR("F.at", n).replace("DOMAIN", domain)}
${finish}`;
}

function meshOffsets(columns: number, rows: number, offsets: MeshWarpOptions["offsets"]): Field[] {
  const count = (columns + 1) * (rows + 1);
  if (!Array.isArray(offsets) || offsets.length !== count) {
    throw new Error(`Fx.meshWarp: offsets needs ${count} [x, y] pairs for ${columns} columns and ${rows} rows, got ${String(offsets?.length)}`);
  }
  const values = offsets.flatMap((pair, index) => {
    if (!Array.isArray(pair) || pair.length !== 2) throw new Error(`Fx.meshWarp: offset ${index} must be [x, y], got ${String(pair)}`);
    return pair.map((value) => number("Fx.meshWarp", `offset ${index}`, value, -100000, 100000));
  });
  return Array.from({ length: Math.ceil(count / 2) }, (_, index) =>
    field(`p${index}`, "vec4f", [values[index * 4], values[index * 4 + 1], values[index * 4 + 2] ?? 0, values[index * 4 + 3] ?? 0]),
  );
}

function meshWarpSource(columns: number, rows: number): string {
  const count = (columns + 1) * (rows + 1);
  const load = Array.from({ length: count }, (_, index) => `  F.points[${index}] = U.p${index >> 1}.${index % 2 === 0 ? "xy" : "zw"};`).join("\n");
  return `
var<private> F.points: array<vec2f, ${count}>;

fn F.weights(t: f32) -> vec4f {
  return vec4f(
    t * (-0.5 + t * (1.0 - 0.5 * t)),
    1.0 + t * t * (-2.5 + 1.5 * t),
    t * (0.5 + t * (2.0 - 1.5 * t)),
    t * t * (-0.5 + 0.5 * t),
  );
}

fn F.shift(p: vec2f) -> vec2f {
  let g = clamp(p, vec2f(0.0), vec2f(1.0)) * vec2f(${columns}.0, ${rows}.0);
  let cell = min(floor(g), vec2f(${columns - 1}.0, ${rows - 1}.0));
  let across = F.weights(g.x - cell.x);
  let down = F.weights(g.y - cell.y);
  var sum = vec2f(0.0);
  for (var j = 0; j < 4; j++) {
    let y = clamp(i32(cell.y) + j - 1, 0, ${rows});
    for (var i = 0; i < 4; i++) {
      let x = clamp(i32(cell.x) + i - 1, 0, ${columns});
      sum += F.points[y * ${columns + 1} + x] * across[i] * down[j];
    }
  }
  return sum;
}

fn F.run(uv: vec2f) -> vec4f {
${load}
  var source = uv;
  for (var step = 0; step < 12; step++) {
    source = uv - F.shift(source) / nsh.size;
  }
  return sample_content(source);
}
`;
}

type Triple = readonly [number, number, number];

type CurvePoint = readonly [number, number];

type Curve = readonly CurvePoint[];

const MAX_CURVE_POINTS = 16;
const CURVE_SAMPLES = 256;

function triple(who: string, label: string, values: Triple, min: number, max: number): number[] {
  if (!Array.isArray(values) || values.length !== 3) throw new Error(`${who}: ${label} takes three numbers, for red, green and blue, got ${String(values)}`);
  return [...values.map((value) => number(who, label, value, min, max)), 0];
}

function curveOf(label: string, points: Curve | undefined): (x: number) => number {
  if (points === undefined) return (x) => x;
  if (!Array.isArray(points) || points.length < 2 || points.length > MAX_CURVE_POINTS) {
    throw new Error(`Fx.curves: ${label} takes from 2 to ${MAX_CURVE_POINTS} [x, y] points, got ${String(points)}`);
  }
  const xs: number[] = [];
  const ys: number[] = [];
  for (const point of points) {
    if (!Array.isArray(point) || point.length !== 2) throw new Error(`Fx.curves: ${label} points are [x, y] pairs, got ${String(point)}`);
    const x = number("Fx.curves", `${label} x`, point[0], 0, 1);
    if (xs.length > 0 && !(x > xs[xs.length - 1])) throw new Error(`Fx.curves: ${label} x must rise from point to point, got ${x} after ${xs[xs.length - 1]}`);
    xs.push(x);
    ys.push(number("Fx.curves", `${label} y`, point[1], 0, 1));
  }
  return monotoneCubic(xs, ys);
}

function monotoneCubic(xs: readonly number[], ys: readonly number[]): (x: number) => number {
  const last = xs.length - 1;
  const secants = xs.slice(0, last).map((x, k) => (ys[k + 1] - ys[k]) / (xs[k + 1] - x));
  const slopes = xs.map((_x, k) => {
    if (k === 0) return secants[0];
    if (k === last) return secants[last - 1];
    return secants[k - 1] * secants[k] > 0 ? (secants[k - 1] + secants[k]) / 2 : 0;
  });
  secants.forEach((secant, k) => {
    if (secant === 0) {
      slopes[k] = 0;
      slopes[k + 1] = 0;
      return;
    }
    const a = slopes[k] / secant;
    const b = slopes[k + 1] / secant;
    const length = Math.sqrt(a * a + b * b);
    if (length > 3) {
      slopes[k] = (3 / length) * a * secant;
      slopes[k + 1] = (3 / length) * b * secant;
    }
  });
  return (x) => {
    if (x <= xs[0]) return ys[0];
    if (x >= xs[last]) return ys[last];
    let k = 0;
    while (x > xs[k + 1]) k++;
    const width = xs[k + 1] - xs[k];
    const t = (x - xs[k]) / width;
    const t2 = t * t;
    const t3 = t2 * t;
    return (
      (2 * t3 - 3 * t2 + 1) * ys[k] +
      (t3 - 2 * t2 + t) * width * slopes[k] +
      (3 * t2 - 2 * t3) * ys[k + 1] +
      (t3 - t2) * width * slopes[k + 1]
    );
  };
}

function curveTable(master: Curve | undefined, channels: readonly (readonly [string, Curve | undefined])[]): CubeTable {
  const first = curveOf("master", master);
  const then = channels.map(([label, points]) => curveOf(label, points));
  const rows = new Float64Array(CURVE_SAMPLES * 3);
  for (let index = 0; index < CURVE_SAMPLES; index++) {
    const value = first(index / (CURVE_SAMPLES - 1));
    then.forEach((curve, channel) => {
      rows[index * 3 + channel] = curve(value);
    });
  }
  return { dimensions: 1, size: CURVE_SAMPLES, low: [0, 0, 0], high: [1, 1, 1], rows };
}

function hueRange(hue: CurvePoint): number[] {
  if (!Array.isArray(hue) || hue.length !== 2) throw new Error(`Fx.hsl: hue takes [from, to] in degrees, got ${String(hue)}`);
  const [from, to] = hue.map((value) => number("Fx.hsl", "hue", value, 0, 360));
  return [from, to < from ? to - from + 360 : to - from];
}

const CDL_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let v = clamp(c.rgb * U.slope.rgb + U.offset.rgb, vec3f(0.0), vec3f(1.0));
  let curved = select(vec3f(0.0), pow(max(v, vec3f(1e-8)), U.power.rgb), v > vec3f(0.0));
  return vec4f(clamp(mix(vec3f(fx_luma(curved)), curved, U.saturation), vec3f(0.0), vec3f(1.0)), c.a);
}
`;

const HSL_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let top = max(c.r, max(c.g, c.b));
  let bottom = min(c.r, min(c.g, c.b));
  let chroma = top - bottom;
  let light = (top + bottom) * 0.5;
  var sextant = 0.0;
  var saturation = 0.0;
  if (chroma > 0.0) {
    if (top == c.r) {
      sextant = (c.g - c.b) / chroma;
    } else if (top == c.g) {
      sextant = (c.b - c.r) / chroma + 2.0;
    } else {
      sextant = (c.r - c.g) / chroma + 4.0;
    }
    saturation = chroma / max(1.0 - abs(2.0 * light - 1.0), 1e-6);
  }
  let hue = fract(sextant / 6.0) * 360.0;
  var weight = 1.0;
  if (U.range.y < 360.0) {
    let half = U.range.y * 0.5;
    let away = abs(fract((hue - U.range.x - half) / 360.0 + 0.5) - 0.5) * 360.0 - half;
    weight = (1.0 - smoothstep(0.0, max(U.soft, 0.001), away)) * smoothstep(0.0, 0.1, chroma);
  }
  if (weight <= 0.0) {
    return c;
  }
  let s = clamp(saturation * (1.0 + U.saturation * weight), 0.0, 1.0);
  let lift = U.lightness * weight;
  let l = select(light * (1.0 + lift), light + (1.0 - light) * lift, lift > 0.0);
  let k = fract((vec3f(0.0, 8.0, 4.0) + vec3f((hue + U.shift * weight) / 30.0)) / 12.0) * 12.0;
  let ramp = max(vec3f(-1.0), min(min(k - vec3f(3.0), vec3f(9.0) - k), vec3f(1.0)));
  return vec4f(clamp(vec3f(l) - s * min(l, 1.0 - l) * ramp, vec3f(0.0), vec3f(1.0)), c.a);
}
`;

const KEY_WGSL = `
fn F.chroma(c: vec3f) -> vec3f {
  let sum = c.r + c.g + c.b;
  if (sum <= 0.004) {
    return vec3f(1.0 / 3.0);
  }
  return c / sum;
}

fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let k = smoothstep(U.tolerance, U.tolerance + U.softness, distance(F.chroma(c.rgb), F.chroma(U.color.rgb)));
  let key = U.color.rgb;
  var screen = vec3f(0.0);
  if (key.g > max(key.r, key.b)) {
    screen = vec3f(0.0, 1.0, 0.0);
  } else if (key.b > max(key.r, key.g)) {
    screen = vec3f(0.0, 0.0, 1.0);
  } else if (key.r > max(key.g, key.b)) {
    screen = vec3f(1.0, 0.0, 0.0);
  }
  let others = c.rgb * (vec3f(1.0) - screen);
  let spill = max(dot(c.rgb, screen) - max(others.r, max(others.g, others.b)), 0.0);
  return vec4f(c.rgb - screen * spill * U.despill, c.a * k);
}
`;

const LUMA_KEY_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let k = smoothstep(U.low, U.high, fx_luma(c.rgb));
  return vec4f(c.rgb, c.a * mix(k, 1.0 - k, U.invert));
}
`;

const BLEED_WGSL = `
fn F.solid(at: vec2f, reach: f32, inv_size: vec2f) -> bool {
  let step = inv_size * reach;
  for (var y = -1; y <= 1; y++) {
    for (var x = -1; x <= 1; x++) {
      if (x == 0 && y == 0) {
        continue;
      }
      if (sample_content(at + vec2f(f32(x), f32(y)) * step).a < 0.999) {
        return false;
      }
    }
  }
  return true;
}

fn F.run(uv: vec2f) -> vec4f {
  let c = sample_content(uv);
  if (U.shrink >= 0.0 || c.a <= 0.0) {
    return c;
  }
  let inv_size = 1.0 / nsh.size;
  if (c.a >= 0.999 && F.solid(uv, 2.0, inv_size)) {
    return c;
  }
  var color = c.rgb;
  var best = 200;
  for (var y = -4; y <= 4; y++) {
    let oy = f32(y) * inv_size.y;
    for (var x = -4; x <= 4; x++) {
      let away = x * x + y * y;
      if (away >= best) {
        continue;
      }
      let at = uv + vec2f(f32(x) * inv_size.x, oy);
      let s = sample_content(at);
      if (s.a < 0.999) {
        continue;
      }
      if (F.solid(at, 2.0, inv_size)) {
        color = s.rgb;
        best = away;
      } else if (away + 100 < best && F.solid(at, 1.0, inv_size)) {
        color = s.rgb;
        best = away + 100;
      }
    }
  }
  return vec4f(color, c.a);
}
`;

const CHOKE_WGSL = `
fn F.run(uv: vec2f) -> vec4f {
  let c = sample_content(uv);
  let r = abs(U.shrink) * nsh.scale;
  if (r <= 0.001) {
    return c;
  }
  let step = U.axis / (nsh.size * nsh.scale);
  let grow = U.shrink < 0.0;
  let whole = i32(floor(r));
  var inner = c.a;
  var outer = c.a;
  var donor = c;
  for (var i = 1; i <= i32(ceil(r)); i++) {
    let a = sample_content(uv - step * f32(i));
    let b = sample_content(uv + step * f32(i));
    if (grow) {
      outer = max(outer, max(a.a, b.a));
      if (a.a > donor.a) {
        donor = a;
      }
      if (b.a > donor.a) {
        donor = b;
      }
    } else {
      outer = min(outer, min(a.a, b.a));
    }
    if (i <= whole) {
      inner = outer;
    }
  }
  return vec4f(mix(donor.rgb, c.rgb, c.a), mix(inner, outer, fract(r)));
}
`;

const FEATHER_WGSL = `
fn F.run(uv: vec2f) -> vec4f {
  let c = sample_content(uv);
  let r = U.feather * nsh.scale;
  if (r <= 0.001) {
    return c;
  }
  let step = U.axis / (nsh.size * nsh.scale);
  let sigma = r * 0.5;
  let n = i32(ceil(r));
  let k = exp(-1.0 / (2.0 * sigma * sigma));
  let k2 = k * k;
  var sum = fx_premul(c);
  var weight = 1.0;
  var w = k;
  var dw = k2 * k;
  for (var i = 1; i <= n; i++) {
    let off = step * f32(i);
    sum += (fx_premul(sample_content(uv - off)) + fx_premul(sample_content(uv + off))) * w;
    weight += 2.0 * w;
    w *= dw;
    dw *= k2;
  }
  let alpha = sum.a / weight;
  if (c.a <= 0.0) {
    return vec4f(fx_unpremul(sum / weight).rgb, alpha);
  }
  return vec4f(c.rgb, alpha);
}
`;

const HALFTONE_SHAPES = ["circle", "square", "line"] as const;

type MeshWarpOptions = { columns: number; rows: number; offsets: readonly (readonly [number, number])[] };

type HalftoneOptions = {
  size?: number;
  spacing?: number;
  paper?: string;
  angle?: number;
  shape?: (typeof HALFTONE_SHAPES)[number];
  invert?: boolean;
  colorMode?: "source" | "solid";
  ink?: string;
};

function halftonePitch(size: number | undefined, spacing: number | undefined): number {
  if (size !== undefined && spacing !== undefined && size !== spacing) {
    throw new Error(`Fx.halftone: size and spacing are the same setting; give one, got ${size} and ${spacing}`);
  }
  return number("Fx.halftone", spacing !== undefined ? "spacing" : "size", spacing ?? size ?? 14, 2, 1000);
}

const BLUR_H_WGSL = `
fn F.run(uv: vec2f) -> vec4f {
  let r = U.radius;
  if (r <= 0.001) {
    return sample_content(uv);
  }
  let sigma = max(r * 0.5, 0.001);
  let inv = 1.0 / (2.0 * sigma * sigma);
  let step_x = r / 8.0 / max(nsh.size.x, 1.0);
  var sum = vec4f(0.0);
  var weight = 0.0;
  for (var i = -8; i <= 8; i++) {
    let d = f32(i) * (r / 8.0);
    let w = exp(-d * d * inv);
    sum += fx_premul(sample_content(uv + vec2f(f32(i) * step_x, 0.0))) * w;
    weight += w;
  }
  return fx_unpremul(sum / weight);
}
`;

const BLUR_V_WGSL = `
fn F.run(uv: vec2f) -> vec4f {
  let r = U.radius;
  if (r <= 0.001) {
    return sample_content(uv);
  }
  let sigma = max(r * 0.5, 0.001);
  let inv = 1.0 / (2.0 * sigma * sigma);
  let step_y = r / 8.0 / max(nsh.size.y, 1.0);
  var sum = vec4f(0.0);
  var weight = 0.0;
  for (var i = -8; i <= 8; i++) {
    let d = f32(i) * (r / 8.0);
    let w = exp(-d * d * inv);
    sum += fx_premul(sample_content(uv + vec2f(0.0, f32(i) * step_y))) * w;
    weight += w;
  }
  return fx_unpremul(sum / weight);
}
`;

const BRIGHTNESS_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  return vec4f(clamp(c.rgb * U.factor, vec3f(0.0), vec3f(1.0)), c.a);
}
`;

const CONTRAST_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  return vec4f(clamp((c.rgb - vec3f(0.5)) * U.factor + vec3f(0.5), vec3f(0.0), vec3f(1.0)), c.a);
}
`;

const SATURATE_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  return vec4f(clamp(mix(vec3f(fx_luma(c.rgb)), c.rgb, U.factor), vec3f(0.0), vec3f(1.0)), c.a);
}
`;

const HUE_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let a = U.degrees * 0.017453292519943295;
  let ca = cos(a);
  let sa = sin(a);
  let r = (0.213 + ca * 0.787 - sa * 0.213) * c.r + (0.715 - ca * 0.715 - sa * 0.715) * c.g + (0.072 - ca * 0.072 + sa * 0.928) * c.b;
  let g = (0.213 - ca * 0.213 + sa * 0.143) * c.r + (0.715 + ca * 0.285 + sa * 0.140) * c.g + (0.072 - ca * 0.072 - sa * 0.283) * c.b;
  let b = (0.213 - ca * 0.213 - sa * 0.787) * c.r + (0.715 - ca * 0.715 + sa * 0.715) * c.g + (0.072 + ca * 0.928 + sa * 0.072) * c.b;
  return vec4f(clamp(vec3f(r, g, b), vec3f(0.0), vec3f(1.0)), c.a);
}
`;

const GRAYSCALE_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  return vec4f(mix(c.rgb, vec3f(fx_luma(c.rgb)), U.amount), c.a);
}
`;

const SEPIA_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let s = vec3f(
    dot(c.rgb, vec3f(0.393, 0.769, 0.189)),
    dot(c.rgb, vec3f(0.349, 0.686, 0.168)),
    dot(c.rgb, vec3f(0.272, 0.534, 0.131)),
  );
  return vec4f(clamp(mix(c.rgb, s, U.amount), vec3f(0.0), vec3f(1.0)), c.a);
}
`;

const DISPLACE_WGSL = `
struct Uniforms { amount: vec2f }
fn shade(uv: vec2f) -> vec4f {
  let map = sample_map(uv);
  let push = clamp((map.rg * 255.0 - 128.0) / 127.0, vec2f(-1.0), vec2f(1.0)) * map.a;
  return sample_content(clamp(uv - push * uniforms.amount / nsh.size, vec2f(0.0), vec2f(1.0)));
}
`;

const LENS_WGSL = `
fn F.run(uv: vec2f) -> vec4f {
  let d = (uv - vec2f(0.5)) * nsh.size;
  let r2 = dot(d, d) / dot(nsh.size * 0.5, nsh.size * 0.5);
  let k = U.distortion;
  let factor = select(1.0 - k * r2, 1.0 / (1.0 + k * r2), k > 0.0);
  let p = uv - (uv - vec2f(0.5)) * (1.0 - factor);
  if (any(p < vec2f(0.0)) || any(p > vec2f(1.0))) {
    return vec4f(0.0);
  }
  return sample_content(p);
}
`;

const PINCH_WGSL = `
fn F.run(uv: vec2f) -> vec4f {
  let d = (uv - vec2f(0.5)) * nsh.size;
  let t = max(1.0 - length(d) / (0.5 * min(nsh.size.x, nsh.size.y)), 0.0);
  return sample_content(uv + (uv - vec2f(0.5)) * U.strength * t * t);
}
`;

const SHOCKWAVE_WGSL = `
fn F.run(uv: vec2f) -> vec4f {
  let pos = uv * nsh.size;
  let center = U.center * nsh.size;
  let delta = pos - center;
  let r = length(delta);
  let far = length(max(abs(center), abs(nsh.size - center)));
  let width = 0.15 * min(nsh.size.x, nsh.size.y);
  let t = (r - U.progress * far) / width;
  if (abs(t) >= 1.0) {
    return sample_content(uv);
  }
  let push = width * U.progress * (1.0 - U.progress) * sin(3.14159265 * t);
  return sample_content((pos - delta / max(r, 0.0001) * push) / nsh.size);
}
`;

const MAX_STOPS = 8;

function gradientMapSource(count: number): string {
  const segments = Array.from(
    { length: count - 1 },
    (_, index) => `  color = mix(color, U.stop${index + 1}.rgb, clamp(at - ${index}.0, 0.0, 1.0));`,
  );
  return `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let at = fx_luma(c.rgb) * ${count - 1}.0;
  var color = U.stop0.rgb;
${segments.join("\n")}
  return vec4f(color, c.a);
}
`;
}

const REPLACE_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let weight = 1.0 - smoothstep(U.tolerance, U.tolerance + 0.05, distance(c.rgb, U.source.rgb));
  return vec4f(clamp(c.rgb + (U.goal.rgb - U.source.rgb) * weight, vec3f(0.0), vec3f(1.0)), c.a);
}
`;

const CROSSHATCH_WGSL = `
fn F.stroke(along: f32, shift: f32) -> f32 {
  let away = abs(fract(along / U.spacing + shift + 0.5) - 0.5) * U.spacing;
  return clamp((U.spacing * 0.09 - away) * nsh.scale + 0.5, 0.0, 1.0);
}

fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let p = uv * nsh.size;
  let rise = (p.x + p.y) * 0.70710678;
  let fall = (p.x - p.y) * 0.70710678;
  let tone = fx_luma(c.rgb);
  var ink = 0.0;
  if (tone < 0.8) {
    ink = F.stroke(rise, 0.0);
  }
  if (tone < 0.6) {
    ink = max(ink, F.stroke(fall, 0.0));
  }
  if (tone < 0.4) {
    ink = max(ink, F.stroke(rise, 0.5));
  }
  if (tone < 0.2) {
    ink = max(ink, F.stroke(fall, 0.5));
  }
  return vec4f(vec3f(1.0 - ink), c.a);
}
`;

const KUWAHARA_WGSL = `
fn F.run(uv: vec2f) -> vec4f {
  let r = i32(U.radius);
  let inv_count = 1.0 / f32((r + 1) * (r + 1));
  let inv_size = 1.0 / nsh.size;
  var s0 = vec4f(0.0); var q0 = vec4f(0.0);
  var s1 = vec4f(0.0); var q1 = vec4f(0.0);
  var s2 = vec4f(0.0); var q2 = vec4f(0.0);
  var s3 = vec4f(0.0); var q3 = vec4f(0.0);
  for (var y = -r; y <= r; y++) {
    let top = y <= 0;
    let bot = y >= 0;
    let fy = f32(y) * inv_size.y;
    for (var x = -r; x <= r; x++) {
      let s = fx_premul(sample_content(uv + vec2f(f32(x) * inv_size.x, fy)));
      let s2v = s * s;
      let left = x <= 0;
      let right = x >= 0;
      if (top && left) { s0 += s; q0 += s2v; }
      if (top && right) { s1 += s; q1 += s2v; }
      if (bot && left) { s2 += s; q2 += s2v; }
      if (bot && right) { s3 += s; q3 += s2v; }
    }
  }
  var best = s0 * inv_count;
  var least = dot(max(q0 * inv_count - best * best, vec4f(0.0)), vec4f(1.0));
  let m1 = s1 * inv_count;
  let v1 = dot(max(q1 * inv_count - m1 * m1, vec4f(0.0)), vec4f(1.0));
  if (v1 < least) { least = v1; best = m1; }
  let m2 = s2 * inv_count;
  let v2 = dot(max(q2 * inv_count - m2 * m2, vec4f(0.0)), vec4f(1.0));
  if (v2 < least) { least = v2; best = m2; }
  let m3 = s3 * inv_count;
  let v3 = dot(max(q3 * inv_count - m3 * m3, vec4f(0.0)), vec4f(1.0));
  if (v3 < least) { best = m3; }
  return fx_unpremul(best);
}
`;

const ASCII_GLYPHS = [
  "..... ..... ..... ..... .....",
  "..... ..... ..... ..... ..#..",
  "..... ..#.. ..... ..#.. .....",
  "..... ..... .###. ..... .....",
  "..... ..#.. .###. ..#.. .....",
  "..... .###. ..... .###. .....",
  "#...# .#.#. ..#.. .#.#. #...#",
  ".#.#. ##### .#.#. ##### .#.#.",
  "##..# ##.#. ..#.. .#.## #..##",
  ".###. #.#.# #.### #.... .####",
].map((rows) => [...rows.replaceAll(" ", "")].reduce((bits, dot, index) => (dot === "#" ? bits | (1 << index) : bits), 0));

const ASCII_WGSL = `
fn F.run(uv: vec2f) -> vec4f {
  var glyphs = array<u32, ${ASCII_GLYPHS.length}>(${ASCII_GLYPHS.map((bits) => `${bits}u`).join(", ")});
  let at = uv * nsh.size / U.cell;
  let corner = floor(at);
  let dot5 = vec2u((at - corner) * 6.0);
  if (dot5.x > 4u || dot5.y > 4u) {
    return vec4f(0.0);
  }
  let cell_uv = U.cell / nsh.size;
  var sum = vec4f(0.0);
  for (var y = 0; y < 4; y++) {
    for (var x = 0; x < 4; x++) {
      sum += fx_premul(sample_content((corner + (vec2f(f32(x), f32(y)) + vec2f(0.5)) * 0.25) * cell_uv));
    }
  }
  let mean = fx_unpremul(sum / 16.0);
  let glyph = glyphs[min(u32(fx_luma(mean.rgb) * ${ASCII_GLYPHS.length}.0), ${ASCII_GLYPHS.length - 1}u)];
  return vec4f(mean.rgb, mean.a * f32((glyph >> (dot5.y * 5u + dot5.x)) & 1u));
}
`;

const INVERT_WGSL = `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  return vec4f(mix(c.rgb, vec3f(1.0) - c.rgb, U.amount), c.a);
}
`;

const BOIL_WGSL = `
fn F.slice(p: vec2f, k: f32) -> f32 {
  return fx_vnoise(p + vec2f((k % 97.0) * 13.0, (k % 89.0) * 7.0));
}

fn F.noise(p: vec2f) -> f32 {
  let t = U.frame / U.fps * U.speed;
  let k = floor(t);
  let f = t - k;
  return mix(F.slice(p, k), F.slice(p, k + 1.0), f * f * (3.0 - 2.0 * f));
}

fn F.push(uv: vec2f) -> vec2f {
  let p = uv * nsh.size / U.size + U.offset;
  return (vec2f(F.noise(p), F.noise(p + vec2f(19.0, 47.0))) * 2.0 - vec2f(1.0)) * U.amount / nsh.size;
}
`;

const TURBULENT_WGSL = `${BOIL_WGSL}
fn F.run(uv: vec2f) -> vec4f {
  return sample_content(uv + F.push(uv));
}
`;

const ROUGHEN_WGSL = `${BOIL_WGSL}
fn F.run(uv: vec2f) -> vec4f {
  let here = sample_content(uv);
  let pushed = sample_content(uv + F.push(uv));
  if (pushed.a <= here.a) {
    return vec4f(here.rgb, pushed.a);
  }
  return pushed;
}
`;

function boil(who: string, functions: string, amount: number, size: number, seed: number, speed: number): Effect {
  const hash = hashSeed(integer(who, "seed", seed, 0, 100000));
  return wgsl("head", functions, [
    field("amount", "f32", amount),
    field("size", "f32", size),
    field("offset", "vec2f", [hash % 509, (hash >>> 16) % 503]),
    field("speed", "f32", speed),
  ]);
}

function morphWgsl(axis: string, keep: "<" | ">", result: string): string {
  return `
fn F.run(uv: vec2f) -> vec4f {
  let here = sample_content(uv);
  var best = here;
  for (var i = 1; i <= i32(ceil(U.radius)); i++) {
    let offset = ${axis} * min(f32(i), U.radius) / nsh.size;
    let after = sample_content(uv + offset);
    if (after.a ${keep} best.a) {
      best = after;
    }
    let before = sample_content(uv - offset);
    if (before.a ${keep} best.a) {
      best = before;
    }
  }
  return ${result};
}
`;
}

const MAX_REACH = 64;

function morph(who: string, radius: number, keep: "<" | ">", result: string): Effect {
  const r = number(who, "radius", radius, 0, MAX_REACH);
  const steps = ["vec2f(1.0, 0.0)", "vec2f(0.0, 1.0)"].map((axis) => ({
    kind: "head" as const,
    functions: morphWgsl(axis, keep, result),
    fields: [field("radius", "f32", r)],
  }));
  return { steps };
}

const NEAR_WGSL = `
fn F.near(uv: vec2f, center_alpha: f32) -> f32 {
  let reach = i32(ceil(U.width)) + 1;
  let inv_size = 1.0 / nsh.size;
  var peak = center_alpha * F.weight(0.0);
  for (var r = 1; r <= reach; r++) {
    let w0 = F.weight(f32(r));
    if (w0 <= peak) {
      break;
    }
    let rx = f32(r) * inv_size.x;
    let ry = f32(r) * inv_size.y;
    peak = max(
      peak,
      max(
        max(sample_content(uv + vec2f(0.0, -ry)).a, sample_content(uv + vec2f(0.0, ry)).a),
        max(sample_content(uv + vec2f(-rx, 0.0)).a, sample_content(uv + vec2f(rx, 0.0)).a),
      ) * w0,
    );
    if (w0 <= peak) {
      break;
    }
    let r2 = r * r;
    for (var i = 1; i <= r; i++) {
      let w = F.weight(sqrt(f32(r2 + i * i)));
      if (w <= peak) {
        break;
      }
      let ix = f32(i) * inv_size.x;
      let iy = f32(i) * inv_size.y;
      var a = max(
        max(sample_content(uv + vec2f(ix, -ry)).a, sample_content(uv + vec2f(-ix, -ry)).a),
        max(sample_content(uv + vec2f(ix, ry)).a, sample_content(uv + vec2f(-ix, ry)).a),
      );
      if (i < r) {
        a = max(
          a,
          max(
            max(sample_content(uv + vec2f(-rx, iy)).a, sample_content(uv + vec2f(-rx, -iy)).a),
            max(sample_content(uv + vec2f(rx, iy)).a, sample_content(uv + vec2f(rx, -iy)).a),
          ),
        );
      }
      peak = max(peak, a * w);
    }
  }
  return peak;
}

fn F.under(c: vec4f, cover: f32) -> vec4f {
  let below = U.color.a * cover * (1.0 - c.a);
  return fx_unpremul(vec4f(c.rgb * c.a + U.color.rgb * below, c.a + below));
}
`;

const OUTLINE_WGSL = `${NEAR_WGSL}
fn F.weight(distance: f32) -> f32 {
  return clamp(U.width + 1.0 - distance, 0.0, 1.0);
}

fn F.run(uv: vec2f) -> vec4f {
  let c = sample_content(uv);
  if (c.a >= 1.0 || U.width <= 0.0 || U.color.a <= 0.0) {
    return c;
  }
  return F.under(c, F.near(uv, c.a));
}
`;

const EDGE_GLOW_WGSL = `${NEAR_WGSL}
fn F.weight(distance: f32) -> f32 {
  let left = max(1.0 - distance / U.width, 0.0);
  return left * left;
}

fn F.run(uv: vec2f) -> vec4f {
  let c = sample_content(uv);
  if (c.a >= 1.0 || U.width <= 0.0 || U.color.a <= 0.0) {
    return c;
  }
  return F.under(c, F.near(uv, c.a));
}
`;

function around(who: string, functions: string, width: number, color: string): Effect {
  return wgsl("head", functions, [
    field("width", "f32", number(who, "width", width, 0, MAX_REACH)),
    field("color", "vec4f", colorOf(who, "color", color)),
  ]);
}

function withSplitFields(source: string): string {
  const fields = "fx_split: f32, fx_split_side: f32,";
  const code = blankWgslComments(source);
  const edits: { from: number; to: number; text: string }[] = [];
  const entry = /\bfn\s+shade\b/.exec(code);
  if (entry) {
    const end = entry.index + entry[0].length;
    edits.push({ from: end - "shade".length, to: end, text: "fx_custom" });
  }
  const struct = /\bstruct\s+Uniforms\s*\{/.exec(code);
  if (struct) {
    const end = struct.index + struct[0].length;
    edits.push({ from: end, to: end, text: ` ${fields}` });
  }
  const renamed = edits
    .sort((a, b) => b.from - a.from)
    .reduce((text, edit) => text.slice(0, edit.from) + edit.text + text.slice(edit.to), source);
  return struct ? renamed : `${renamed}\nstruct Uniforms { ${fields} }`;
}

function mapOf(who: string, map: unknown): () => JSX.Element {
  if (typeof map !== "function") {
    throw new Error(`${who}: map must be a component function such as () => <Img src={picture} />, got ${String(map)}`);
  }
  return map as () => JSX.Element;
}

const WGSL_IDENT = /^[A-Za-z_][A-Za-z0-9_]*$/;

function namedMapsOf(who: string, maps: unknown): readonly NamedMap[] {
  if (typeof maps !== "object" || maps === null || Array.isArray(maps)) {
    throw new Error(`${who}: maps must be an object mapping names to component functions, got ${String(maps)}`);
  }
  const names = Object.keys(maps).sort();
  if (names.length < 1 || names.length > 3) {
    throw new Error(`${who}: maps takes 1 to 3 named pictures, got ${names.length}`);
  }
  const record = maps as Record<string, unknown>;
  return names.map((name) => {
    if (!WGSL_IDENT.test(name)) {
      throw new Error(`${who}: maps name "${name}" is not a valid WGSL identifier`);
    }
    if (name === "content" || name === "map") {
      throw new Error(`${who}: maps name "${name}" is reserved`);
    }
    const value = record[name];
    if (typeof value !== "function") {
      throw new Error(`${who}: maps["${name}"] must be a component function, got ${String(value)}`);
    }
    return [name, value as () => JSX.Element] as const;
  });
}

function stacked(step: ProgramStep): boolean {
  return step.map !== undefined && step.band === undefined;
}

function programSource(step: ProgramStep, source = step.source): string {
  if (step.maps !== undefined) {
    return step.maps.length === 1
      ? stackedProgram(source, step.maps[0][0])
      : tiledProgram(source, step.maps.map(([name]) => name));
  }
  if (stacked(step)) return stackedProgram(source);
  if (step.band !== undefined) return bandedProgram(source);
  return source;
}

function keyOf(step: ShaderStep | ProgramStep): string {
  if (step.kind !== "program") return step.functions;
  if (step.band !== undefined) return step.band.key;
  return step.maps !== undefined ? `${step.maps.map(([name]) => name).join(",")}\0${step.source}` : step.source;
}

function programPass(step: ProgramStep, index: number, hasSplit: boolean): ShaderPass {
  let source = step.source;
  if (hasSplit) {
    source = withSplitFields(source);
    source += `
fn shade(uv: vec2f) -> vec4f {
  let fx_active = select(uv.x >= uniforms.fx_split, uv.x < uniforms.fx_split, uniforms.fx_split_side < 0.5);
  if (!fx_active) { return sample_content(uv); }
  return fx_custom(uv);
}`;
  }
  return {
    kind: "shader",
    source: programSource(step, source),
    map: step.map,
    maps: step.maps,
    band: step.band,
    slots: [{ index, functions: keyOf(step) }],
    usesTime: false,
    usesRate: false,
  };
}

export const Fx = {
  custom({
    source,
    uniforms = {},
    map,
    maps,
  }: {
    source: string;
    uniforms?: ProgramStep["uniforms"];
    map?: () => JSX.Element;
    maps?: Readonly<Record<string, () => JSX.Element>>;
  }): Effect {
    if (typeof source !== "string" || source.trim() === "") {
      throw new Error("Fx.custom: source must be a WGSL program with fn shade(uv: vec2f) -> vec4f");
    }
    if (map !== undefined && maps !== undefined) {
      throw new Error("Fx.custom: pass either map or maps, not both");
    }
    for (const [name, value] of Object.entries(uniforms)) {
      const animated = typeof value === "object" && value !== null && !Array.isArray(value);
      if (!animated) checkShaderValue(`Fx.custom: uniform "${name}"`, value);
    }
    const code = blankWgslComments(source);
    if (map === undefined && maps === undefined && /\bsample_map\b/.test(code) && !/\bfn\s+sample_map\b/.test(code)) {
      throw new Error("Fx.custom: sample_map needs a map");
    }
    if (maps !== undefined && /\bsample_map\b/.test(code) && !/\bfn\s+sample_map\b/.test(code)) {
      throw new Error("Fx.custom: maps uses sample_<name>, not sample_map");
    }
    return {
      steps: [
        {
          kind: "program",
          source,
          uniforms,
          map: map === undefined ? undefined : mapOf("Fx.custom", map),
          maps: maps === undefined ? undefined : namedMapsOf("Fx.custom", maps),
        },
      ],
    };
  },
  displace({ map, x = 20, y = 20 }: { map: () => JSX.Element; x?: number; y?: number }): Effect {
    const amount = [number("Fx.displace", "x", x, -4096, 4096), number("Fx.displace", "y", y, -4096, 4096)];
    return { steps: [{ kind: "program", source: DISPLACE_WGSL, uniforms: { amount }, map: mapOf("Fx.displace", map) }] };
  },
  turbulentDisplace({ amount = 20, size = 120, seed = 1, speed = 1 }: { amount?: number; size?: number; seed?: number; speed?: number } = {}): Effect {
    const who = "Fx.turbulentDisplace";
    return boil(who, TURBULENT_WGSL, number(who, "amount", amount, 0, 4096), number(who, "size", size, 1, 4096), seed, number(who, "speed", speed, 0, 100));
  },
  roughenEdges({ amount = 8, seed = 1 }: { amount?: number; seed?: number } = {}): Effect {
    const who = "Fx.roughenEdges";
    const reach = number(who, "amount", amount, 0, 256);
    return boil(who, ROUGHEN_WGSL, reach, Math.max(reach * 2, 4), seed, 1);
  },
  grow(radius: number = 4): Effect {
    return morph("Fx.grow", radius, ">", "best");
  },
  shrink(radius: number = 4): Effect {
    return morph("Fx.shrink", radius, "<", "vec4f(here.rgb, best.a)");
  },
  outline({ width = 8, color = "#ffffff" }: { width?: number; color?: string } = {}): Effect {
    return around("Fx.outline", OUTLINE_WGSL, width, color);
  },
  edgeGlow({ width = 24, color = "#ffffff" }: { width?: number; color?: string } = {}): Effect {
    return around("Fx.edgeGlow", EDGE_GLOW_WGSL, width, color);
  },
  blur(radius: number = 4): Effect {
    const r = number("Fx.blur", "radius", radius, 0, 500);
    const along = (functions: string, radius: number = r): ShaderStep => ({ kind: "head", functions, fields: [field("radius", "f32", radius)] });
    const spacing = (r * 3) / MAX_BLUR_TAPS;
    const soften = spacing > 1 ? spacing : 0;
    const linear = ["vec2f(1.0, 0.0)", "vec2f(0.0, 1.0)"].flatMap((axis) => {
      const functions = gaussWgsl(axis);
      return [soften, r].map((radius): ShaderStep => ({ ...along(functions, radius), light: functions }));
    });
    return css(`blur(${r}px)`, [along(BLUR_H_WGSL), along(BLUR_V_WGSL)], linear);
  },
  directionalBlur(radius: number = 24, { angle = 0 }: { angle?: number } = {}): Effect {
    const r = number("Fx.directionalBlur", "radius", radius, 0, 500);
    const degrees = number("Fx.directionalBlur", "angle", angle, -36000, 36000);
    return averaging(
      `${smearWgsl("F.smear")}
fn F.run(uv: vec2f) -> vec4f {
  if (U.radius <= 0.001) {
    return sample_content(uv);
  }
  let a = U.angle * 0.017453292519943295;
  return F.smear(uv, vec2f(cos(a), sin(a)) * U.radius / nsh.size);
}
`,
      [field("radius", "f32", r), field("angle", "f32", degrees)],
    );
  },
  brightness(factor: number = 1.2): Effect {
    const v = number("Fx.brightness", "factor", factor, 0, 10);
    return css(`brightness(${v})`, [{ kind: "color", functions: BRIGHTNESS_WGSL, fields: [field("factor", "f32", v)] }]);
  },
  contrast(factor: number = 1.2): Effect {
    const v = number("Fx.contrast", "factor", factor, 0, 10);
    return css(`contrast(${v})`, [{ kind: "color", functions: CONTRAST_WGSL, fields: [field("factor", "f32", v)] }]);
  },
  saturate(factor: number = 1.4): Effect {
    const v = number("Fx.saturate", "factor", factor, 0, 10);
    return css(`saturate(${v})`, [{ kind: "color", functions: SATURATE_WGSL, fields: [field("factor", "f32", v)] }]);
  },
  hue(degrees: number = 90): Effect {
    const v = number("Fx.hue", "degrees", degrees, -36000, 36000);
    return css(`hue-rotate(${v}deg)`, [{ kind: "color", functions: HUE_WGSL, fields: [field("degrees", "f32", v)] }]);
  },
  grayscale(amount: number = 1): Effect {
    const v = number("Fx.grayscale", "amount", amount, 0, 1);
    return css(`grayscale(${v})`, [{ kind: "color", functions: GRAYSCALE_WGSL, fields: [field("amount", "f32", v)] }]);
  },
  sepia(amount: number = 1): Effect {
    const v = number("Fx.sepia", "amount", amount, 0, 1);
    return css(`sepia(${v})`, [{ kind: "color", functions: SEPIA_WGSL, fields: [field("amount", "f32", v)] }]);
  },
  invert(amount: number = 1): Effect {
    const v = number("Fx.invert", "amount", amount, 0, 1);
    return css(`invert(${v})`, [{ kind: "color", functions: INVERT_WGSL, fields: [field("amount", "f32", v)] }]);
  },
  tint({ color = "#ff8a3d", amount = 0.6 }: { color?: string; amount?: number } = {}): Effect {
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let toned = U.color.rgb * fx_luma(c.rgb);
  return vec4f(mix(c.rgb, toned, U.amount), c.a);
}
`,
      [field("color", "vec4f", colorOf("Fx.tint", "color", color)), field("amount", "f32", number("Fx.tint", "amount", amount, 0, 1))],
    );
  },
  duotone({ dark = "#1b0b3b", light = "#ffd27a", amount = 1 }: { dark?: string; light?: string; amount?: number } = {}): Effect {
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let mapped = mix(U.dark.rgb, U.light.rgb, fx_luma(c.rgb));
  return vec4f(mix(c.rgb, mapped, U.amount), c.a);
}
`,
      [
        field("dark", "vec4f", colorOf("Fx.duotone", "dark", dark)),
        field("light", "vec4f", colorOf("Fx.duotone", "light", light)),
        field("amount", "f32", number("Fx.duotone", "amount", amount, 0, 1)),
      ],
    );
  },
  gradientMap(colors: readonly string[]): Effect {
    if (!Array.isArray(colors) || colors.length < 2 || colors.length > MAX_STOPS) {
      throw new Error(`Fx.gradientMap: colors takes from 2 to ${MAX_STOPS} CSS colors, got ${String(colors)}`);
    }
    const stops = colors.map((color, index) => field(`stop${index}`, "vec4f", colorOf("Fx.gradientMap", "colors", color)));
    return wgsl("color", gradientMapSource(colors.length), stops);
  },
  colorReplace({ from, to, tolerance = 0.15 }: { from: string; to: string; tolerance?: number }): Effect {
    return wgsl("color", REPLACE_WGSL, [
      field("source", "vec4f", colorOf("Fx.colorReplace", "from", from)),
      field("goal", "vec4f", colorOf("Fx.colorReplace", "to", to)),
      field("tolerance", "f32", number("Fx.colorReplace", "tolerance", tolerance, 0, 1)),
    ]);
  },
  crosshatch(spacing: number = 8): Effect {
    return wgsl("color", CROSSHATCH_WGSL, [field("spacing", "f32", number("Fx.crosshatch", "spacing", spacing, 3, 1000))]);
  },
  kuwahara(radius: number = 4): Effect {
    return wgsl("head", KUWAHARA_WGSL, [field("radius", "f32", integer("Fx.kuwahara", "radius", radius, 0, 8))]);
  },
  ascii({ cell = 10 }: { cell?: number } = {}): Effect {
    return wgsl("head", ASCII_WGSL, [field("cell", "f32", number("Fx.ascii", "cell", cell, 6, 200))]);
  },
  temperature(amount: number = 0.3): Effect {
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let warm = vec3f(1.0 + 0.25 * U.amount, 1.0 + 0.04 * U.amount, 1.0 - 0.25 * U.amount);
  return vec4f(clamp(c.rgb * warm, vec3f(0.0), vec3f(1.0)), c.a);
}
`,
      [field("amount", "f32", number("Fx.temperature", "amount", amount, -1, 1))],
    );
  },
  vignette({ strength = 0.6, radius = 0.55, softness = 0.45 }: { strength?: number; radius?: number; softness?: number } = {}): Effect {
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let aspect = nsh.size.x / nsh.size.y;
  let p = (uv - vec2f(0.5)) * vec2f(aspect, 1.0);
  let d = length(p) / sqrt(0.25 * (aspect * aspect + 1.0));
  let k = smoothstep(U.radius, U.radius + U.softness, d);
  return vec4f(c.rgb * (1.0 - U.strength * k), c.a);
}
`,
      [
        field("strength", "f32", number("Fx.vignette", "strength", strength, 0, 1)),
        field("radius", "f32", number("Fx.vignette", "radius", radius, 0, 2)),
        field("softness", "f32", number("Fx.vignette", "softness", softness, 0.001, 2)),
      ],
    );
  },
  chromaKey({ color = "#00ff00", tolerance = 0.15, softness = 0.1 }: { color?: string; tolerance?: number; softness?: number } = {}): Effect {
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let k = smoothstep(U.tolerance, U.tolerance + U.softness, distance(c.rgb, U.color.rgb));
  return vec4f(c.rgb, c.a * k);
}
`,
      [
        field("color", "vec4f", colorOf("Fx.chromaKey", "color", color)),
        field("tolerance", "f32", number("Fx.chromaKey", "tolerance", tolerance, 0, 1)),
        field("softness", "f32", number("Fx.chromaKey", "softness", softness, 0.001, 1)),
      ],
    );
  },
  key({ color = "#00ff00", tolerance = 0.15, softness = 0.1, despill = 1 }: { color?: string; tolerance?: number; softness?: number; despill?: number } = {}): Effect {
    return wgsl("color", KEY_WGSL, [
      field("color", "vec4f", colorOf("Fx.key", "color", color)),
      field("tolerance", "f32", number("Fx.key", "tolerance", tolerance, 0, 1)),
      field("softness", "f32", number("Fx.key", "softness", softness, 0.001, 1)),
      field("despill", "f32", number("Fx.key", "despill", despill, 0, 1)),
    ]);
  },
  lumaKey({ low = 0, high = 0.1, invert = false }: { low?: number; high?: number; invert?: boolean } = {}): Effect {
    const from = number("Fx.lumaKey", "low", low, 0, 1);
    const to = number("Fx.lumaKey", "high", high, 0, 1);
    if (!(to > from)) throw new Error(`Fx.lumaKey: high must be above low, got ${to} and ${from}`);
    return wgsl("color", LUMA_KEY_WGSL, [field("low", "f32", from), field("high", "f32", to), field("invert", "f32", invert ? 1 : 0)]);
  },
  matteChoke({ shrink = 0, feather = 0 }: { shrink?: number; feather?: number } = {}): Effect {
    const choke = number("Fx.matteChoke", "shrink", shrink, -32, 32);
    const soft = number("Fx.matteChoke", "feather", feather, 0, 32);
    const axes = [[1, 0], [0, 1]];
    return {
      steps: [
        { kind: "head", functions: BLEED_WGSL, fields: [field("shrink", "f32", choke)] },
        ...axes.map((axis): ShaderStep => ({ kind: "head", functions: CHOKE_WGSL, fields: [field("shrink", "f32", choke), field("axis", "vec2f", axis)] })),
        ...axes.map((axis): ShaderStep => ({ kind: "head", functions: FEATHER_WGSL, fields: [field("feather", "f32", soft), field("axis", "vec2f", axis)] })),
      ],
    };
  },
  posterize(levels: number = 6): Effect {
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let steps = U.steps - 1.0;
  return vec4f(floor(c.rgb * steps + vec3f(0.5)) / steps, c.a);
}
`,
      [field("steps", "f32", integer("Fx.posterize", "levels", levels, 2, 256))],
    );
  },
  dither({ levels = 4 }: { levels?: number } = {}): Effect {
    return wgsl(
      "color",
      `
fn F.bayer(p: vec2f) -> f32 {
  let x = u32(p.x) & 3u;
  let y = u32(p.y) & 3u;
  let a = x ^ y;
  let v = ((a & 1u) << 3u) | ((y & 1u) << 2u) | (a & 2u) | ((y & 2u) >> 1u);
  return (f32(v) + 0.5) / 16.0 - 0.5;
}

fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let steps = U.steps - 1.0;
  let pixel = floor(uv * nsh.size * nsh.scale);
  return vec4f(floor(c.rgb * steps + vec3f(0.5 + F.bayer(pixel))) / steps, c.a);
}
`,
      [field("steps", "f32", integer("Fx.dither", "levels", levels, 2, 256))],
    );
  },
  grain({ amount = 0.06, size = 1.5 }: { amount?: number; size?: number } = {}): Effect {
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let cell = floor(uv * nsh.size / U.size);
  let frame = floor(U.frame + 0.5) % 1013.0;
  let noise = fx_hash(cell + vec2f(frame * 0.37, frame * 0.61)) - 0.5;
  return vec4f(clamp(c.rgb + vec3f(noise * U.amount), vec3f(0.0), vec3f(1.0)), c.a);
}
`,
      [
        field("amount", "f32", number("Fx.grain", "amount", amount, 0, 1)),
        field("size", "f32", number("Fx.grain", "size", size, 0.5, 100)),
      ],
    );
  },
  scanlines({ opacity = 0.18, period = 3 }: { opacity?: number; period?: number } = {}): Effect {
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let wave = 0.5 + 0.5 * cos(6.2831853 * uv.y * nsh.size.y / U.period);
  return vec4f(c.rgb * (1.0 - U.opacity * (1.0 - wave)), c.a);
}
`,
      [
        field("opacity", "f32", number("Fx.scanlines", "opacity", opacity, 0, 1)),
        field("period", "f32", number("Fx.scanlines", "period", period, 1, 200)),
      ],
    );
  },
  lightLeak({ color = "#ff9a3c", intensity = 0.7, speed = 0.05, x = 0, y = 0.2, spread = 3 }: { color?: string; intensity?: number; speed?: number; x?: number; y?: number; spread?: number } = {}): Effect {
    return wgsl(
      "color",
      `${leakWgsl("F.leak")}
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let phase = 6.2831853 * U.speed * U.frame / U.fps;
  let origin = U.origin + vec2f(0.18 * sin(phase), 0.1 * cos(phase * 0.7));
  return vec4f(F.leak(c.rgb, uv, origin, U.color.rgb, U.intensity, U.spread), c.a);
}
`,
      [
        field("color", "vec4f", colorOf("Fx.lightLeak", "color", color)),
        field("intensity", "f32", number("Fx.lightLeak", "intensity", intensity, 0, 4)),
        field("speed", "f32", number("Fx.lightLeak", "speed", speed, -10, 10)),
        field("origin", "vec2f", [number("Fx.lightLeak", "x", x, -2, 3), number("Fx.lightLeak", "y", y, -2, 3)]),
        field("spread", "f32", number("Fx.lightLeak", "spread", spread, 0.01, 100)),
      ],
    );
  },
  wave({ amplitude = 10, wavelength = 220, speed = 0.4 }: { amplitude?: number; wavelength?: number; speed?: number } = {}): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let phase = 6.2831853 * U.speed * U.frame / U.fps;
  let offset = U.amplitude * sin(6.2831853 * uv.y * nsh.size.y / U.wavelength + phase) / nsh.size.x;
  return sample_content(vec2f(uv.x + offset, uv.y));
}
`,
      [
        field("amplitude", "f32", number("Fx.wave", "amplitude", amplitude, 0, 1000)),
        field("wavelength", "f32", number("Fx.wave", "wavelength", wavelength, 1, 100000)),
        field("speed", "f32", number("Fx.wave", "speed", speed, -100, 100)),
      ],
    );
  },
  ripple({ x = 0.5, y = 0.5, amplitude = 14, wavelength = 120, speed = 0.6, decay = 900 }: { x?: number; y?: number; amplitude?: number; wavelength?: number; speed?: number; decay?: number } = {}): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let pos = uv * nsh.size;
  let delta = pos - U.center * nsh.size;
  let r = length(delta);
  let dir = delta / max(r, 0.0001);
  let wave = sin(6.2831853 * (r / U.wavelength - U.speed * U.frame / U.fps));
  let ramp = smoothstep(0.0, 0.5 * U.wavelength, r);
  let shifted = pos - dir * (U.amplitude * wave * ramp * exp(-r / U.decay));
  return sample_content(shifted / nsh.size);
}
`,
      [
        field("center", "vec2f", [number("Fx.ripple", "x", x, -2, 3), number("Fx.ripple", "y", y, -2, 3)]),
        field("amplitude", "f32", number("Fx.ripple", "amplitude", amplitude, 0, 1000)),
        field("wavelength", "f32", number("Fx.ripple", "wavelength", wavelength, 1, 100000)),
        field("speed", "f32", number("Fx.ripple", "speed", speed, -100, 100)),
        field("decay", "f32", number("Fx.ripple", "decay", decay, 1, 100000)),
      ],
    );
  },
  swirl({ angle = 90, radius = 600, x = 0.5, y = 0.5 }: { angle?: number; radius?: number; x?: number; y?: number } = {}): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let center = U.center * nsh.size;
  let delta = uv * nsh.size - center;
  let k = clamp(1.0 - length(delta) / U.radius, 0.0, 1.0);
  let a = U.angle * k * k;
  let rotated = mat2x2<f32>(vec2f(cos(a), sin(a)), vec2f(-sin(a), cos(a))) * delta;
  return sample_content((center + rotated) / nsh.size);
}
`,
      [
        field("center", "vec2f", [number("Fx.swirl", "x", x, -2, 3), number("Fx.swirl", "y", y, -2, 3)]),
        field("angle", "f32", number("Fx.swirl", "angle", angle, -3600, 3600) * (Math.PI / 180)),
        field("radius", "f32", number("Fx.swirl", "radius", radius, 1, 100000)),
      ],
    );
  },
  fisheye(strength: number = 0.35): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let p = uv * 2.0 - vec2f(1.0);
  let k = 1.0 - U.strength * (1.0 - dot(p, p));
  return sample_content(p * k * 0.5 + vec2f(0.5));
}
`,
      [field("strength", "f32", number("Fx.fisheye", "strength", strength, 0, 1))],
    );
  },
  lens({ distortion = -0.2 }: { distortion?: number } = {}): Effect {
    return wgsl("head", LENS_WGSL, [field("distortion", "f32", number("Fx.lens", "distortion", distortion, -1, 1))]);
  },
  pinch(strength: number = 0.4): Effect {
    return wgsl("head", PINCH_WGSL, [field("strength", "f32", number("Fx.pinch", "strength", strength, -1, 1))]);
  },
  shockwave({ at = [0.5, 0.5], progress }: { at?: readonly [number, number]; progress: number }): Effect {
    if (!Array.isArray(at) || at.length !== 2) {
      throw new Error(`Fx.shockwave: at must be [x, y] as parts of the layer, got ${String(at)}`);
    }
    return wgsl("head", SHOCKWAVE_WGSL, [
      field("center", "vec2f", [number("Fx.shockwave", "at x", at[0], -2, 3), number("Fx.shockwave", "at y", at[1], -2, 3)]),
      field("progress", "f32", number("Fx.shockwave", "progress", progress, 0, 1)),
    ]);
  },
  pixelate(size: number = 16): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let cell = floor(uv * nsh.size / U.size);
  return sample_content((cell + vec2f(0.5)) * U.size / nsh.size);
}
`,
      [field("size", "f32", number("Fx.pixelate", "size", size, 1, 10000))],
    );
  },
  mirror(axis: "x" | "y" | "both" = "x"): Effect {
    if (axis !== "x" && axis !== "y" && axis !== "both") {
      throw new Error(`Fx.mirror: axis must be "x", "y" or "both", got ${String(axis)}`);
    }
    const fold = axis === "x" ? [1, 0] : axis === "y" ? [0, 1] : [1, 1];
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let folded = vec2f(0.5) - abs(uv - vec2f(0.5));
  return sample_content(mix(uv, folded, U.fold));
}
`,
      [field("fold", "vec2f", fold)],
    );
  },
  kaleidoscope({ segments = 6, rotation = 0 }: { segments?: number; rotation?: number } = {}): Effect {
    return wgsl(
      "head",
      `
fn F.fold(p: vec2f) -> vec2f {
  return 1.0 - abs(1.0 - fract(p * 0.5) * 2.0);
}

fn F.run(uv: vec2f) -> vec4f {
  let aspect = nsh.size.x / nsh.size.y;
  let p = (uv - vec2f(0.5)) * vec2f(aspect, 1.0);
  let segment = 6.2831853 / U.segments;
  var a = atan2(p.y, p.x) + U.rotation;
  a = a - segment * floor(a / segment);
  a = abs(a - segment * 0.5);
  let q = vec2f(cos(a), sin(a)) * length(p);
  return sample_content(F.fold(q / vec2f(aspect, 1.0) + vec2f(0.5)));
}
`,
      [
        field("segments", "f32", integer("Fx.kaleidoscope", "segments", segments, 2, 64)),
        field("rotation", "f32", number("Fx.kaleidoscope", "rotation", rotation, -3600, 3600) * (Math.PI / 180)),
      ],
    );
  },
  glitch({ amount = 0.12, shift = 0.02, split = 0.006, bands = 40 }: { amount?: number; shift?: number; split?: number; bands?: number } = {}): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let frame = floor(U.frame + 0.5) % 997.0;
  let band = floor(uv.y * U.bands);
  let live = step(1.0 - U.amount, fx_hash(vec2f(band, frame)));
  let offset = (fx_hash(vec2f(band + 5.0, frame)) * 2.0 - 1.0) * U.shift * live;
  let split = U.split * live;
  let x = uv.x + offset;
  let r = sample_content(vec2f(x + split, uv.y)).r;
  let g = sample_content(vec2f(x, uv.y));
  let b = sample_content(vec2f(x - split, uv.y)).b;
  return vec4f(r, g.g, b, g.a);
}
`,
      [
        field("amount", "f32", number("Fx.glitch", "amount", amount, 0, 1)),
        field("shift", "f32", number("Fx.glitch", "shift", shift, 0, 1)),
        field("split", "f32", number("Fx.glitch", "split", split, 0, 1)),
        field("bands", "f32", integer("Fx.glitch", "bands", bands, 1, 1000)),
      ],
    );
  },
  chromaticAberration(amount: number = 4): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let offset = (uv - vec2f(0.5)) * 2.0 * U.amount / nsh.size;
  let r = fx_premul(sample_content(uv + offset));
  let g = fx_premul(sample_content(uv));
  let b = fx_premul(sample_content(uv - offset));
  return fx_unpremul(vec4f(r.r, g.g, b.b, max(g.a, max(r.a, b.a))));
}
`,
      [field("amount", "f32", number("Fx.chromaticAberration", "amount", amount, 0, 1000))],
    );
  },
  halftone({ size, spacing, paper = "#ffffff", angle = 0, shape = "circle", invert = false, colorMode = "source", ink = "#000000" }: HalftoneOptions = {}): Effect {
    if (!HALFTONE_SHAPES.includes(shape)) {
      throw new Error(`Fx.halftone: shape must be "circle", "square" or "line", got ${String(shape)}`);
    }
    if (colorMode !== "source" && colorMode !== "solid") {
      throw new Error(`Fx.halftone: colorMode must be "source" or "solid", got ${String(colorMode)}`);
    }
    if (typeof invert !== "boolean") throw new Error(`Fx.halftone: invert must be true or false, got ${String(invert)}`);
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let co = cos(U.angle);
  let si = sin(U.angle);
  let p = uv * nsh.size;
  let grid = vec2f(co * p.x + si * p.y, -si * p.x + co * p.y) / U.size;
  let cell = floor(grid);
  let centre = (cell + vec2f(0.5)) * U.size;
  let picked = sample_content(vec2f(co * centre.x - si * centre.y, si * centre.x + co * centre.y) / nsh.size);
  let tone = clamp(1.0 - fx_luma(picked.rgb), 0.0, 1.0);
  let amount = mix(tone, 1.0 - tone, U.invert);
  let f = fract(grid) - vec2f(0.5);
  var d = length(f);
  var radius = 0.5 * sqrt(amount);
  if (U.shape == 1.0) {
    d = max(abs(f.x), abs(f.y));
  } else if (U.shape == 2.0) {
    d = abs(f.y);
    radius = 0.5 * amount;
  }
  let pixel = 1.0 / (U.size * nsh.scale);
  let dot = 1.0 - smoothstep(radius - pixel, radius + pixel, d);
  let color = mix(picked.rgb, U.ink.rgb, U.solid);
  return vec4f(mix(U.paper.rgb, color, dot), picked.a);
}
`,
      [
        field("size", "f32", halftonePitch(size, spacing)),
        field("paper", "vec4f", colorOf("Fx.halftone", "paper", paper)),
        field("ink", "vec4f", colorOf("Fx.halftone", "ink", ink)),
        field("angle", "f32", number("Fx.halftone", "angle", angle, -3600, 3600) * (Math.PI / 180)),
        field("shape", "f32", HALFTONE_SHAPES.indexOf(shape)),
        field("invert", "f32", invert ? 1 : 0),
        field("solid", "f32", colorMode === "solid" ? 1 : 0),
      ],
    );
  },
  meshWarp({ columns, rows, offsets }: MeshWarpOptions): Effect {
    const across = integer("Fx.meshWarp", "columns", columns, 1, 8);
    const down = integer("Fx.meshWarp", "rows", rows, 1, 8);
    return wgsl("head", meshWarpSource(across, down), meshOffsets(across, down, offsets));
  },
  crt({ curvature = 0.12, scanlines = 0.2, vignette = 0.5 }: { curvature?: number; scanlines?: number; vignette?: number } = {}): Effect {
    const barrel = `
fn F.run(uv: vec2f) -> vec4f {
  let p = uv * 2.0 - vec2f(1.0);
  let src = p * (1.0 + U.curvature * dot(p, p)) * 0.5 + vec2f(0.5);
  if (any(src < vec2f(0.0)) || any(src > vec2f(1.0))) {
    return vec4f(0.0, 0.0, 0.0, 1.0);
  }
  return sample_content(src);
}
`;
    const curve = number("Fx.crt", "curvature", curvature, 0, 1);
    const lines = Fx.scanlines({ opacity: scanlines, period: 3 }).steps[0];
    const corner = Fx.vignette({ strength: vignette, radius: 0.5, softness: 0.5 }).steps[0];
    return {
      steps: [{ kind: "head", functions: barrel, fields: [field("curvature", "f32", curve)] }, lines, corner],
    };
  },
  vhs({ burst = 0.08, jitter = 10, bleed = 1.5 }: { burst?: number; jitter?: number; bleed?: number } = {}): Effect {
    const head = wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let frame = floor(U.frame + 0.5) % 997.0;
  let line = floor(uv.y * nsh.size.y);
  let live = step(1.0 - U.burst, fx_hash(vec2f(floor(line / 6.0), frame)));
  let offset = (fx_hash(vec2f(line, frame * 3.0)) - 0.5) * U.jitter * live / nsh.size.x;
  let x = uv.x + offset;
  let spread = U.bleed / nsh.size.x;
  let r = sample_content(vec2f(x + spread, uv.y)).r;
  let g = sample_content(vec2f(x, uv.y));
  let b = sample_content(vec2f(x - spread, uv.y)).b;
  return vec4f(r, g.g, b, g.a);
}
`,
      [
        field("burst", "f32", number("Fx.vhs", "burst", burst, 0, 1)),
        field("jitter", "f32", number("Fx.vhs", "jitter", jitter, 0, 500)),
        field("bleed", "f32", number("Fx.vhs", "bleed", bleed, 0, 100)),
      ],
    );
    return { steps: [...head.steps, ...Fx.scanlines({ opacity: 0.1, period: 2 }).steps, ...Fx.grain({ amount: 0.06, size: 1.5 }).steps] };
  },
  edge({ amount = 0.8 }: { amount?: number } = {}): Effect {
    return wgsl(
      "head",
      `
fn F.lum(p: vec2f) -> f32 {
  let s = sample_content(p);
  return fx_luma(s.rgb) * s.a;
}

fn F.run(uv: vec2f) -> vec4f {
  let t = 1.0 / nsh.size;
  let tl = F.lum(uv + vec2f(-t.x, -t.y));
  let tc = F.lum(uv + vec2f(0.0, -t.y));
  let tr = F.lum(uv + vec2f(t.x, -t.y));
  let cl = F.lum(uv + vec2f(-t.x, 0.0));
  let cr = F.lum(uv + vec2f(t.x, 0.0));
  let bl = F.lum(uv + vec2f(-t.x, t.y));
  let bc = F.lum(uv + vec2f(0.0, t.y));
  let br = F.lum(uv + vec2f(t.x, t.y));
  let gx = (tr + 2.0 * cr + br) - (tl + 2.0 * cl + bl);
  let gy = (bl + 2.0 * bc + br) - (tl + 2.0 * tc + tr);
  let magnitude = clamp(length(vec2f(gx, gy)), 0.0, 1.0);
  let c = sample_content(uv);
  return vec4f(mix(c.rgb, vec3f(1.0), magnitude * U.amount), c.a);
}
`,
      [field("amount", "f32", number("Fx.edge", "amount", amount, 0, 1))],
    );
  },
  emboss({ strength = 1, angle = 135 }: { strength?: number; angle?: number } = {}): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let offset = vec2f(cos(U.angle), sin(U.angle)) * 1.5 / nsh.size;
  let ahead = sample_content(uv + offset);
  let behind = sample_content(uv - offset);
  let c = sample_content(uv);
  let relief = clamp(0.5 + U.strength * (fx_luma(ahead.rgb) * ahead.a - fx_luma(behind.rgb) * behind.a), 0.0, 1.0);
  return vec4f(vec3f(relief), c.a);
}
`,
      [
        field("strength", "f32", number("Fx.emboss", "strength", strength, 0, 10)),
        field("angle", "f32", number("Fx.emboss", "angle", angle, -3600, 3600) * (Math.PI / 180)),
      ],
    );
  },
  bloom({ intensity = 0.8, threshold = 0.6, radius = 14 }: { intensity?: number; threshold?: number; radius?: number } = {}): Effect {
    const functions = `
fn F.run(uv: vec2f) -> vec4f {
  let c = fx_premul(sample_content(uv));
  var glow = vec3f(0.0);
  for (var i = 0; i < 24; i++) {
    let fi = f32(i);
    let r = sqrt((fi + 0.5) / 24.0) * U.radius;
    let a = fi * 2.3999632;
    let s = sample_content(uv + vec2f(cos(a), sin(a)) * r / nsh.size);
    glow += max(s.rgb - vec3f(U.threshold), vec3f(0.0)) * s.a;
  }
  let g = glow / 24.0 * U.intensity;
  let a = clamp(c.a + max(g.r, max(g.g, g.b)) * (1.0 - c.a), 0.0, 1.0);
  return fx_unpremul(vec4f(min(c.rgb + g, vec3f(a)), a));
}
`;
    return averaging(
      functions,
      [
        field("intensity", "f32", number("Fx.bloom", "intensity", intensity, 0, 10)),
        field("threshold", "f32", number("Fx.bloom", "threshold", threshold, 0, 1)),
        field("radius", "f32", number("Fx.bloom", "radius", radius, 0, 1000)),
      ],
      functions.replace("vec3f(U.threshold)", "fx_decode(vec3f(U.threshold))"),
    );
  },
  sharpen(amount: number = 0.6): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let t = 1.0 / nsh.size;
  let c = fx_premul(sample_content(uv));
  let around = (fx_premul(sample_content(uv + vec2f(t.x, 0.0))) + fx_premul(sample_content(uv - vec2f(t.x, 0.0)))
    + fx_premul(sample_content(uv + vec2f(0.0, t.y))) + fx_premul(sample_content(uv - vec2f(0.0, t.y)))) * 0.25;
  let s = c + (c - around) * U.amount;
  let a = clamp(s.a, 0.0, 1.0);
  return fx_unpremul(vec4f(clamp(s.rgb, vec3f(0.0), vec3f(a)), a));
}
`,
      [field("amount", "f32", number("Fx.sharpen", "amount", amount, 0, 10))],
    );
  },
  zoomBlur({ strength = 0.2, x = 0.5, y = 0.5 }: { strength?: number; x?: number; y?: number } = {}): Effect {
    return averaging(
      `
fn F.run(uv: vec2f) -> vec4f {
  var sum = vec4f(0.0);
  for (var i = 0; i < 16; i++) {
    let t = f32(i) / 15.0;
    sum += fx_premul(sample_content(mix(uv, U.center, U.strength * t)));
  }
  return fx_unpremul(sum / 16.0);
}
`,
      [
        field("strength", "f32", number("Fx.zoomBlur", "strength", strength, 0, 1)),
        field("center", "vec2f", [number("Fx.zoomBlur", "x", x, -2, 3), number("Fx.zoomBlur", "y", y, -2, 3)]),
      ],
    );
  },
  lut({ cube, intensity = 1 }: { cube: string; intensity?: number }): Effect {
    return lutOf(cube)(number("Fx.lut", "intensity", intensity, 0, 1));
  },
  levels({ black = 0, white = 1, gamma = 1, outBlack = 0, outWhite = 1 }: { black?: number; white?: number; gamma?: number; outBlack?: number; outWhite?: number } = {}): Effect {
    const low = number("Fx.levels", "black", black, 0, 1);
    const high = number("Fx.levels", "white", white, 0, 1);
    if (!(high > low)) throw new Error(`Fx.levels: white must be above black, got ${high} and ${low}`);
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let v = clamp((c.rgb - vec3f(U.black)) / (U.white - U.black), vec3f(0.0), vec3f(1.0));
  let curved = select(vec3f(0.0), pow(max(v, vec3f(1e-8)), vec3f(1.0 / U.gamma)), v > vec3f(0.0));
  return vec4f(mix(vec3f(U.outBlack), vec3f(U.outWhite), curved), c.a);
}
`,
      [
        field("black", "f32", low),
        field("white", "f32", high),
        field("gamma", "f32", number("Fx.levels", "gamma", gamma, 0.01, 10)),
        field("outBlack", "f32", number("Fx.levels", "outBlack", outBlack, 0, 1)),
        field("outWhite", "f32", number("Fx.levels", "outWhite", outWhite, 0, 1)),
      ],
    );
  },
  cdl({ slope = [1, 1, 1], offset = [0, 0, 0], power = [1, 1, 1], saturation = 1 }: { slope?: Triple; offset?: Triple; power?: Triple; saturation?: number } = {}): Effect {
    return wgsl("color", CDL_WGSL, [
      field("slope", "vec4f", triple("Fx.cdl", "slope", slope, 0, 10)),
      field("offset", "vec4f", triple("Fx.cdl", "offset", offset, -1, 1)),
      field("power", "vec4f", triple("Fx.cdl", "power", power, 0.1, 10)),
      field("saturation", "f32", number("Fx.cdl", "saturation", saturation, 0, 4)),
    ]);
  },
  curves({ master, red, green, blue }: { master?: Curve; red?: Curve; green?: Curve; blue?: Curve } = {}): Effect {
    const table = curveTable(master, [["red", red], ["green", green], ["blue", blue]]);
    return solo(lutSource(table), [field("intensity", "f32", 1)]);
  },
  hsl({ hue = [0, 360], soft = 20, saturation = 0, lightness = 0, hueShift = 0 }: { hue?: CurvePoint; soft?: number; saturation?: number; lightness?: number; hueShift?: number } = {}): Effect {
    return wgsl("color", HSL_WGSL, [
      field("range", "vec2f", hueRange(hue)),
      field("soft", "f32", number("Fx.hsl", "soft", soft, 0, 180)),
      field("saturation", "f32", number("Fx.hsl", "saturation", saturation, -1, 1)),
      field("lightness", "f32", number("Fx.hsl", "lightness", lightness, -1, 1)),
      field("shift", "f32", number("Fx.hsl", "hueShift", hueShift, -180, 180)),
    ]);
  },
  vibrance({ amount = 0.5 }: { amount?: number } = {}): Effect {
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let saturation = max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
  let grey = vec3f(fx_luma(c.rgb));
  return vec4f(clamp(mix(grey, c.rgb, 1.0 + U.amount * (1.0 - saturation)), vec3f(0.0), vec3f(1.0)), c.a);
}
`,
      [field("amount", "f32", number("Fx.vibrance", "amount", amount, -1, 1))],
    );
  },
  tiltShift({ focus = 0.5, range = 0.15, blur = 8, angle = 0 }: { focus?: number; range?: number; blur?: number; angle?: number } = {}): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  let aspect = nsh.size.x / nsh.size.y;
  let across = vec2f(-sin(U.angle), cos(U.angle));
  let d = abs(dot((uv - vec2f(0.5, U.focus)) * vec2f(aspect, 1.0), across));
  let radius = U.blur * smoothstep(U.range, U.range + max(U.range, 0.05), d);
  if (radius <= 0.001) {
    return sample_content(uv);
  }
  let step = radius / nsh.size;
  var sum = vec4f(0.0);
  for (var i = 0; i < 24; i++) {
    let fi = f32(i);
    let r = sqrt((fi + 0.5) / 24.0);
    let a = fi * 2.3999632;
    sum += fx_premul(sample_content(uv + vec2f(cos(a), sin(a)) * r * step));
  }
  return fx_unpremul(sum / 24.0);
}
`,
      [
        field("focus", "f32", number("Fx.tiltShift", "focus", focus, -1, 2)),
        field("range", "f32", number("Fx.tiltShift", "range", range, 0, 2)),
        field("blur", "f32", number("Fx.tiltShift", "blur", blur, 0, 200)),
        field("angle", "f32", number("Fx.tiltShift", "angle", angle, -3600, 3600) * (Math.PI / 180)),
      ],
    );
  },
  lensBlur({ radius = 8, threshold = 0.8 }: { radius?: number; threshold?: number } = {}): Effect {
    return wgsl(
      "head",
      `
fn F.run(uv: vec2f) -> vec4f {
  var sum = vec4f(0.0);
  var total = 0.0;
  for (var i = 0; i < 32; i++) {
    let fi = f32(i);
    let r = sqrt((fi + 0.5) / 32.0) * U.radius;
    let a = fi * 2.3999632;
    let s = sample_content(uv + vec2f(cos(a), sin(a)) * r / nsh.size);
    let w = 1.0 + 6.0 * max(fx_luma(s.rgb) - U.threshold, 0.0) * s.a;
    sum += fx_premul(s) * w;
    total += w;
  }
  return fx_unpremul(sum / total);
}
`,
      [
        field("radius", "f32", number("Fx.lensBlur", "radius", radius, 0, 200)),
        field("threshold", "f32", number("Fx.lensBlur", "threshold", threshold, 0, 1)),
      ],
    );
  },
  filmGrain({ amount = 0.08, size = 1.5 }: { amount?: number; size?: number } = {}): Effect {
    return wgsl(
      "color",
      `
fn F.run(c: vec4f, uv: vec2f) -> vec4f {
  let frame = floor(U.frame + 0.5) % 1013.0;
  let p = uv * nsh.size / U.size;
  let shift = vec2f(frame * 17.31, frame * 9.73);
  let noise = fx_vnoise(p + shift) * 0.6 + fx_vnoise(p * 2.03 + shift.yx + vec2f(31.7)) * 0.4 - 0.5;
  let l = fx_luma(c.rgb);
  let weight = 4.0 * l * (1.0 - l);
  return vec4f(clamp(c.rgb + vec3f(noise * U.amount * weight), vec3f(0.0), vec3f(1.0)), c.a);
}
`,
      [
        field("amount", "f32", number("Fx.filmGrain", "amount", amount, 0, 1)),
        field("size", "f32", number("Fx.filmGrain", "size", size, 0.5, 100)),
      ],
    );
  },
  anamorphicFlare({ threshold = 0.75, intensity = 0.8, length = 0.35, color = "#7fb2ff" }: { threshold?: number; intensity?: number; length?: number; color?: string } = {}): Effect {
    return wgsl(
      "head",
      `
fn F.bright(p: vec2f) -> f32 {
  let s = sample_content(p);
  return max(fx_luma(s.rgb) - U.threshold, 0.0) * s.a;
}

fn F.run(uv: vec2f) -> vec4f {
  let c = fx_premul(sample_content(uv));
  let reach = U.length / 32.0;
  var streak = F.bright(uv);
  for (var i = 1; i <= 32; i++) {
    let t = f32(i) / 32.0;
    let w = (1.0 - t) * (1.0 - t);
    streak += (F.bright(uv + vec2f(f32(i) * reach, 0.0)) + F.bright(uv - vec2f(f32(i) * reach, 0.0))) * w;
  }
  let g = U.color.rgb * streak / 4.0 * U.intensity;
  let a = clamp(c.a + max(g.r, max(g.g, g.b)) * (1.0 - c.a), 0.0, 1.0);
  return fx_unpremul(vec4f(min(c.rgb + g, vec3f(a)), a));
}
`,
      [
        field("threshold", "f32", number("Fx.anamorphicFlare", "threshold", threshold, 0, 1)),
        field("intensity", "f32", number("Fx.anamorphicFlare", "intensity", intensity, 0, 10)),
        field("length", "f32", number("Fx.anamorphicFlare", "length", length, 0, 2)),
        field("color", "vec4f", colorOf("Fx.anamorphicFlare", "color", color)),
      ],
    );
  },
};


const UNIFORM_LIMIT = 4096;

const FIELD_LAYOUT: Record<FieldType, { readonly size: number; readonly align: number }> = {
  f32: { size: 4, align: 4 },
  vec2f: { size: 8, align: 8 },
  vec4f: { size: 16, align: 16 },
};

type Uniforms = Record<string, UniformInput>;

type Slot = { readonly index: number; readonly functions: string };

type ShaderPass = {
  readonly kind: "shader";
  readonly source: string;
  readonly slots: readonly Slot[];
  readonly usesTime: boolean;
  readonly usesRate: boolean;
  readonly map?: () => JSX.Element;
  readonly maps?: readonly NamedMap[];
  readonly band?: Band;
};

type CssPass = { readonly kind: "css"; readonly indices: readonly number[] };

type Pass = ShaderPass | CssPass;

function isEffect(value: unknown): value is Effect {
  return typeof value === "object" && value !== null && Array.isArray((value as { steps?: unknown }).steps);
}

function stepsOf(chain: readonly Effect[], forSplit = false, linear = false): EffectStep[] {
  if (!Array.isArray(chain)) throw new Error(`<Effects>: chain must be an array of effects, got ${String(chain)}`);
  return chain.flatMap((effect, item) => {
    if (!isEffect(effect)) throw new Error(`<Effects>: chain item ${item} is not an effect; build it with Fx, such as Fx.blur(4)`);
    return effect.steps.flatMap((step): readonly EffectStep[] => {
      if (step.kind !== "css") return [step];
      return (linear ? step.lightSteps : undefined) ?? (forSplit ? step.splitSteps : undefined) ?? [step];
    });
  });
}

function uniformBytes(types: readonly FieldType[]): number {
  let end = 0;
  for (const type of types) {
    const { size, align } = FIELD_LAYOUT[type];
    end = Math.ceil(end / align) * align + size;
  }
  return Math.ceil(end / 16) * 16;
}

function planPasses(steps: readonly EffectStep[], hasSplit = false): number[][] {
  const plan: number[][] = [];
  let group: number[] = [];
  let types: FieldType[] = [];
  let groupIsCss = false;
  let groupAlone = false;
  const overhead: FieldType[] = hasSplit ? ["f32", "f32", "f32", "f32"] : ["f32", "f32"];
  steps.forEach((step, index) => {
    const css = step.kind === "css";
    const stepTypes: FieldType[] = step.kind === "css" || step.kind === "program" ? [] : step.fields.map((item) => item.wgsl);
    const fits = uniformBytes([...types, ...stepTypes, ...overhead]) <= UNIFORM_LIMIT;
    if (group.length > 0 && (css !== groupIsCss || step.kind === "head" || step.kind === "program" || !fits || groupAlone)) {
      plan.push(group);
      group = [];
      types = [];
    }
    const bytes = uniformBytes([...types, ...stepTypes, ...overhead]);
    if (bytes > UNIFORM_LIMIT) {
      throw new Error(`<Effects>: chain step ${index} needs ${bytes} bytes of uniforms; a shader pass takes at most ${UNIFORM_LIMIT}`);
    }
    group.push(index);
    types.push(...stepTypes);
    groupIsCss = css;
    groupAlone = step.kind === "program" || (step.kind !== "css" && step.alone === true);
  });
  if (group.length > 0) plan.push(group);
  return plan;
}

function shaderPass(steps: readonly EffectStep[], indices: readonly number[], hasSplit = false, linear = false): ShaderPass {
  const only = steps[indices[0]];
  if (only.kind === "program") return programPass(only, indices[0], hasSplit);
  const declarations: string[] = [];
  const slots: Slot[] = [];
  let body = "";
  let lit = false;
  for (const index of indices) {
    const step = steps[index];
    if (step.kind === "css" || step.kind === "program") {
      throw new Error(`<Effects>: a css filter or a custom program cannot share a shader pass`);
    }
    const names = new Set(step.fields.map((item) => item.name));
    const light = linear ? step.light : undefined;
    lit ||= light !== undefined;
    body += (light ?? step.functions)
      .replace(/\bF\.(\w+)/g, (_match, name: string) => `fx${index}_${name}`)
      .replace(/\bsample_content\(/g, light === undefined ? "fx_sample(" : "fx_light(")
      .replace(/\bU\.(\w+)/g, (_match, name: string) => {
        if (name === "frame" || name === "fps") return `uniforms.${name}`;
        if (!names.has(name)) throw new Error(`<Effects>: an effect reads the uniform ${name}, which it does not declare`);
        return `uniforms.fx${index}_${name}`;
      });
    slots.push({ index, functions: step.functions });
    for (const item of step.fields) declarations.push(`  fx${index}_${item.name}: ${item.wgsl},`);
  }
  const usesTime = body.includes("uniforms.frame");
  const usesRate = body.includes("uniforms.fps");
  if (usesTime) declarations.push("  frame: f32,");
  if (usesRate) declarations.push("  fps: f32,");
  if (hasSplit) {
    declarations.push("  fx_split: f32,");
    declarations.push("  fx_split_side: f32,");
  }
  const struct = declarations.length > 0 ? `struct Uniforms {\n${declarations.join("\n")}\n}\n` : "";
  const first = indices[0];
  const lines: string[] = [];
  if (hasSplit) {
    const passThrough = lit
      ? "  if (!fx_active) { let orig = sample_content(uv); return vec4f(fx_encode(orig.rgb), orig.a); }"
      : "  if (!fx_active) { return sample_content(uv); }";
    lines.push(
      "  let fx_active = select(uv.x >= uniforms.fx_split, uv.x < uniforms.fx_split, uniforms.fx_split_side < 0.5);",
      passThrough,
    );
  }
  if (lit) {
    lines.push(`  let averaged = fx${first}_run(uv);`, "  var c = vec4f(fx_encode(averaged.rgb), averaged.a);");
  } else {
    lines.push(steps[first].kind === "head" ? `  var c = fx${first}_run(uv);` : "  var c = sample_content(uv);");
  }
  for (const index of indices) {
    if (steps[index].kind === "color") lines.push(`  c = fx${index}_run(c, uv);`);
  }
  const sampler = hasSplit ? SPLIT_SAMPLE : SAMPLE;
  const source = `${PRELUDE}\n${struct}${sampler}${lit ? LIGHT_SAMPLE : ""}\n${body}\nfn shade(uv: vec2f) -> vec4f {\n${lines.join("\n")}\n  return c;\n}\n`;
  return { kind: "shader", source, slots, usesTime, usesRate };
}

function passesOf(chain: readonly Effect[], time: AnimatedNode | undefined, hasSplit = false, linear = false): Pass[] {
  const steps = stepsOf(chain, hasSplit, linear);
  return planPasses(steps, hasSplit).map((indices): Pass => {
    if (steps[indices[0]].kind === "css") return { kind: "css", indices };
    const pass = shaderPass(steps, indices, hasSplit, linear);
    if (pass.usesTime && time === undefined) {
      throw new Error("<Effects>: a time-based effect must render inside a <Composition>");
    }
    return pass;
  });
}

function stepsAt(chain: readonly Effect[], count: number, hasSplit = false, linear = false): EffectStep[] {
  const steps = stepsOf(chain, hasSplit, linear);
  if (steps.length !== count) {
    throw new Error(`<Effects>: the chain changed from ${count} to ${steps.length} steps; keep the same effects in the same order`);
  }
  return steps;
}

function filterOf(chain: readonly Effect[], pass: CssPass, count: number, linear: boolean): string {
  const steps = stepsAt(chain, count, false, linear);
  return pass.indices
    .map((index) => {
      const step = steps[index];
      if (step.kind !== "css") {
        throw new Error(`<Effects>: chain step ${index} changed between frames; keep the same effects in the same order`);
      }
      return step.filter;
    })
    .join(" ");
}

type SplitSpec = { readonly split: number; readonly side: number };

function splitSideValue(value: EffectsSplitSide | undefined): number {
  const side = value ?? "right";
  if (side !== "right" && side !== "left") {
    throw new Error(`<Effects>: splitSide must be "right" or "left", got ${JSON.stringify(value)}`);
  }
  return side === "left" ? 0 : 1;
}

function splitSpecOf(
  split: number | (() => number | undefined) | undefined,
  splitSide: EffectsSplitSide | undefined,
): SplitSpec {
  const side = splitSideValue(splitSide);
  const resolved = typeof split === "function" ? split() : split;
  if (resolved === undefined) return { split: side < 0.5 ? 1 : 0, side };
  return { split: number("<Effects>", "split", resolved, 0, 1), side };
}

function uniformsOf(
  chain: readonly Effect[],
  pass: ShaderPass,
  time: AnimatedNode | undefined,
  fps: number,
  count: number,
  splitSpec?: SplitSpec,
  linear = false,
): Uniforms {
  const steps = stepsAt(chain, count, splitSpec !== undefined, linear);
  const uniforms: Uniforms = {};
  for (const slot of pass.slots) {
    const step = steps[slot.index];
    if (step.kind === "css" || keyOf(step) !== slot.functions) {
      throw new Error(`<Effects>: chain step ${slot.index} changed between frames; keep the same effects in the same order`);
    }
    if (step.kind === "program") Object.assign(uniforms, step.uniforms);
    else for (const item of step.fields) uniforms[`fx${slot.index}_${item.name}`] = item.value;
  }
  if (pass.usesTime && time !== undefined) uniforms.frame = time;
  if (pass.usesRate) uniforms.fps = fps;
  if (splitSpec !== undefined) {
    uniforms.fx_split = splitSpec.split;
    uniforms.fx_split_side = splitSpec.side;
  }
  return uniforms;
}

export type EffectsSplitSide = "right" | "left";

export type EffectsProps = {
  chain: readonly Effect[];
  split?: number | (() => number | undefined);
  splitSide?: EffectsSplitSide;
  linear?: boolean;
  style?: ViewStyle;
  children?: JSX.Element;
};

export function Effects(props: EffectsProps) {
  if (isAudioPass()) return <View>{props.children}</View>;
  const time = FrameContext().animated;
  const fps = ConfigContext().fps;
  const hasSplit = props.split !== undefined;
  if (props.splitSide !== undefined) splitSideValue(props.splitSide);
  if (hasSplit) splitSpecOf(props.split, props.splitSide);
  const linear = props.linear ?? false;
  if (typeof linear !== "boolean") throw new Error(`<Effects>: linear must be true or false, got ${String(linear)}`);
  const mounted = stepsOf(props.chain, hasSplit, linear);
  for (const step of mounted) {
    if (step.kind === "program") {
      checkWgsl("Fx.custom", programSource(step), step.uniforms);
    }
  }
  const count = mounted.length;
  const passes = passesOf(props.chain, time, hasSplit, linear);
  if (hasSplit) {
    for (const pass of passes) {
      if (pass.kind === "shader" && mounted[pass.slots[0].index].kind === "program") checkWgsl("Fx.custom", pass.source);
    }
  }
  let content = props.children;
  for (const pass of passes) {
    content =
      pass.kind === "css"
        ? cssLayer(props, pass, count, linear, content)
        : shaderLayer(props, pass, count, time, fps, hasSplit, linear, content);
  }
  return <View style={{ ...FILL, ...props.style }}>{content}</View>;
}

function cssLayer(props: EffectsProps, pass: CssPass, count: number, linear: boolean, content: JSX.Element): JSX.Element {
  return <View style={{ ...FILL, filter: filterOf(props.chain, pass, count, linear) }}>{content}</View>;
}

function shaderLayer(
  props: EffectsProps,
  pass: ShaderPass,
  count: number,
  time: AnimatedNode | undefined,
  fps: number,
  hasSplit: boolean,
  linear: boolean,
  content: JSX.Element,
): JSX.Element {
  const splitSpec = (): SplitSpec | undefined => (hasSplit ? splitSpecOf(props.split, props.splitSide) : undefined);
  if (pass.maps !== undefined) {
    if (pass.maps.length === 1) {
      const Single = pass.maps[0][1];
      return (
        <Stacked
          source={pass.source}
          uniforms={uniformsOf(props.chain, pass, time, fps, count, splitSpec(), linear)}
          style={FILL}
          content={content}
          picture={<Single />}
        />
      );
    }
    return (
      <Tiled
        source={pass.source}
        uniforms={uniformsOf(props.chain, pass, time, fps, count, splitSpec(), linear)}
        style={FILL}
        content={content}
        pictures={pass.maps.map(([, MapPicture]) => <MapPicture />)}
      />
    );
  }
  const Picture = pass.map;
  if (Picture !== undefined && pass.band !== undefined) {
    return (
      <Banded
        source={pass.source}
        uniforms={uniformsOf(props.chain, pass, time, fps, count, splitSpec(), linear)}
        band={pass.band}
        style={FILL}
        content={content}
        picture={<Picture />}
      />
    );
  }
  if (Picture !== undefined) {
    return (
      <Stacked
        source={pass.source}
        uniforms={uniformsOf(props.chain, pass, time, fps, count, splitSpec(), linear)}
        style={FILL}
        content={content}
        picture={<Picture />}
      />
    );
  }
  return (
    <ShaderEffect source={pass.source} uniforms={uniformsOf(props.chain, pass, time, fps, count, splitSpec(), linear)} style={FILL}>
      {content}
    </ShaderEffect>
  );
}

export type GlassProps = {
  blur?: number;
  saturate?: number;
  radius?: number;
  tint?: string;
  edge?: string;
  style?: ViewStyle;
  children?: JSX.Element;
};

export function Glass(props: GlassProps) {
  if (isAudioPass()) return <View>{props.children}</View>;
  return <View style={glassStyle(props)}>{props.children}</View>;
}

function isLightGround(): boolean {
  const ambient = ambientStyle();
  if (ambient === null) return false;
  const hex = ambient.palette.ground;
  const r = Number.parseInt(hex.slice(1, 3), 16);
  const g = Number.parseInt(hex.slice(3, 5), 16);
  const b = Number.parseInt(hex.slice(5, 7), 16);
  return (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255 > 0.5;
}

function glassStyle(props: GlassProps): ViewStyle {
  const light = isLightGround();
  const blur = number("<Glass>", "blur", props.blur ?? 20, 0, 200);
  const saturate = number("<Glass>", "saturate", props.saturate ?? 1.35, 0, 10);
  const radius = number("<Glass>", "radius", props.radius ?? 24, 0, 100000);
  const defaultTint = light ? "rgba(255, 255, 255, 0.62)" : "rgba(255, 255, 255, 0.08)";
  const defaultEdge = light ? "rgba(15, 23, 42, 0.12)" : "rgba(255, 255, 255, 0.18)";
  const tint = colorOf("<Glass>", "tint", props.tint ?? defaultTint);
  const edge = colorOf("<Glass>", "edge", props.edge ?? defaultEdge);
  const sheen = light
    ? "linear-gradient(180deg, rgba(255, 255, 255, 0.42) 0%, rgba(255, 255, 255, 0) 48%)"
    : "linear-gradient(180deg, rgba(255, 255, 255, 0.12) 0%, rgba(255, 255, 255, 0.02) 44%, rgba(255, 255, 255, 0) 100%)";
  const shadow = light
    ? "inset 0 1px 0 rgba(255, 255, 255, 0.85), 0 12px 32px rgba(15, 23, 42, 0.1)"
    : "inset 0 1px 0 rgba(255, 255, 255, 0.28), 0 18px 48px rgba(0, 0, 0, 0.32)";
  return {
    borderRadius: radius,
    borderWidth: 1,
    borderColor: edge,
    backgroundColor: tint,
    backgroundImage: sheen,
    backdropFilter: `blur(${blur}px) saturate(${saturate})`,
    boxShadow: shadow,
    overflow: "hidden",
    ...props.style,
  };
}

export interface LoupeProps {
  size?: number;
  zoom?: number;
  focusX: number | (() => number);
  focusY: number | (() => number);
  contentWidth: number;
  contentHeight: number;
  borderColor?: string;
  borderWidth?: number;
  crosshair?: boolean;
  label?: string;
  style?: ViewStyle;
  children?: JSX.Element;
}

export function Loupe(props: LoupeProps) {
  if (isAudioPass()) return null;
  const size = number("<Loupe>", "size", props.size ?? 220, 16, 10000);
  const zoom = props.zoom ?? 2.2;
  if (typeof zoom !== "number" || !Number.isFinite(zoom) || !(zoom > 1) || zoom > 100) {
    throw new Error(`<Loupe>: zoom must be a finite number above 1 and at most 100, got ${String(zoom)}`);
  }
  const contentWidth = number("<Loupe>", "contentWidth", props.contentWidth, 1, 100000);
  const contentHeight = number("<Loupe>", "contentHeight", props.contentHeight, 1, 100000);
  const borderWidth = number("<Loupe>", "borderWidth", props.borderWidth ?? 3, 0, 100);
  const borderColor = colorOf("<Loupe>", "borderColor", props.borderColor ?? "rgba(255, 255, 255, 0.85)");
  const crosshair = props.crosshair ?? true;
  const radius = size / 2;
  const readFocus = (label: string, raw: number | (() => number)): number => {
    const value = typeof raw === "function" ? raw() : raw;
    return number("<Loupe>", label, value, -1e9, 1e9);
  };
  const contentStyle = (): ViewStyle => {
    const fx = readFocus("focusX", props.focusX);
    const fy = readFocus("focusY", props.focusY);
    return {
      position: "absolute",
      left: 0,
      top: 0,
      width: contentWidth,
      height: contentHeight,
      transformOrigin: "0px 0px",
      transform: `translate(${radius - fx * zoom}px, ${radius - fy * zoom}px) scale(${zoom})`,
    };
  };
  const tickGap = 4;
  const tickLen = 9;
  const tickColor = "rgba(255, 255, 255, 0.65)";
  const hasLabel = typeof props.label === "string" && props.label.trim() !== "";
  return (
    <View style={{ width: size, alignItems: "center", ...props.style }}>
      <View
        style={{
          width: size,
          height: size,
          borderRadius: radius,
          overflow: "hidden",
          position: "relative",
          backgroundColor: "#090d16",
          boxShadow: "0 16px 40px rgba(0, 0, 0, 0.45)",
        }}
      >
        <View style={contentStyle()}>{props.children}</View>
        {crosshair ? (
          <View style={FILL}>
            <View
              style={{
                position: "absolute",
                left: radius - tickGap - tickLen,
                top: radius - 0.5,
                width: tickLen,
                height: 1,
                backgroundColor: tickColor,
              }}
            />
            <View
              style={{
                position: "absolute",
                left: radius + tickGap,
                top: radius - 0.5,
                width: tickLen,
                height: 1,
                backgroundColor: tickColor,
              }}
            />
            <View
              style={{
                position: "absolute",
                left: radius - 0.5,
                top: radius - tickGap - tickLen,
                width: 1,
                height: tickLen,
                backgroundColor: tickColor,
              }}
            />
            <View
              style={{
                position: "absolute",
                left: radius - 0.5,
                top: radius + tickGap,
                width: 1,
                height: tickLen,
                backgroundColor: tickColor,
              }}
            />
          </View>
        ) : null}
        <View
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            width: size,
            height: size,
            borderRadius: radius,
            borderWidth,
            borderColor,
            boxShadow: "inset 0 1px 0 rgba(255, 255, 255, 0.35)",
          }}
        />
      </View>
      {hasLabel ? (
        <View
          style={{
            marginTop: 10,
            paddingHorizontal: 12,
            paddingVertical: 5,
            borderRadius: 999,
            backgroundColor: "rgba(10, 15, 28, 0.86)",
            borderWidth: 1,
            borderColor: "rgba(255, 255, 255, 0.16)",
          }}
        >
          <Text
            style={{
              color: "#f8fafc",
              fontSize: Math.max(14, Math.round(size * 0.1)),
              fontWeight: 600,
              letterSpacing: 1,
              textTransform: "uppercase",
            }}
          >
            {props.label}
          </Text>
        </View>
      ) : null}
    </View>
  );
}

const REVEAL_KINDS = [
  "left",
  "right",
  "top",
  "bottom",
  "top-left",
  "top-right",
  "bottom-left",
  "bottom-right",
  "circle",
  "ellipse",
  "clock",
  "split",
] as const;

export type RevealKind = (typeof REVEAL_KINDS)[number];

const REVEAL_DIRECTIONS: Partial<Record<RevealKind, string>> = {
  left: "to right",
  right: "to left",
  top: "to bottom",
  bottom: "to top",
  "top-left": "to bottom right",
  "top-right": "to bottom left",
  "bottom-left": "to top right",
  "bottom-right": "to top left",
};

function clamp01(value: number): number {
  return Math.min(1, Math.max(0, value));
}

function percent(value: number): string {
  return `${(clamp01(value) * 100).toFixed(3)}%`;
}

function degrees(value: number): string {
  return `${(clamp01(value) * 360).toFixed(3)}deg`;
}

function revealMask(kind: RevealKind, progress: number, softness: number): string {
  const edge = progress * (1 + softness) - softness;
  const far = edge + softness;
  const direction = REVEAL_DIRECTIONS[kind];
  if (direction !== undefined) {
    return `linear-gradient(${direction}, #000 ${percent(edge)}, transparent ${percent(far)})`;
  }
  if (kind === "circle" || kind === "ellipse") {
    return `radial-gradient(${kind} farthest-corner at 50% 50%, #000 ${percent(edge)}, transparent ${percent(far)})`;
  }
  if (kind === "clock") {
    return `conic-gradient(#000 ${degrees(edge)}, transparent ${degrees(far)})`;
  }
  const inner = Math.max(0, edge) / 2;
  const outer = Math.max(0, far) / 2;
  return `linear-gradient(to right, transparent ${percent(0.5 - outer)}, #000 ${percent(0.5 - inner)}, #000 ${percent(0.5 + inner)}, transparent ${percent(0.5 + outer)})`;
}

function smoothstep(progress: number): number {
  return progress * progress * (3 - 2 * progress);
}

export type RevealProps = {
  kind: RevealKind;
  start?: number;
  durationInFrames?: number;
  softness?: number;
  easing?: (progress: number) => number;
  style?: ViewStyle;
  children?: JSX.Element;
};

function revealMaskAt(props: RevealProps, frame: number): string {
  if (!REVEAL_KINDS.includes(props.kind)) {
    throw new Error(`<Reveal>: kind must be one of ${REVEAL_KINDS.join(", ")}, got ${String(props.kind)}`);
  }
  const start = number("<Reveal>", "start", props.start ?? 0, -1e9, 1e9);
  const duration = integer("<Reveal>", "durationInFrames", props.durationInFrames ?? 30, 1, 1e9);
  const softness = number("<Reveal>", "softness", props.softness ?? 0.12, 0, 1);
  const progress = interpolate(frame, [start, start + duration], [0, 1], {
    easing: props.easing ?? smoothstep,
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  return progress >= 1 ? "none" : revealMask(props.kind, progress, softness);
}

export function Reveal(props: RevealProps) {
  if (isAudioPass()) return <View>{props.children}</View>;
  const local = FrameContext();
  return (
    <View style={{ ...FILL, ...props.style, maskImage: revealMaskAt(props, local.frame()) }}>
      {props.children}
    </View>
  );
}

export type ClipToProps = {
  circle?: number;
  rounded?: number;
  path?: string;
  box?: readonly [number, number];
  feather?: number;
  style?: ViewStyle;
  children?: JSX.Element;
};

const RING_CLIP_POINTS = 128;

// why: NSH rejects a uniform struct above 4096 bytes, and each point here takes 12.
const MAX_CLIP_POINTS = 320;

const MAX_CURVE_SEGMENTS = 24;

function hullLength(...points: number[]): number {
  let total = 0;
  for (let i = 2; i + 1 < points.length; i += 2) {
    total += Math.hypot(points[i] - points[i - 2], points[i + 1] - points[i - 1]);
  }
  return total;
}

function curveSegments(control: number[], extent: number): number {
  const segments = Math.ceil((hullLength(...control) / extent) * MAX_CURVE_SEGMENTS);
  return Math.min(MAX_CURVE_SEGMENTS, Math.max(2, segments));
}

function ringsOf(d: string, extent: number): number[][] {
  const rings: number[][] = [];
  const add = (x: number, y: number): void => {
    rings[rings.length - 1].push(x, y);
  };
  walkPath("<ClipTo>", d, {
    move: (x, y) => {
      rings.push([x, y]);
    },
    line: (_x0, _y0, x, y) => add(x, y),
    quad: (x0, y0, cx, cy, ex, ey) => {
      const segments = curveSegments([x0, y0, cx, cy, ex, ey], extent);
      for (let step = 1; step <= segments; step++) {
        const t = step / segments;
        const u = 1 - t;
        add(u * u * x0 + 2 * u * t * cx + t * t * ex, u * u * y0 + 2 * u * t * cy + t * t * ey);
      }
    },
    cubic: (x0, y0, [c1x, c1y, c2x, c2y, ex, ey]) => {
      const segments = curveSegments([x0, y0, c1x, c1y, c2x, c2y, ex, ey], extent);
      for (let step = 1; step <= segments; step++) {
        const t = step / segments;
        const u = 1 - t;
        add(
          u * u * u * x0 + 3 * u * u * t * c1x + 3 * u * t * t * c2x + t * t * t * ex,
          u * u * u * y0 + 3 * u * u * t * c1y + 3 * u * t * t * c2y + t * t * t * ey,
        );
      }
    },
    close: () => {},
  });
  const outlines = rings.filter((ring) => ring.length >= 6);
  if (outlines.length === 0) throw new Error("<ClipTo>: the path needs at least three points");
  return outlines;
}

function pointCount(outlines: readonly number[][]): number {
  let count = 0;
  for (const ring of outlines) count += ring.length / 2;
  return count;
}

function polygonClip(outlines: readonly (readonly number[])[], box: readonly [number, number]): string {
  const fmtX = (x: number): string => `${(x / box[0]) * 100}%`;
  const fmtY = (y: number): string => `${(y / box[1]) * 100}%`;
  const parts: string[] = [];
  if (outlines.length === 1) {
    const ring = outlines[0];
    for (let i = 0; i < ring.length; i += 2) {
      parts.push(`${fmtX(ring[i])} ${fmtY(ring[i + 1])}`);
    }
    return `polygon(evenodd, ${parts.join(", ")})`;
  }
  let minX = 0;
  const entries = outlines.map((ring) => {
    let best = 0;
    for (let i = 0; i < ring.length; i += 2) {
      if (ring[i] < minX) minX = ring[i];
      if (ring[i] < ring[best] || (ring[i] === ring[best] && ring[i + 1] < ring[best + 1])) {
        best = i;
      }
    }
    return { ring, start: best, vx: ring[best], vy: ring[best + 1] };
  });
  entries.sort((a, b) => a.vy - b.vy);
  const railX = fmtX(minX - box[0]);
  for (const { ring, start, vx, vy } of entries) {
    const yStr = fmtY(vy);
    const xStr = fmtX(vx);
    parts.push(`${railX} ${yStr}`);
    parts.push(`${xStr} ${yStr}`);
    for (let step = 2; step < ring.length; step += 2) {
      const i = (start + step) % ring.length;
      parts.push(`${fmtX(ring[i])} ${fmtY(ring[i + 1])}`);
    }
    parts.push(`${xStr} ${yStr}`);
    parts.push(`${railX} ${yStr}`);
  }
  return `polygon(evenodd, ${parts.join(", ")})`;
}

function followingCorners(rings: readonly number[][]): number[] {
  const following: number[] = [];
  for (const ring of rings) {
    const first = following.length;
    const count = ring.length / 2;
    for (let i = 0; i < count; i++) following.push(first + ((i + 1) % count));
  }
  return following;
}

function packCorners(points: readonly number[]): number[][] {
  const corners: number[][] = [];
  for (let i = 0; i < points.length; i += 4) {
    corners.push([points[i], points[i + 1] ?? 0, points[i + 2] ?? 0, points[i + 3] ?? 0]);
  }
  return corners;
}

function bboxOf(points: readonly number[]): [number, number, number, number] {
  let minX = points[0];
  let minY = points[1];
  let maxX = points[0];
  let maxY = points[1];
  for (let i = 2; i < points.length; i += 2) {
    const x = points[i];
    const y = points[i + 1];
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  }
  return [minX, minY, maxX, maxY];
}

const clipSource = (points: number, fields: string, following: string, reuse = false): string => String.raw`
struct Uniforms {
  points: array<vec4f, ${points}>,${fields}
  bbox: vec4f,
  box: vec2f,
  count: u32,
}

fn corner(j: u32) -> vec2f {
  let pair = uniforms.points[j / 2u];
  if (j % 2u == 0u) {
    return pair.xy;
  }
  return pair.zw;
}

fn shade(uv: vec2f) -> vec4f {
  let p = uv * uniforms.box;
  let scale = nsh.size.x / uniforms.box.x * nsh.scale;
  let pad = 1.0 / max(scale, 1.0e-6);
  if (p.x < uniforms.bbox.x - pad || p.x > uniforms.bbox.z + pad || p.y < uniforms.bbox.y - pad || p.y > uniforms.bbox.w + pad) {
    return vec4f(0.0);
  }
  var inside = false;
  var nearest_sq = 1.0e18;${reuse ? "\n  var a = corner(0u);" : ""}
  for (var j = 0u; j < uniforms.count; j++) {${reuse ? "" : "\n    let a = corner(j);"}
    let b = corner(${following});
    let e = b - a;
    let w = p - a;
    let t = clamp(dot(w, e) / max(dot(e, e), 1.0e-12), 0.0, 1.0);
    let d = w - e * t;
    nearest_sq = min(nearest_sq, dot(d, d));
    if ((a.y > p.y) != (b.y > p.y)) {
      let crossing = a.x + (p.y - a.y) * e.x / e.y;
      if (p.x < crossing) {
        inside = !inside;
      }
    }${reuse ? "\n    a = b;" : ""}
  }
  let nearest = sqrt(nearest_sq);
  let sd = select(-nearest, nearest, inside);
  let coverage = clamp(0.5 + sd * scale, 0.0, 1.0);
  if (coverage <= 0.0) {
    return vec4f(0.0);
  }
  let c = sample_content(uv);
  return vec4f(c.rgb, c.a * coverage);
}
`;

const CLIP_RING = clipSource(RING_CLIP_POINTS / 2, "", "(j + 1u) % uniforms.count", true);

const CLIP_RINGS = clipSource(
  MAX_CLIP_POINTS / 2,
  `\n  following: array<vec4f, ${MAX_CLIP_POINTS / 4}>,`,
  "u32(uniforms.following[j / 4u][j % 4u])",
);

function boxOf(box: readonly [number, number] | undefined): [number, number] {
  const [width, height] = box ?? [100, 100];
  return [
    number("<ClipTo>", "box width", width, Number.EPSILON, 100000),
    number("<ClipTo>", "box height", height, Number.EPSILON, 100000),
  ];
}

function circleMask(circle: number, feather: number): string {
  const radius = number("<ClipTo>", "circle", circle, 0, 1);
  const edge = number("<ClipTo>", "feather", feather, 0, 1);
  if (radius === 0) return "linear-gradient(transparent, transparent)";
  return `radial-gradient(circle closest-side at 50% 50%, #000 ${percent(radius)}, transparent ${percent(radius + edge)})`;
}

export function ClipTo(props: ClipToProps) {
  if (isAudioPass()) return <View>{props.children}</View>;
  const given = [props.circle, props.rounded, props.path].filter((value) => value !== undefined).length;
  if (given !== 1) throw new Error(`<ClipTo>: give exactly one of circle, rounded or path, got ${given}`);
  if (props.circle === undefined && props.feather !== undefined) {
    throw new Error("<ClipTo>: feather is only supported with circle");
  }
  if (props.circle !== undefined) {
    return (
      <View style={{ ...FILL, ...props.style, maskImage: circleMask(props.circle, props.feather ?? 0.01) }}>
        {props.children}
      </View>
    );
  }
  if (props.rounded !== undefined) {
    return (
      <View
        style={{
          ...FILL,
          ...props.style,
          borderRadius: number("<ClipTo>", "rounded", props.rounded, 0, 100000),
          overflow: "hidden",
        }}
      >
        {props.children}
      </View>
    );
  }
  const rings = (): number[][] => {
    const box = boxOf(props.box);
    return ringsOf(props.path ?? "", Math.max(box[0], box[1]));
  };
  const isLarge = (): boolean => pointCount(rings()) > MAX_CLIP_POINTS;
  const isOneRing = (): boolean => {
    const current = rings();
    return current.length === 1 && current[0].length <= 2 * RING_CLIP_POINTS;
  };
  const shape = (): Uniforms => {
    const current = rings();
    const count = pointCount(current);
    if (count > MAX_CLIP_POINTS) {
      throw new Error(`<ClipTo>: path has ${count} points; shader clip supports at most ${MAX_CLIP_POINTS}`);
    }
    const outline = current.flat();
    const uniforms = {
      points: packCorners(outline),
      bbox: bboxOf(outline),
      box: boxOf(props.box),
      count,
    };
    return isOneRing() ? uniforms : { ...uniforms, following: packCorners(followingCorners(current)) };
  };
  return (
    <If
      when={isLarge()}
      else={
        <ShaderEffect
          source={isOneRing() ? CLIP_RING : CLIP_RINGS}
          uniforms={shape()}
          style={{ ...FILL, ...props.style }}
        >
          {props.children}
        </ShaderEffect>
      }
    >
      {() => (
        <View style={{ ...FILL, ...props.style, clipPath: polygonClip(rings(), boxOf(props.box)) }}>
          {props.children}
        </View>
      )}
    </If>
  );
}

const FILL_HELPERS = String.raw`
fn fill_ramp(t: f32) -> vec3f {
  let x = clamp(t, 0.0, 1.0) * 3.0;
  let i = min(u32(floor(x)), 2u);
  return mix(uniforms.palette[i].rgb, uniforms.palette[i + 1u].rgb, x - f32(i));
}

fn fill_tri(t: f32) -> f32 {
  return 1.0 - abs(2.0 * fract(t) - 1.0);
}
`;

function fillSource(fields: string, body: string): string {
  return `${PRELUDE}\nstruct Uniforms {\n  frame: f32,\n  fps: f32,\n${fields}\n}\n${FILL_HELPERS}\n${body}`;
}

const PLASMA = fillSource(
  "  speed: f32,\n  scale: f32,\n  palette: array<vec4f, 4>,",
  String.raw`
fn shade(uv: vec2f) -> vec4f {
  let aspect = nsh.size.x / nsh.size.y;
  let p = (uv - vec2f(0.5)) * vec2f(aspect, 1.0) * uniforms.scale;
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  var v = sin(p.x * 1.3 + t * 0.9) + sin(p.y * 1.7 - t * 0.7);
  v += sin((p.x + p.y) * 0.9 + t * 0.6);
  v += sin(length(p) * 1.8 - t * 1.1);
  return vec4f(fill_ramp(fill_tri(v / 8.0 + 0.5)), 1.0);
}
`,
);

const STARFIELD = fillSource(
  "  speed: f32,\n  density: f32,\n  seed: f32,\n  background: vec4f,\n  palette: array<vec4f, 4>,",
  String.raw`
fn star_layer(uv: vec2f, cells: f32, drift: f32, t: f32, seed: f32) -> vec3f {
  let aspect = nsh.size.x / nsh.size.y;
  var p = (uv - vec2f(0.5)) * vec2f(aspect, 1.0) * cells;
  p.y += drift * t;
  let base = floor(p);
  var color = vec3f(0.0);
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      let cell = base + vec2f(f32(i), f32(j));
      let h = fx_hash(cell + vec2f(seed));
      if (h > uniforms.density) {
        continue;
      }
      let jitter = vec2f(fx_hash(cell + vec2f(seed + 3.1)), fx_hash(cell + vec2f(seed + 7.7))) - vec2f(0.5);
      let d = length(p - (cell + vec2f(0.5) + jitter * 0.6));
      let twinkle = 0.75 + 0.25 * sin(t * (2.0 + 4.0 * h) + h * 40.0);
      let star = 1.0 - smoothstep(0.0, 0.14, d);
      color += uniforms.palette[u32(h * 40.0) % 4u].rgb * star * twinkle;
    }
  }
  return color;
}

fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  var color = uniforms.background.rgb;
  color += star_layer(uv, 14.0, 0.5, t, 3.0 + uniforms.seed) * 0.5;
  color += star_layer(uv, 8.0, 1.0, t, 17.0 + uniforms.seed) * 0.8;
  color += star_layer(uv, 4.0, 2.0, t, 41.0 + uniforms.seed);
  return vec4f(clamp(color, vec3f(0.0), vec3f(1.0)), 1.0);
}
`,
);

const AURORA = fillSource(
  "  speed: f32,\n  intensity: f32,\n  background: vec4f,\n  palette: array<vec4f, 4>,",
  String.raw`
fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  var color = uniforms.background.rgb * (1.0 - 0.5 * uv.y);
  for (var i = 0; i < 4; i++) {
    let fi = f32(i);
    let x = uv.x * 2.2 + fi * 1.7;
    let wobble = fx_fbm(vec2f(x * 0.6 + t * 0.07, fi * 2.3 + t * 0.04));
    let center = 0.18 + 0.12 * fi + 0.2 * (wobble - 0.5) + 0.04 * sin(x * 1.3 + t * 0.5 + fi);
    let q = (uv.y - center) / (0.05 + 0.05 * wobble);
    let curtain = 0.5 + 0.5 * sin(uv.x * 9.0 + wobble * 6.0 + t + fi * 2.0);
    let band = exp(-q * q) * (0.45 + 0.55 * curtain);
    color += uniforms.palette[i].rgb * band * uniforms.intensity;
  }
  return vec4f(clamp(color, vec3f(0.0), vec3f(1.0)), 1.0);
}
`,
);

const VORONOI = fillSource(
  "  speed: f32,\n  scale: f32,\n  seed: f32,\n  palette: array<vec4f, 4>,",
  String.raw`
fn shade(uv: vec2f) -> vec4f {
  let aspect = nsh.size.x / nsh.size.y;
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  let p = vec2f(uv.x * aspect, uv.y) * uniforms.scale;
  let base = floor(p);
  var nearest = 8.0;
  var second = 8.0;
  var owner = vec2f(0.0);
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      let cell = base + vec2f(f32(i), f32(j));
      let r = vec2f(fx_hash(cell + vec2f(uniforms.seed)), fx_hash(cell + vec2f(uniforms.seed + 13.7)));
      let site = cell + vec2f(0.5) + 0.4 * sin(t * (0.6 + r) + 6.2831853 * r);
      let d = distance(p, site);
      if (d < nearest) {
        second = nearest;
        nearest = d;
        owner = cell;
      } else if (d < second) {
        second = d;
      }
    }
  }
  let tone = fx_hash(owner + vec2f(uniforms.seed + 5.0));
  let rim = smoothstep(0.0, 0.14, second - nearest);
  return vec4f(fill_ramp(tone) * (0.4 + 0.6 * rim), 1.0);
}
`,
);

const LIGHT_RAYS = fillSource(
  "  speed: f32,\n  rays: f32,\n  origin: vec2f,\n  background: vec4f,\n  palette: array<vec4f, 4>,",
  String.raw`
fn shade(uv: vec2f) -> vec4f {
  let aspect = nsh.size.x / nsh.size.y;
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  let p = (uv - uniforms.origin) * vec2f(aspect, 1.0);
  let angle = atan2(p.x, -p.y);
  let beams = 0.5 + 0.5 * sin(angle * uniforms.rays + 0.8 * sin(t * 0.7));
  let drift = 0.5 + 0.5 * sin(angle * uniforms.rays * 0.43 - t * 0.5 + 1.3);
  let shaft = pow(clamp(0.65 * beams + 0.35 * drift, 0.0, 1.0), 3.0);
  let light = uniforms.palette[0].rgb * shaft * exp(-length(p) * 1.4) * 1.1;
  return vec4f(clamp(uniforms.background.rgb + light, vec3f(0.0), vec3f(1.0)), 1.0);
}
`,
);

const DOT_GRID = fillSource(
  "  speed: f32,\n  spacing: f32,\n  background: vec4f,\n  palette: array<vec4f, 4>,",
  String.raw`
fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  let grid = uv * nsh.size / uniforms.spacing;
  let cell = floor(grid);
  let center = nsh.size / (2.0 * uniforms.spacing);
  let wave = 0.5 + 0.5 * sin(distance(cell, center) * 0.35 - t * 2.0);
  let radius = mix(0.08, 0.42, wave);
  let pixel = 1.0 / (uniforms.spacing * nsh.scale);
  let disc = 1.0 - smoothstep(radius - pixel, radius + pixel, distance(fract(grid), vec2f(0.5)));
  return vec4f(mix(uniforms.background.rgb, uniforms.palette[0].rgb, disc * (0.45 + 0.55 * wave)), 1.0);
}
`,
);

const MESH_GRADIENT = fillSource(
  "  speed: f32,\n  palette: array<vec4f, 4>,",
  String.raw`
fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  var anchors = array<vec2f, 4>(vec2f(0.15, 0.2), vec2f(0.85, 0.25), vec2f(0.8, 0.85), vec2f(0.2, 0.8));
  var total = vec3f(0.0);
  var weight = 0.0;
  for (var i = 0; i < 4; i++) {
    let fi = f32(i);
    let site = anchors[i] + 0.14 * vec2f(sin(t * (0.6 + 0.15 * fi) + fi * 1.7), cos(t * (0.5 + 0.2 * fi) + fi * 2.3));
    let d = uv - site;
    let w = 1.0 / (dot(d, d) + 0.03);
    total += uniforms.palette[i].rgb * w;
    weight += w;
  }
  return vec4f(total / weight, 1.0);
}
`,
);

const ANIMATED_GRADIENT = fillSource(
  "  speed: f32,\n  angle: f32,\n  palette: array<vec4f, 4>,",
  String.raw`
fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  let along = dot(uv - vec2f(0.5), vec2f(cos(uniforms.angle), sin(uniforms.angle))) + 0.5;
  return vec4f(fill_ramp(fill_tri(along - t * 0.08)), 1.0);
}
`,
);

const WAVES = fillSource(
  "  speed: f32,\n  amplitude: f32,\n  frequency: f32,\n  background: vec4f,\n  palette: array<vec4f, 4>,",
  String.raw`
fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  let aa = 1.0 / nsh.size.y;
  var color = uniforms.background.rgb;
  for (var i = 0; i < 4; i++) {
    let fi = f32(i);
    let level = 0.42 + 0.15 * fi;
    let crest = level + uniforms.amplitude / nsh.size.y * sin(6.2831853 * uniforms.frequency * uv.x * (1.0 + 0.15 * fi) + t * (0.9 + 0.35 * fi) + fi * 1.9);
    let below = smoothstep(crest - aa, crest + aa, uv.y);
    color = mix(color, uniforms.palette[i].rgb, below);
  }
  return vec4f(color, 1.0);
}
`,
);

const NOISE_FILL = fillSource(
  "  speed: f32,\n  scale: f32,\n  seed: f32,\n  palette: array<vec4f, 4>,",
  String.raw`
fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  let aspect = nsh.size.x / nsh.size.y;
  let p = vec2f(uv.x * aspect, uv.y) * uniforms.scale + vec2f(uniforms.seed * 17.0, uniforms.seed * 5.0);
  let warp = vec2f(fx_fbm(p + vec2f(0.0, t * 0.3)), fx_fbm(p + vec2f(5.2, 1.3 - t * 0.2)));
  let n = fx_fbm(p + 1.8 * warp + vec2f(t * 0.1));
  return vec4f(fill_ramp(clamp(n * 1.25 - 0.1, 0.0, 1.0)), 1.0);
}
`,
);

const VOLUME_FIELDS = "  speed: f32,\n  scale: f32,\n  density: f32,\n  seed: f32,\n  palette: array<vec4f, 4>,";

const VOLUME_HELPERS = String.raw`
fn volume_point(uv: vec2f) -> vec2f {
  let shift = vec2f(fx_hash(vec2f(uniforms.seed, 1.0)), fx_hash(vec2f(uniforms.seed, 2.0))) * 64.0;
  return uv * vec2f(nsh.size.x / nsh.size.y, 1.0) * uniforms.scale + shift;
}
`;

const FIRE = fillSource(
  VOLUME_FIELDS,
  `${VOLUME_HELPERS}${String.raw`
fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  let p = volume_point(uv) * vec2f(1.6, 1.0);
  let warp = vec2f(fx_fbm(p + vec2f(0.0, t * 1.3)), fx_fbm(p + vec2f(5.2, 1.3 + t * 1.7)));
  let n = fx_fbm(p + warp + vec2f(0.0, t * 2.4));
  let heat = clamp((n - 0.5) * 1.8 + 0.35 + uniforms.density - (1.0 - uv.y) * 1.5, 0.0, 1.0);
  let alpha = smoothstep(0.02, 0.35, heat) * smoothstep(0.03, 0.25, uv.y);
  return vec4f(fill_ramp(heat), alpha);
}
`}`,
);

const SMOKE = fillSource(
  VOLUME_FIELDS,
  `${VOLUME_HELPERS}${String.raw`
fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  let p = volume_point(uv);
  let warp = vec2f(fx_fbm(p + vec2f(t * 0.2, t * 0.5)), fx_fbm(p + vec2f(5.2 - t * 0.15, 1.3 + t * 0.4)));
  let n = fx_fbm(p + 1.6 * warp + vec2f(0.0, t * 0.7));
  let edge = 0.62 - 0.35 * uniforms.density;
  let alpha = smoothstep(edge, edge + 0.3, n) * smoothstep(0.0, 0.4, uv.y);
  return vec4f(fill_ramp(n * 1.6 - 0.4), alpha);
}
`}`,
);

const CLOUDS = fillSource(
  VOLUME_FIELDS,
  `${VOLUME_HELPERS}${String.raw`
fn shade(uv: vec2f) -> vec4f {
  let t = uniforms.frame / uniforms.fps * uniforms.speed;
  let p = volume_point(uv) * vec2f(1.0, 1.8) + vec2f(t * 0.25, 0.0);
  let warp = vec2f(fx_fbm(p + vec2f(t * 0.06, 0.0)), fx_fbm(p + vec2f(5.2, 1.3 - t * 0.05)));
  let n = fx_fbm(p + 1.2 * warp);
  let edge = 0.65 - 0.4 * uniforms.density;
  return vec4f(fill_ramp(smoothstep(edge, edge + 0.4, n)), smoothstep(edge, edge + 0.3, n));
}
`}`,
);

export type FillOptions = { colors?: readonly string[]; speed?: number; style?: ViewStyle };

const PALETTE_SIZE = 4;

function paletteOf(who: string, colors: readonly string[] | undefined, fallback: readonly string[]): string[] {
  const list = colorList(who, "colors", [...(colors ?? fallback)]);
  return Array.from({ length: PALETTE_SIZE }, (_unused, index) => list[index % list.length]);
}

function timeOf(who: string): AnimatedNode {
  const animated = FrameContext().animated;
  if (animated === undefined) throw new Error(`${who} must render inside a <Composition>`);
  return animated;
}

function FillBox(props: { source: string; uniforms: Uniforms; style?: ViewStyle }) {
  if (isAudioPass()) return null;
  return <Shader source={props.source} uniforms={props.uniforms} style={{ ...FILL, ...props.style }} />;
}

export type PlasmaProps = FillOptions & { scale?: number };

export function Plasma(props: PlasmaProps) {
  return (
    <FillBox
      source={PLASMA}
      uniforms={{
        frame: timeOf("<Plasma>"),
        fps: ConfigContext().fps,
        speed: number("<Plasma>", "speed", props.speed ?? 1, -20, 20),
        scale: number("<Plasma>", "scale", props.scale ?? 3, 0.05, 100),
        palette: paletteOf("<Plasma>", props.colors, ["#7c3aed", "#ec4899", "#f97316", "#38bdf8"]),
      }}
      style={props.style}
    />
  );
}

export type StarfieldProps = FillOptions & { density?: number; background?: string; seed?: number };

export function Starfield(props: StarfieldProps) {
  return (
    <FillBox
      source={STARFIELD}
      uniforms={{
        frame: timeOf("<Starfield>"),
        fps: ConfigContext().fps,
        speed: number("<Starfield>", "speed", props.speed ?? 1, -20, 20),
        density: number("<Starfield>", "density", props.density ?? 0.35, 0, 1),
        seed: integer("<Starfield>", "seed", props.seed ?? 1, 0, 100000),
        background: colorOf("<Starfield>", "background", props.background ?? "#05070d"),
        palette: paletteOf("<Starfield>", props.colors, ["#ffffff", "#bae6fd", "#fde68a", "#c4b5fd"]),
      }}
      style={props.style}
    />
  );
}

export type AuroraProps = FillOptions & { intensity?: number; background?: string };

export function Aurora(props: AuroraProps) {
  return (
    <FillBox
      source={AURORA}
      uniforms={{
        frame: timeOf("<Aurora>"),
        fps: ConfigContext().fps,
        speed: number("<Aurora>", "speed", props.speed ?? 1, -20, 20),
        intensity: number("<Aurora>", "intensity", props.intensity ?? 1, 0, 10),
        background: colorOf("<Aurora>", "background", props.background ?? "#02060c"),
        palette: paletteOf("<Aurora>", props.colors, ["#34d399", "#22d3ee", "#a78bfa", "#f472b6"]),
      }}
      style={props.style}
    />
  );
}

export type VoronoiProps = FillOptions & { scale?: number; seed?: number };

export function Voronoi(props: VoronoiProps) {
  return (
    <FillBox
      source={VORONOI}
      uniforms={{
        frame: timeOf("<Voronoi>"),
        fps: ConfigContext().fps,
        speed: number("<Voronoi>", "speed", props.speed ?? 1, -20, 20),
        scale: number("<Voronoi>", "scale", props.scale ?? 6, 0.1, 200),
        seed: integer("<Voronoi>", "seed", props.seed ?? 1, 0, 100000),
        palette: paletteOf("<Voronoi>", props.colors, ["#f97316", "#facc15", "#ef4444", "#fb7185"]),
      }}
      style={props.style}
    />
  );
}

export type LightRaysProps = FillOptions & { rays?: number; origin?: readonly [number, number]; background?: string };

export function LightRays(props: LightRaysProps) {
  const origin = (): readonly [number, number] => props.origin ?? [0.5, -0.15];
  return (
    <FillBox
      source={LIGHT_RAYS}
      uniforms={{
        frame: timeOf("<LightRays>"),
        fps: ConfigContext().fps,
        speed: number("<LightRays>", "speed", props.speed ?? 1, -20, 20),
        rays: integer("<LightRays>", "rays", props.rays ?? 14, 1, 200),
        origin: [number("<LightRays>", "origin x", origin()[0], -2, 3), number("<LightRays>", "origin y", origin()[1], -2, 3)],
        background: colorOf("<LightRays>", "background", props.background ?? "#0b0f1a"),
        palette: paletteOf("<LightRays>", props.colors, ["#fde68a", "#fbbf24", "#fff7ed"]),
      }}
      style={props.style}
    />
  );
}

export type DotGridProps = FillOptions & { spacing?: number; background?: string };

export function DotGrid(props: DotGridProps) {
  return (
    <FillBox
      source={DOT_GRID}
      uniforms={{
        frame: timeOf("<DotGrid>"),
        fps: ConfigContext().fps,
        speed: number("<DotGrid>", "speed", props.speed ?? 1, -20, 20),
        spacing: number("<DotGrid>", "spacing", props.spacing ?? 28, 2, 1000),
        background: colorOf("<DotGrid>", "background", props.background ?? "#0f172a"),
        palette: paletteOf("<DotGrid>", props.colors, ["#7dd3fc"]),
      }}
      style={props.style}
    />
  );
}

export function MeshGradient(props: FillOptions) {
  return (
    <FillBox
      source={MESH_GRADIENT}
      uniforms={{
        frame: timeOf("<MeshGradient>"),
        fps: ConfigContext().fps,
        speed: number("<MeshGradient>", "speed", props.speed ?? 1, -20, 20),
        palette: paletteOf("<MeshGradient>", props.colors, ["#f472b6", "#818cf8", "#34d399", "#fbbf24"]),
      }}
      style={props.style}
    />
  );
}

export type AnimatedGradientProps = FillOptions & { angle?: number };

export function AnimatedGradient(props: AnimatedGradientProps) {
  return (
    <FillBox
      source={ANIMATED_GRADIENT}
      uniforms={{
        frame: timeOf("<AnimatedGradient>"),
        fps: ConfigContext().fps,
        speed: number("<AnimatedGradient>", "speed", props.speed ?? 1, -20, 20),
        angle: number("<AnimatedGradient>", "angle", props.angle ?? 135, -3600, 3600) * (Math.PI / 180),
        palette: paletteOf("<AnimatedGradient>", props.colors, ["#f97316", "#ec4899", "#6366f1", "#06b6d4"]),
      }}
      style={props.style}
    />
  );
}

export type WavesProps = FillOptions & { amplitude?: number; frequency?: number; background?: string };

export function Waves(props: WavesProps) {
  return (
    <FillBox
      source={WAVES}
      uniforms={{
        frame: timeOf("<Waves>"),
        fps: ConfigContext().fps,
        speed: number("<Waves>", "speed", props.speed ?? 1, -20, 20),
        amplitude: number("<Waves>", "amplitude", props.amplitude ?? 40, 0, 1000),
        frequency: number("<Waves>", "frequency", props.frequency ?? 2, 0, 100),
        background: colorOf("<Waves>", "background", props.background ?? "#0f172a"),
        palette: paletteOf("<Waves>", props.colors, ["#0ea5e9", "#0284c7", "#1d4ed8", "#1e3a8a"]),
      }}
      style={props.style}
    />
  );
}

export type FireProps = FillOptions & { scale?: number; density?: number; seed?: number };
export type SmokeProps = FireProps;
export type CloudsProps = FireProps;

function volumeFill(who: string, source: string, props: FireProps, scale: number, colors: readonly string[]) {
  return (
    <FillBox
      source={source}
      uniforms={{
        frame: timeOf(who),
        fps: ConfigContext().fps,
        speed: number(who, "speed", props.speed ?? 1, -20, 20),
        scale: number(who, "scale", props.scale ?? scale, 0.05, 100),
        density: number(who, "density", props.density ?? 0.5, 0, 1),
        seed: integer(who, "seed", props.seed ?? 1, 0, 100000),
        palette: paletteOf(who, props.colors, colors),
      }}
      style={props.style}
    />
  );
}

export function Fire(props: FireProps) {
  return volumeFill("<Fire>", FIRE, props, 3, ["#7f1d1d", "#ea580c", "#fbbf24", "#fef9c3"]);
}

export function Smoke(props: SmokeProps) {
  return volumeFill("<Smoke>", SMOKE, props, 3, ["#374151", "#6b7280", "#9ca3af", "#d1d5db"]);
}

export function Clouds(props: CloudsProps) {
  return volumeFill("<Clouds>", CLOUDS, props, 2.5, ["#94a3b8", "#cbd5e1", "#f1f5f9", "#ffffff"]);
}

export type NoiseFillProps = FillOptions & { scale?: number; seed?: number };

export function NoiseFill(props: NoiseFillProps) {
  return (
    <FillBox
      source={NOISE_FILL}
      uniforms={{
        frame: timeOf("<NoiseFill>"),
        fps: ConfigContext().fps,
        speed: number("<NoiseFill>", "speed", props.speed ?? 1, -20, 20),
        scale: number("<NoiseFill>", "scale", props.scale ?? 3, 0.05, 200),
        seed: integer("<NoiseFill>", "seed", props.seed ?? 1, 0, 100000),
        palette: paletteOf("<NoiseFill>", props.colors, ["#0f172a", "#7c3aed", "#f472b6", "#fde68a"]),
      }}
      style={props.style}
    />
  );
}


type Painter = (cx: CanvasRenderingContext2D, width: number, height: number, time: number) => void;

export type ParticleOptions = {
  count?: number;
  seed?: number;
  colors?: readonly string[];
  speed?: number;
  style?: ViewStyle;
};

export type ConfettiProps = ParticleOptions & { gravity?: number };
export type SnowProps = { count?: number; seed?: number; color?: string; speed?: number; wind?: number; style?: ViewStyle };
export type RainProps = { count?: number; seed?: number; color?: string; speed?: number; slant?: number; style?: ViewStyle };
export type SparksProps = ParticleOptions & { origin?: readonly [number, number]; gravity?: number };
export type BubblesProps = ParticleOptions;
export type FireworksProps = ParticleOptions & { gravity?: number; period?: number };
export type EmbersProps = ParticleOptions;

const CONFETTI_COLORS = ["#f43f5e", "#f59e0b", "#22c55e", "#38bdf8", "#a855f7", "#facc15"];
const SPARK_COLORS = ["#fde68a", "#fdba74", "#fca5a5", "#ffffff"];
const EMBER_COLORS = ["#fb923c", "#f97316", "#fde047", "#fca5a5"];
const BUBBLE_COLORS = ["#bae6fd", "#7dd3fc", "#e0f2fe"];
const FIREWORK_COLORS = ["#fde68a", "#fb7185", "#93c5fd", "#c4b5fd", "#ffffff"];

function unit(seed: number, index: number, salt: number): number {
  let h = Math.imul(seed | 0, 0x9e3779b1) ^ Math.imul(index | 0, 0x85ebca77) ^ Math.imul(salt | 0, 0xc2b2ae3d);
  h ^= h >>> 16;
  h = Math.imul(h, 0x7feb352d);
  h ^= h >>> 15;
  h = Math.imul(h, 0x846ca68b);
  h ^= h >>> 16;
  return (h >>> 0) / 4294967296;
}

function wrap(value: number): number {
  return value - Math.floor(value);
}

function cycleAge(time: number, period: number, seed: number, index: number): { cycle: number; age: number } {
  const shifted = time + unit(seed, index, 0) * period;
  const cycle = Math.floor(shifted / period);
  return { cycle, age: shifted - cycle * period };
}

function disc(cx: CanvasRenderingContext2D, x: number, y: number, radius: number, color: string, alpha: number): void {
  cx.globalAlpha = alpha;
  cx.fillStyle = color;
  cx.beginPath();
  cx.arc(x, y, radius, 0, Math.PI * 2);
  cx.fill();
}

function particleCount(who: string, value: number | undefined, fallback: number): number {
  return integer(who, "count", value ?? fallback, 1, 5000);
}

function particleSeed(who: string, value: number | undefined): number {
  return integer(who, "seed", value ?? 1, 0, 2147483647);
}

function particleColors(who: string, values: readonly string[] | undefined, fallback: readonly string[]): string[] {
  const list = values ?? fallback;
  if (list.length < 1 || list.length > 16) throw new Error(`${who}: colors takes from 1 to 16 colors, got ${list.length}`);
  return list.map((value) => colorOf(who, "colors", value));
}

function ParticleLayer(props: { paint: Painter; style?: ViewStyle }) {
  if (isAudioPass()) return null;
  const frame = FrameContext().frame;
  const fps = ConfigContext().fps;
  return (
    <Canvas
      style={{ ...FILL, ...props.style }}
      draw={(cx, size) => {
        props.paint(cx, size.width, size.height, frame() / fps);
      }}
    />
  );
}

function confettiPainter(who: string, options: ConfettiProps): Painter {
  const count = particleCount(who, options.count, 120);
  const seed = particleSeed(who, options.seed);
  const colors = particleColors(who, options.colors, CONFETTI_COLORS);
  const gravity = number(who, "gravity", options.gravity ?? 1, 0, 10);
  const speed = number(who, "speed", options.speed ?? 1, 0, 10);
  const lifetime = 4;
  return (cx, width, height, time) => {
    const scale = height / 1080;
    for (let index = 0; index < count; index++) {
      const { cycle, age } = cycleAge(time, lifetime, seed, index);
      const id = index + cycle * count;
      const x = unit(seed, id, 1) * width + drift((unit(seed, id, 2) - 0.5) * 0.4 * width * speed, 0, 1.6, age);
      const y = -0.04 * height + drift((0.2 + 0.25 * unit(seed, id, 3)) * height * speed, 0.55 * height * gravity, 1.6, age);
      const angle = unit(seed, id, 4) * Math.PI * 2 + (unit(seed, id, 5) - 0.5) * 10 * age;
      const flip = Math.cos(unit(seed, id, 6) * Math.PI * 2 + (4 + 6 * unit(seed, id, 7)) * age);
      const w = (10 + 8 * unit(seed, id, 8)) * scale;
      const h = w * 0.45;
      const cosA = Math.cos(angle);
      const sinA = Math.sin(angle);
      cx.globalAlpha = Math.min(1, (lifetime - age) / 0.6);
      cx.fillStyle = colors[id % colors.length];
      cx.setTransform(cosA * flip, sinA * flip, -sinA, cosA, x, y);
      cx.fillRect(-w / 2, -h / 2, w, h);
    }
    cx.setTransform(1, 0, 0, 1, 0, 0);
    cx.globalAlpha = 1;
  };
}

function snowPainter(who: string, options: SnowProps): Painter {
  const count = particleCount(who, options.count, 140);
  const seed = particleSeed(who, options.seed);
  const color = colorOf(who, "color", options.color ?? "#ffffff");
  const speed = number(who, "speed", options.speed ?? 1, 0, 10);
  const wind = number(who, "wind", options.wind ?? 0.012, -1, 1);
  return (cx, width, height, time) => {
    const scale = height / 1080;
    const pad = 8 * scale;
    cx.setTransform(1, 0, 0, 1, 0, 0);
    cx.globalAlpha = 0.85;
    cx.fillStyle = color;
    cx.beginPath();
    for (let index = 0; index < count; index++) {
      const radius = (1.5 + 3.5 * unit(seed, index, 1)) * scale;
      const y = wrap(unit(seed, index, 2) + (0.035 + 0.05 * unit(seed, index, 3)) * speed * time) * (height + 2 * pad) - pad;
      const sway = (0.008 + 0.012 * unit(seed, index, 4)) * width;
      const x =
        wrap(unit(seed, index, 5) + wind * time) * width +
        sway * Math.sin((0.8 + 1.2 * unit(seed, index, 6)) * time + unit(seed, index, 7) * Math.PI * 2);
      cx.moveTo(x + radius, y);
      cx.arc(x, y, radius, 0, Math.PI * 2);
    }
    cx.fill();
    cx.globalAlpha = 1;
  };
}

function rainPainter(who: string, options: RainProps): Painter {
  const count = particleCount(who, options.count, 200);
  const seed = particleSeed(who, options.seed);
  const color = colorOf(who, "color", options.color ?? "#a5c8ff");
  const speed = number(who, "speed", options.speed ?? 1, 0, 10);
  const slant = number(who, "slant", options.slant ?? 12, -60, 60) * (Math.PI / 180);
  return (cx, width, height, time) => {
    const scale = height / 1080;
    cx.setTransform(1, 0, 0, 1, 0, 0);
    cx.globalAlpha = 0.5;
    cx.strokeStyle = color;
    cx.lineWidth = Math.max(1, 1.6 * scale);
    cx.beginPath();
    for (let index = 0; index < count; index++) {
      const length = (30 + 50 * unit(seed, index, 1)) * scale;
      const travel = height + length;
      const fall = (1.1 + 0.6 * unit(seed, index, 2)) * speed * height * time;
      const y = wrap((unit(seed, index, 3) * travel + fall) / travel) * travel - length;
      const x = unit(seed, index, 4) * width;
      cx.moveTo(x, y);
      cx.lineTo(x + Math.sin(slant) * length, y + Math.cos(slant) * length);
    }
    cx.stroke();
    cx.globalAlpha = 1;
  };
}

const GLOW_LAYERS: readonly (readonly [number, number])[] = [
  [4, 0.08],
  [2, 0.3],
  [1, 1],
];

function glowLine(
  cx: CanvasRenderingContext2D,
  x0: number,
  y0: number,
  x1: number,
  y1: number,
  width: number,
  alpha: number,
  color: string,
): void {
  cx.strokeStyle = color;
  cx.beginPath();
  cx.moveTo(x0, y0);
  cx.lineTo(x1, y1);
  for (const [thickness, strength] of GLOW_LAYERS) {
    cx.globalAlpha = alpha * strength;
    cx.lineWidth = width * thickness;
    cx.stroke();
  }
  disc(cx, x1, y1, width * 1.5, color, alpha * 0.35);
  disc(cx, x1, y1, width * 0.6, "#ffffff", alpha);
}

function sparksPainter(who: string, options: SparksProps): Painter {
  const count = particleCount(who, options.count, 120);
  const seed = particleSeed(who, options.seed);
  const colors = particleColors(who, options.colors, SPARK_COLORS);
  const speed = number(who, "speed", options.speed ?? 1, 0, 10);
  const gravity = number(who, "gravity", options.gravity ?? 1, 0, 10);
  const origin = options.origin ?? [0.5, 0.7];
  const ox0 = number(who, "origin x", origin[0], -2, 3);
  const oy0 = number(who, "origin y", origin[1], -2, 3);
  const lifetime = 1.2;
  return (cx, width, height, time) => {
    const scale = height / 1080;
    const ox = ox0 * width;
    const oy = oy0 * height;
    cx.setTransform(1, 0, 0, 1, 0, 0);
    cx.lineCap = "round";
    cx.globalCompositeOperation = "lighter";
    for (let index = 0; index < count; index++) {
      const { cycle, age } = cycleAge(time, lifetime, seed, index);
      const id = index + cycle * count;
      const angle = -Math.PI / 2 + (unit(seed, id, 1) - 0.5) * 1.4;
      const launch = (0.5 + 0.8 * unit(seed, id, 2)) * height * speed;
      const vx = Math.cos(angle) * launch;
      const vy = Math.sin(angle) * launch;
      const gy = 1.1 * height * gravity;
      const tailAge = Math.max(0, age - 0.06);
      const life = Math.max(0, 1 - age / lifetime);
      glowLine(
        cx,
        ox + drift(vx, 0, 2.2, tailAge),
        oy + drift(vy, gy, 2.2, tailAge),
        ox + drift(vx, 0, 2.2, age),
        oy + drift(vy, gy, 2.2, age),
        (1.5 + 2 * life) * scale,
        0.95 * life,
        colors[id % colors.length],
      );
    }
    cx.globalAlpha = 1;
    cx.globalCompositeOperation = "source-over";
  };
}

function bubblesPainter(who: string, options: BubblesProps): Painter {
  const count = particleCount(who, options.count, 60);
  const seed = particleSeed(who, options.seed);
  const colors = particleColors(who, options.colors, BUBBLE_COLORS);
  const speed = number(who, "speed", options.speed ?? 1, 0, 10);
  return (cx, width, height, time) => {
    const scale = height / 1080;
    cx.setTransform(1, 0, 0, 1, 0, 0);
    for (let index = 0; index < count; index++) {
      const radius = (6 + 20 * unit(seed, index, 1)) * scale;
      const rise = (0.04 + 0.07 * unit(seed, index, 2)) * speed;
      const y = height + 2 * radius - wrap(unit(seed, index, 3) + rise * time) * (height + 4 * radius);
      const x =
        unit(seed, index, 4) * width +
        Math.sin(time * (0.6 + unit(seed, index, 5)) + unit(seed, index, 6) * Math.PI * 2) * 0.02 * width;
      const color = colors[index % colors.length];
      cx.globalAlpha = 0.6;
      cx.strokeStyle = color;
      cx.lineWidth = Math.max(1.5 * scale, radius * 0.08);
      cx.beginPath();
      cx.arc(x, y, radius, 0, Math.PI * 2);
      cx.stroke();
      disc(cx, x - radius * 0.35, y - radius * 0.35, radius * 0.22, "#ffffff", 0.7);
    }
    cx.globalAlpha = 1;
  };
}

function fireworksPainter(who: string, options: FireworksProps): Painter {
  const count = particleCount(who, options.count, 56);
  const seed = particleSeed(who, options.seed);
  const colors = particleColors(who, options.colors, FIREWORK_COLORS);
  const speed = number(who, "speed", options.speed ?? 1, 0, 10);
  const gravity = number(who, "gravity", options.gravity ?? 1, 0, 10);
  const period = number(who, "period", options.period ?? 1.7, 0.2, 60);
  const ascent = 0.9;
  const lifetime = 1.5;
  return (cx, width, height, time) => {
    const scale = height / 1080;
    cx.setTransform(1, 0, 0, 1, 0, 0);
    cx.lineCap = "round";
    cx.globalCompositeOperation = "lighter";
    const earliest = Math.ceil((time - ascent - lifetime) / period);
    const latest = Math.floor(time / period);
    for (let burst = earliest; burst <= latest; burst++) {
      const launch = burst * period;
      const bx = width * (0.18 + 0.64 * unit(seed, burst, 1));
      const by = height * (0.2 + 0.25 * unit(seed, burst, 2));
      const color = colors[((burst % colors.length) + colors.length) % colors.length];
      if (time < launch + ascent) {
        const climb = (time - launch) / ascent;
        disc(cx, bx, height - (height - by) * climb, 2.5 * scale, color, 0.9);
        continue;
      }
      const age = time - (launch + ascent);
      if (age > lifetime) continue;
      const life = 1 - age / lifetime;
      for (let spark = 0; spark < count; spark++) {
        const salt = burst * 1000 + spark;
        const angle = ((spark + 0.5 * unit(seed, salt, 3)) / count) * Math.PI * 2;
        const launchSpeed = (0.5 + 0.5 * unit(seed, salt, 4)) * height * speed;
        const vx = Math.cos(angle) * launchSpeed;
        const vy = Math.sin(angle) * launchSpeed;
        const gy = 0.3 * height * gravity;
        const tailAge = Math.max(0, age - 0.2);
        glowLine(
          cx,
          bx + drift(vx, 0, 2.4, tailAge),
          by + drift(vy, gy, 2.4, tailAge),
          bx + drift(vx, 0, 2.4, age),
          by + drift(vy, gy, 2.4, age),
          (1.4 + 2.2 * life) * scale,
          0.95 * Math.sqrt(life),
          color,
        );
      }
    }
    cx.globalAlpha = 1;
    cx.globalCompositeOperation = "source-over";
  };
}

function embersPainter(who: string, options: EmbersProps): Painter {
  const count = particleCount(who, options.count, 90);
  const seed = particleSeed(who, options.seed);
  const colors = particleColors(who, options.colors, EMBER_COLORS);
  const speed = number(who, "speed", options.speed ?? 1, 0, 10);
  const lifetime = 3.2;
  return (cx, width, height, time) => {
    const scale = height / 1080;
    cx.setTransform(1, 0, 0, 1, 0, 0);
    cx.globalCompositeOperation = "lighter";
    for (let index = 0; index < count; index++) {
      const { cycle, age } = cycleAge(time, lifetime, seed, index);
      const id = index + cycle * count;
      const x =
        (0.15 + 0.7 * unit(seed, id, 1)) * width +
        Math.sin(age * (1.5 + 2 * unit(seed, id, 2)) + unit(seed, id, 3) * Math.PI * 2) * 0.03 * width;
      const y = height * 1.02 - drift((0.55 + 0.35 * unit(seed, id, 4)) * height * speed, 0, 0.8, age);
      const life = Math.max(0, 1 - age / lifetime);
      const fade = Math.min(1, age / 0.3) * life;
      const flicker = 0.75 + 0.25 * Math.sin(age * (9 + 6 * unit(seed, id, 5)) + unit(seed, id, 6) * Math.PI * 2);
      const radius = (1.2 + 2.2 * unit(seed, id, 7)) * scale;
      const color = colors[id % colors.length];
      disc(cx, x, y, radius * 4, color, 0.12 * fade * flicker);
      disc(cx, x, y, radius * 2, color, 0.3 * fade * flicker);
      disc(cx, x, y, radius, color, Math.min(1, fade * 2) * flicker);
    }
    cx.globalAlpha = 1;
    cx.globalCompositeOperation = "source-over";
  };
}

export type EmitterProps = {
  rate?: number;
  life?: number;
  origin?: XY | ((frame: number) => XY);
  speed?: number | readonly [number, number];
  angle?: number;
  spread?: number;
  gravity?: number;
  drag?: number;
  turbulence?: { scale: number; strength: number };
  toward?: XY & { strength: number };
  size?: number | readonly [number, number];
  colors?: readonly string[];
  opacity?: number | readonly [number, number];
  shape?: "circle" | "square" | "streak";
  image?: string | ImageAsset;
  seed?: Seed;
  style?: ViewStyle;
};

const MAX_EMITTED = 5000;
const STREAK_SECONDS = 0.05;
const FAR = 1000000;

function pairOf(label: string, value: number | readonly [number, number], min: number, max: number): [number, number] {
  const [first, second] = typeof value === "number" ? [value, value] : value;
  return [number("<Emitter>", label, first, min, max), number("<Emitter>", label, second, min, max)];
}

function pointOf(label: string, point: XY): XY {
  return {
    x: number("<Emitter>", `${label} x`, point.x, -FAR, FAR),
    y: number("<Emitter>", `${label} y`, point.y, -FAR, FAR),
  };
}

function emitterPainter(props: EmitterProps, fps: number): Painter {
  const who = "<Emitter>";
  const rate = number(who, "rate", props.rate ?? 60, 0.01, 100000);
  const life = number(who, "life", props.life ?? 2, 0.01, 600);
  if (rate * life > MAX_EMITTED) {
    throw new Error(`${who}: rate x life must be at most ${MAX_EMITTED} particles, got ${rate * life}`);
  }
  const [slow, fast] = pairOf("speed", props.speed ?? [120, 320], 0, 100000);
  const angle = number(who, "angle", props.angle ?? -90, -36000, 36000);
  const spread = number(who, "spread", props.spread ?? 40, 0, 360);
  const gravity = number(who, "gravity", props.gravity ?? 0, -100000, 100000);
  const drag = number(who, "drag", props.drag ?? 0, 0, 100);
  const [bornSize, endSize] = pairOf("size", props.size ?? [10, 0], 0, 10000);
  const [bornAlpha, endAlpha] = pairOf("opacity", props.opacity ?? [1, 0], 0, 1);
  const colors = particleColors(who, props.colors, ["#ffffff"]);
  const shape = props.shape ?? "circle";
  if (shape !== "circle" && shape !== "square" && shape !== "streak") {
    throw new Error(`${who}: shape must be circle, square or streak, got ${String(shape)}`);
  }
  const turbulence = props.turbulence && {
    scale: number(who, "turbulence scale", props.turbulence.scale, 0, 1000),
    strength: number(who, "turbulence strength", props.turbulence.strength, -100000, 100000),
  };
  const toward = props.toward && {
    ...pointOf("toward", props.toward),
    strength: number(who, "toward strength", props.toward.strength, 0, 1),
  };
  const seed = props.seed ?? 1;
  const pick = typeof seed === "string" ? hashSeed(seed) : integer(who, "seed", seed, 0, 2147483647);
  const { origin, image } = props;
  return (cx, width, height, time) => {
    const last = Math.floor(time * rate) + 1;
    for (let index = Math.max(0, Math.floor((time - life) * rate)); index <= last; index++) {
      const born = index / rate;
      const age = time - born;
      if (age < 0 || age >= life) continue;
      const start = pointOf(
        "origin",
        typeof origin === "function" ? origin(born * fps) : (origin ?? { x: width / 2, y: height / 2 }),
      );
      const heading = ((angle + (unit(pick, index, 1) - 0.5) * spread) * Math.PI) / 180;
      const launch = slow + (fast - slow) * unit(pick, index, 2);
      const at = (when: number): XY => {
        let x = start.x + drift(Math.cos(heading) * launch, 0, drag, when);
        let y = start.y + drift(Math.sin(heading) * launch, gravity, drag, when);
        if (turbulence) {
          const swirl = curlNoise2D(x * turbulence.scale, y * turbulence.scale, { z: when, seed });
          const reach = turbulence.strength * (when / life);
          x += swirl.x * reach;
          y += swirl.y * reach;
        }
        if (toward) {
          const u = when / life;
          const pull = toward.strength * u * u * (3 - 2 * u);
          x += (toward.x - x) * pull;
          y += (toward.y - y) * pull;
        }
        return { x, y };
      };
      const u = age / life;
      const size = bornSize + (endSize - bornSize) * u;
      const alpha = bornAlpha + (endAlpha - bornAlpha) * u;
      if (size <= 0 || alpha <= 0) continue;
      const color = colors[Math.floor(unit(pick, index, 3) * colors.length)];
      const head = at(age);
      cx.globalAlpha = alpha;
      if (image !== undefined) {
        cx.drawImage(image, head.x - size / 2, head.y - size / 2, size, size);
      } else if (shape === "square") {
        cx.fillStyle = color;
        cx.fillRect(head.x - size / 2, head.y - size / 2, size, size);
      } else if (shape === "streak") {
        const tail = at(Math.max(0, age - STREAK_SECONDS));
        cx.strokeStyle = color;
        cx.lineCap = "round";
        cx.lineWidth = size;
        cx.beginPath();
        cx.moveTo(tail.x, tail.y);
        cx.lineTo(head.x, head.y);
        cx.stroke();
      } else {
        disc(cx, head.x, head.y, size / 2, color, alpha);
      }
    }
    cx.globalAlpha = 1;
  };
}

export function Emitter(props: EmitterProps) {
  return <ParticleLayer paint={emitterPainter(props, ConfigContext().fps)} style={props.style} />;
}

export function Confetti(props: ConfettiProps) {
  return <ParticleLayer paint={confettiPainter("<Confetti>", props)} style={props.style} />;
}

export function Snow(props: SnowProps) {
  return <ParticleLayer paint={snowPainter("<Snow>", props)} style={props.style} />;
}

export function Rain(props: RainProps) {
  return <ParticleLayer paint={rainPainter("<Rain>", props)} style={props.style} />;
}

export function Sparks(props: SparksProps) {
  return <ParticleLayer paint={sparksPainter("<Sparks>", props)} style={props.style} />;
}

export function Bubbles(props: BubblesProps) {
  return <ParticleLayer paint={bubblesPainter("<Bubbles>", props)} style={props.style} />;
}

export function Fireworks(props: FireworksProps) {
  return <ParticleLayer paint={fireworksPainter("<Fireworks>", props)} style={props.style} />;
}

export function Embers(props: EmbersProps) {
  return <ParticleLayer paint={embersPainter("<Embers>", props)} style={props.style} />;
}
