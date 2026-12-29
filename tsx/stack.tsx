import { pixelRatio, ShaderEffect, View, type JSX, type ShaderUniform, type ViewStyle } from "nsh";

import { ConfigContext } from "./host";
import { blankWgslComments } from "./wgsl";

const STACK: ViewStyle = { position: "absolute", left: 0, top: 0, width: "100%", height: "200%" };

const CONTENT_SLOT: ViewStyle = { position: "absolute", left: 0, top: 0, width: "100%", height: "50%", overflow: "hidden" };

const PICTURE_SLOT: ViewStyle = { position: "absolute", left: 0, top: "50%", width: "100%", height: "50%", overflow: "hidden" };

const GRID: ViewStyle = { position: "absolute", left: 0, top: 0, width: "200%", height: "200%" };

const TILE_SLOTS: readonly ViewStyle[] = [
  { position: "absolute", left: 0, top: 0, width: "50%", height: "50%", overflow: "hidden" },
  { position: "absolute", left: "50%", top: 0, width: "50%", height: "50%", overflow: "hidden" },
  { position: "absolute", left: 0, top: "50%", width: "50%", height: "50%", overflow: "hidden" },
  { position: "absolute", left: "50%", top: "50%", width: "50%", height: "50%", overflow: "hidden" },
];

const TILE_OFFSETS: readonly (readonly [string, string])[] = [
  ["0.5", "0.0"],
  ["0.0", "0.5"],
  ["0.5", "0.5"],
];

const MAX_LAYER_PIXELS = 4096;

export function isGradientString(value: string): boolean {
  const trimmed = value.trim().toLowerCase();
  return (
    trimmed === "none" ||
    trimmed.startsWith("linear-gradient(") ||
    trimmed.startsWith("radial-gradient(") ||
    trimmed.startsWith("conic-gradient(")
  );
}

export function Stacked(props: {
  source: string;
  uniforms: Record<string, ShaderUniform>;
  progress?: number;
  style: ViewStyle;
  content: JSX.Element;
  picture: JSX.Element;
}) {
  return (
    <View style={{ ...props.style, overflow: "hidden" }}>
      <ShaderEffect source={props.source} uniforms={props.uniforms} progress={props.progress} style={STACK}>
        <View style={CONTENT_SLOT}>{props.content}</View>
        <View style={PICTURE_SLOT}>{props.picture}</View>
      </ShaderEffect>
    </View>
  );
}

export function Tiled(props: {
  source: string;
  uniforms: Record<string, ShaderUniform>;
  progress?: number;
  style: ViewStyle;
  content: JSX.Element;
  pictures: readonly JSX.Element[];
}) {
  const ratio = pixelRatio();
  const cfg = ConfigContext();
  const tileW = Math.ceil(cfg.width * ratio);
  const tileH = Math.ceil(cfg.height * ratio);
  const gridW = tileW * 2;
  const gridH = tileH * 2;
  if (gridW > MAX_LAYER_PIXELS || gridH > MAX_LAYER_PIXELS) {
    throw new Error(
      `Fx.custom: ${tileW}x${tileH} tile in a 2x2 grid needs ${gridW}x${gridH} device pixels, exceeding the ${MAX_LAYER_PIXELS} limit`,
    );
  }
  return (
    <View style={{ ...props.style, overflow: "hidden" }}>
      <ShaderEffect source={props.source} uniforms={props.uniforms} progress={props.progress} style={GRID}>
        <View style={TILE_SLOTS[0]}>{props.content}</View>
        {props.pictures.map((picture, index) => (
          <View key={index} style={TILE_SLOTS[index + 1]}>
            {picture}
          </View>
        ))}
      </ShaderEffect>
    </View>
  );
}

export type Band = { readonly height: number; readonly key: string };

export function Banded(props: {
  source: string;
  uniforms: Record<string, ShaderUniform>;
  band: Band;
  style: ViewStyle;
  content: JSX.Element;
  picture: JSX.Element;
}) {
  const ratio = pixelRatio();
  // why: NSH renders a layer above 4096 device pixels a side at a lower scale, which would soften the content.
  const extra = Math.ceil(props.band.height / ratio);
  const fits = (ConfigContext().height + extra) * ratio <= 4096;
  const height = fits ? extra : 0;
  return (
    <View style={{ ...props.style, overflow: "hidden" }}>
      <ShaderEffect source={props.source} uniforms={{ ...props.uniforms, band: height }} style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: -height }}>
        <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: height }}>{props.content}</View>
        {fits ? <View style={{ position: "absolute", left: 0, bottom: 0, width: "100%", height }}>{props.picture}</View> : null}
      </ShaderEffect>
    </View>
  );
}

const PROGRAM_CACHE_CAP = 64;

function cacheGet(cache: Map<string, string>, key: string): string | undefined {
  return cache.get(key);
}

function cacheSet(cache: Map<string, string>, key: string, value: string): string {
  if (cache.size >= PROGRAM_CACHE_CAP) {
    const oldest = cache.keys().next().value;
    if (oldest !== undefined) cache.delete(oldest);
  }
  cache.set(key, value);
  return value;
}

const entryNamedCache = new Map<string, string>();
const bandedProgramCache = new Map<string, string>();
const stackedProgramCache = new Map<string, string>();
const tiledProgramCache = new Map<string, string>();

function withEntryNamed(source: string, name: string): string {
  const key = `${name}\0${source}`;
  const cached = cacheGet(entryNamedCache, key);
  if (cached !== undefined) return cached;
  const entry = /\bfn\s+shade\b/.exec(blankWgslComments(source));
  const result = entry
    ? `${source.slice(0, entry.index)}${entry[0].replace("shade", name)}${source.slice(entry.index + entry[0].length)}`
    : source;
  return cacheSet(entryNamedCache, key, result);
}

export function bandedProgram(source: string): string {
  const cached = cacheGet(bandedProgramCache, source);
  if (cached !== undefined) return cached;
  const result = `${withEntryNamed(source, "fx_band_shade")}
fn shade(uv: vec2f) -> vec4f {
  let rows = round(nsh.size.y * nsh.scale);
  let content = rows * (1.0 - uniforms.band / nsh.size.y);
  let y = uv.y * rows;
  if (y > content + 2.0) {
    return vec4f(0.0);
  }
  let last = (content - 0.5) / rows;
  return fx_band_shade(vec2f(uv.x, select(uv.y, last, y > content)));
}
`;
  return cacheSet(bandedProgramCache, source, result);
}

export function stackedProgram(source: string, mapName?: string): string {
  const key = `${mapName ?? ""}\0${source}`;
  const cached = cacheGet(stackedProgramCache, key);
  if (cached !== undefined) return cached;
  const sampler = mapName === undefined ? /\bsample_map\b/g : new RegExp(`\\bsample_${mapName}\\b`, "g");
  const body = withEntryNamed(source, "fx_stack_shade")
    .replace(/\bsample_content\b/g, "fx_stack_content")
    .replace(sampler, "fx_stack_map")
    .replace(/\bnsh\.size\b/g, "fx_stack_size()");
  const result = `${body}
fn fx_stack_size() -> vec2f {
  return nsh.size * vec2f(1.0, 0.5);
}
fn fx_stack_half(p: vec2f, top: f32) -> vec4f {
  if (any(p < vec2f(0.0)) || any(p > vec2f(1.0))) {
    return vec4f(0.0);
  }
  let edge = 0.5 / max(nsh.size.y * nsh.scale, 2.0);
  return sample_content(vec2f(p.x, clamp(p.y * 0.5, edge, 0.5 - edge) + top));
}
fn fx_stack_content(p: vec2f) -> vec4f {
  return fx_stack_half(p, 0.0);
}
fn fx_stack_map(p: vec2f) -> vec4f {
  return fx_stack_half(p, 0.5);
}
fn shade(uv: vec2f) -> vec4f {
  if (uv.y >= 0.5) {
    return vec4f(0.0);
  }
  return fx_stack_shade(vec2f(uv.x, uv.y * 2.0));
}
`;
  return cacheSet(stackedProgramCache, key, result);
}

export function tiledProgram(source: string, names: readonly string[]): string {
  const key = `${names.join(",")}\0${source}`;
  const cached = cacheGet(tiledProgramCache, key);
  if (cached !== undefined) return cached;
  let body = withEntryNamed(source, "fx_stack_shade").replace(/\bsample_content\b/g, "fx_stack_content");
  names.forEach((name, index) => {
    body = body.replace(new RegExp(`\\bsample_${name}\\b`, "g"), `fx_stack_map_${index}`);
  });
  body = body.replace(/\bnsh\.size\b/g, "fx_stack_size()");
  const mapFns = names
    .map((_, index) => {
      const [ox, oy] = TILE_OFFSETS[index];
      return `fn fx_stack_map_${index}(p: vec2f) -> vec4f {\n  return fx_stack_tile(p, vec2f(${ox}, ${oy}));\n}`;
    })
    .join("\n");
  const result = `${body}
fn fx_stack_size() -> vec2f {
  return nsh.size * vec2f(0.5, 0.5);
}
fn fx_stack_tile(p: vec2f, offset: vec2f) -> vec4f {
  if (any(p < vec2f(0.0)) || any(p > vec2f(1.0))) {
    return vec4f(0.0);
  }
  let edge = 0.5 / max(nsh.size * nsh.scale, vec2f(2.0));
  return sample_content(clamp(p * 0.5, edge, vec2f(0.5) - edge) + offset);
}
fn fx_stack_content(p: vec2f) -> vec4f {
  return fx_stack_tile(p, vec2f(0.0, 0.0));
}
${mapFns}
fn shade(uv: vec2f) -> vec4f {
  if (uv.x >= 0.5 || uv.y >= 0.5) {
    return vec4f(0.0);
  }
  return fx_stack_shade(uv * 2.0);
}
`;
  return cacheSet(tiledProgramCache, key, result);
}
