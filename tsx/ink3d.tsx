import { parseColor } from "./color-parse";
import { Effects, Fx } from "./effects";
import { ConfigContext, FrameContext } from "./host";
import { hashSeed } from "./math";
import { objectIds, read, ShotBox, type ShotChildren3D, shotPicture, within } from "./shot3d";
import type { Output3D, Vec2 } from "./three";

export type Ink3DProps = ShotChildren3D & {
  width?: number;
  color?: string;
  ids?: readonly number[] | Readonly<Record<number, number>>;
  crease?: number;
  depthRange?: Vec2;
  wobble?: number;
  boil?: number;
  seed?: string | number;
};

const MAX_WIDTH = 12;
const MAX_RULES = 32;
const DEPTH_SPAN = 2.5;
const MAX_SHADER_SEED = 0xffffff;

const INK_WGSL = `
struct Uniforms {
  color: vec4f,
  rules: array<vec4f, ${MAX_RULES}>,
  rule_count: u32,
  every: f32,
  reach: f32,
  crease: f32,
  depth_from: f32,
  depth_to: f32,
  flat_view: u32,
  wobble: f32,
  seed: u32,
}

struct Tap {
  normal: vec3f,
  id: f32,
  depth: f32,
}

fn ink_hash(cell: vec2f, salt: u32) -> f32 {
  let at = vec2u(vec2i(cell) + vec2i(32768));
  var h = (at.x * 0x9e3779b1u) ^ (at.y * 0x85ebca77u) ^ (salt * 0xc2b2ae3du);
  h = (h ^ (h >> 15u)) * 0x2c1b3c6du;
  h = (h ^ (h >> 12u)) * 0x297a2d39u;
  h = h ^ (h >> 15u);
  return f32(h >> 8u) / 16777216.0;
}

fn ink_noise(p: vec2f, salt: u32) -> f32 {
  let cell = floor(p);
  let f = p - cell;
  let k = f * f * (vec2f(3.0) - 2.0 * f);
  let top = mix(ink_hash(cell, salt), ink_hash(cell + vec2f(1.0, 0.0), salt), k.x);
  let low = mix(ink_hash(cell + vec2f(0.0, 1.0), salt), ink_hash(cell + vec2f(1.0, 1.0), salt), k.x);
  return mix(top, low, k.y) * 2.0 - 1.0;
}

fn ink_pixels() -> vec2f {
  return max(round(nsh.size * nsh.scale), vec2f(1.0));
}

fn ink_inside(p: vec2f) -> vec2f {
  let half_pixel = 0.5 / ink_pixels();
  return clamp(p, half_pixel, vec2f(1.0) - half_pixel);
}

fn ink_id(p: vec2f) -> f32 {
  let pixels = ink_pixels();
  return round(sample_ids((floor(p * pixels) + vec2f(0.5)) / pixels).r * 255.0);
}

fn ink_tap(p: vec2f) -> Tap {
  let at = ink_inside(p);
  let n = sample_content(at);
  let depth = mix(uniforms.depth_from, uniforms.depth_to, sample_depth(at).r);
  return Tap(n.rgb * n.a, ink_id(at), max(depth, 1.0e-4));
}

fn ink_other_id(p: vec2f, id: f32) -> f32 {
  let pixels = ink_pixels();
  let grid = ink_inside(p) * pixels - vec2f(0.5);
  let corner = floor(grid);
  let f = grid - corner;
  let low = vec2f(0.5) / pixels;
  let high = vec2f(1.0) - low;
  let ids = vec4f(
    ink_id(clamp((corner + vec2f(0.5, 0.5)) / pixels, low, high)),
    ink_id(clamp((corner + vec2f(1.5, 0.5)) / pixels, low, high)),
    ink_id(clamp((corner + vec2f(0.5, 1.5)) / pixels, low, high)),
    ink_id(clamp((corner + vec2f(1.5, 1.5)) / pixels, low, high)),
  );
  let differs = select(vec4f(0.0), vec4f(1.0), ids != vec4f(id));
  return mix(mix(differs.x, differs.y, f.x), mix(differs.z, differs.w, f.x), f.y);
}

fn ink_width(id: f32) -> f32 {
  for (var i = 0u; i < uniforms.rule_count; i++) {
    if (uniforms.rules[i].x == id) {
      return uniforms.rules[i].y;
    }
  }
  return uniforms.every;
}

fn ink_least_step(depth: f32) -> f32 {
  let grain = (uniforms.depth_to - uniforms.depth_from) / 255.0;
  return max(depth * 0.03, grain * 2.0);
}

fn ink_step(a: f32, b: f32, c: f32) -> f32 {
  if (max(a, max(b, c)) > uniforms.depth_to * 0.998) {
    return 0.0;
  }
  let bend = select(abs(1.0 / a + 1.0 / c - 2.0 / b) * b * b, abs(a + c - 2.0 * b), uniforms.flat_view != 0u) * 0.5;
  let least = ink_least_step(b);
  return smoothstep(least, least * 1.6, bend);
}

fn ink_edge_width(a: Tap, b: Tap) -> f32 {
  let nearer = select(a.id, b.id, b.depth < a.depth);
  let touching = abs(a.depth - b.depth) < ink_least_step(a.depth);
  return select(ink_width(nearer), max(ink_width(a.id), ink_width(b.id)), touching);
}

fn shade(uv: vec2f) -> vec4f {
  let pixels = ink_pixels();
  let at = uv * nsh.size;
  let drift = vec2f(ink_noise(at / 34.0, uniforms.seed), ink_noise(at / 34.0, uniforms.seed + 1u));
  let press = 1.0 - min(uniforms.wobble, 1.0) * 0.3 * (1.0 + ink_noise(at / 52.0, uniforms.seed + 2u));
  let here = uv + drift * uniforms.wobble * uniforms.reach / nsh.size;
  let reach = uniforms.reach * nsh.scale;
  let rings = i32(clamp(ceil(reach), 2.0, 12.0));
  let turns = i32(clamp(ceil(reach * 2.0), 8.0, 24.0));
  let middle = ink_tap(here);
  let crease_low = sin(uniforms.crease * 0.0087266463);
  var ink = 0.0;
  for (var turn = 0; turn < turns; turn++) {
    let angle = 6.2831853 * f32(turn) / f32(turns);
    let way = vec2f(cos(angle), sin(angle));
    var before = middle;
    var last = middle;
    for (var ring = 1; ring <= rings; ring++) {
      let radius = reach * f32(ring) / f32(rings);
      let p = here + way * radius / pixels;
      let tap = ink_tap(p);
      let creased = smoothstep(crease_low, min(crease_low * 1.6, 1.0), distance(tap.normal, before.normal));
      var edge = max(creased, ink_other_id(p, before.id));
      if (ring > 1) {
        edge = max(edge, ink_step(before.depth, last.depth, tap.depth));
      }
      let width = ink_edge_width(before, tap);
      if (width > 0.0) {
        ink = max(ink, edge * clamp(width * nsh.scale * press - radius + 1.0, 0.0, 1.0));
      }
      before = last;
      last = tap;
    }
  }
  return vec4f(uniforms.color.rgb, uniforms.color.a * ink);
}
`;

function widthRules(width: number, ids: Ink3DProps["ids"]): { every: number; reach: number; rules: number[][] } {
  const component = "Ink3D";
  if (ids === undefined) return { every: width, reach: width, rules: [] };
  const listed: [number, number][] = Array.isArray(ids)
    ? ids.map((id): [number, number] => [id, width])
    : Object.entries(ids).map(([id, own]): [number, number] => [Number(id), within(component, `ids[${id}]`, own, 0, MAX_WIDTH)]);
  objectIds(component, listed.map(([id]) => id));
  if (listed.length > MAX_RULES) throw new Error(`${component}: ids takes at most ${MAX_RULES} ids, got ${listed.length}`);
  return { every: 0, reach: Math.max(...listed.map(([, own]) => own)), rules: listed.map(([id, own]) => [id, own, 0, 0]) };
}

function depthRangeOf(props: Ink3DProps): Vec2 {
  const component = "Ink3D";
  if (props.depthRange !== undefined) {
    const [from, to] = props.depthRange;
    within(component, "depthRange[0]", from, 0);
    if (!(Number.isFinite(to) && to > from)) throw new Error(`${component}: depthRange must be [near, far] with near below far, got ${JSON.stringify(props.depthRange)}`);
    return [from, to];
  }
  const camera = read(props.scene.camera);
  if ("src" in camera) return [camera.near ?? 0.1, camera.far ?? 100];
  const { position, target } = camera;
  const distance = Math.hypot(position[0] - target[0], position[1] - target[1], position[2] - target[2]);
  return [0, Math.max(distance, 1e-3) * DEPTH_SPAN];
}

function isOrthographic(props: Ink3DProps): boolean {
  const camera = read(props.scene.camera);
  return !("src" in camera) && camera.orthoHeight !== undefined;
}

export function Ink3D(props: Ink3DProps) {
  const component = "Ink3D";
  const frame = FrameContext().frame;
  const { fps } = ConfigContext();
  const picture = shotPicture(component, props);
  const redraw = () => Math.floor((Math.max(0, frame()) / fps) * within(component, "boil", props.boil ?? 0, 0, 120) + 1e-6);
  const uniforms = () => {
    const color = props.color ?? "#14101a";
    parseColor(color, component);
    const { every, reach, rules } = widthRules(within(component, "width", props.width ?? 2, 0, MAX_WIDTH), props.ids);
    const [from, to] = depthRangeOf(props);
    return {
      color,
      rules: Array.from({ length: MAX_RULES }, (_, index) => rules[index] ?? [0, 0, 0, 0]),
      rule_count: rules.length,
      every,
      reach,
      crease: within(component, "crease", props.crease ?? 30, 1, 120),
      depth_from: from,
      depth_to: to,
      flat_view: isOrthographic(props) ? 1 : 0,
      wobble: within(component, "wobble", props.wobble ?? 0, 0, 4),
      seed: hashSeed(`${props.seed ?? 0}:${redraw()}`) % MAX_SHADER_SEED,
    };
  };
  const depth = (): Output3D => {
    const [near, far] = depthRangeOf(props);
    return { kind: "depth", near, far };
  };
  const maps = { ids: () => picture({ output: "objectId" }), depth: () => picture({ output: depth }) };
  return (
    <ShotBox scene={props.scene}>
      {picture()}
      <Effects chain={[Fx.custom({ source: INK_WGSL, uniforms: uniforms(), maps })]}>{picture({ output: "normal" })}</Effects>
    </ShotBox>
  );
}
