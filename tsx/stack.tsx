import { pixelRatio, ShaderEffect, View, type JSX, type ShaderUniform, type ViewStyle } from "nsh";

import { ConfigContext } from "./host";
import { blankWgslComments } from "./wgsl";

const STACK: ViewStyle = { position: "absolute", left: 0, top: 0, width: "100%", height: "200%" };

const CONTENT_SLOT: ViewStyle = { position: "absolute", left: 0, top: 0, width: "100%", height: "50%", overflow: "hidden" };

const PICTURE_SLOT: ViewStyle = { position: "absolute", left: 0, top: "50%", width: "100%", height: "50%", overflow: "hidden" };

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

function withEntryNamed(source: string, name: string): string {
  const entry = /\bfn\s+shade\b/.exec(blankWgslComments(source));
  return entry
    ? `${source.slice(0, entry.index)}${entry[0].replace("shade", name)}${source.slice(entry.index + entry[0].length)}`
    : source;
}

export function bandedProgram(source: string): string {
  return `${withEntryNamed(source, "fx_band_shade")}
fn shade(uv: vec2f) -> vec4f {
  let rows = round(nsh.size.y * nsh.scale);
  let content = rows * (1.0 - uniforms.band / nsh.size.y);
  let last = (content - 0.5) / rows;
  return fx_band_shade(vec2f(uv.x, select(uv.y, last, uv.y * rows > content)));
}
`;
}

export function stackedProgram(source: string): string {
  const body = withEntryNamed(source, "fx_stack_shade")
    .replace(/\bsample_content\b/g, "fx_stack_content")
    .replace(/\bsample_map\b/g, "fx_stack_map")
    .replace(/\bnsh\.size\b/g, "fx_stack_size()");
  return `${body}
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
}
