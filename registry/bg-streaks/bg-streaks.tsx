import { Shader, View } from "nsh";
import { interpolate, toBlockTheme, useAnimatedFrame, useCurrentFrame, useTheme, type BlockTheme } from "supermotion";

const SHARED = `
struct Uniforms {
  frame: f32,
  loop_frames: f32,
  accent: vec4f,
  foreground: vec4f,
  background: vec4f,
}

const TAU: f32 = 6.2831853;

fn unit() -> f32 {
  return min(nsh.size.x, nsh.size.y) / 1080.0;
}

fn cycle() -> f32 {
  return uniforms.frame / uniforms.loop_frames;
}

fn hash(cell: f32, salt: u32) -> f32 {
  var n = bitcast<u32>(i32(cell)) * 1597334673u ^ (salt + 1u) * 3812015801u;
  n = (n ^ (n >> 16u)) * 2246822519u;
  n = n ^ (n >> 13u);
  return f32(n >> 8u) / 16777216.0;
}
`;

const VARIANTS = {
  meteors: `
fn shade(uv: vec2f) -> vec4f {
  let p = (uv - vec2f(0.5)) * nsh.size / unit();
  let way = vec2f(-0.5, 0.8660254);
  let along = dot(p, way);
  let across = dot(p, vec2f(way.y, -way.x));
  let pixel = 1.0 / (unit() * nsh.scale);
  let glow = exp(-dot(uv - vec2f(0.8, 0.0), uv - vec2f(0.8, 0.0)) * 2.2);
  var color = mix(uniforms.background.rgb, uniforms.accent.rgb, glow * 0.22);
  let first = floor(across / 85.0);
  for (var i = -1.0; i <= 1.0; i += 1.0) {
    let lane = first + i;
    if (hash(lane, 1u) > 0.85) {
      continue;
    }
    let speed = 1.0 + floor(hash(lane, 2u) * 3.0);
    let head = (fract(cycle() * speed + hash(lane, 3u)) - 0.5) * 3400.0;
    let tail = 160.0 + 360.0 * hash(lane, 4u);
    let offset = across - (lane + 0.2 + 0.6 * hash(lane, 5u)) * 85.0;
    let behind = head - along;
    let fade = clamp(1.0 - behind / tail, 0.0, 1.0) * step(0.0, behind);
    let thick = 0.6 + 2.2 * fade;
    let body = (1.0 - smoothstep(thick - pixel, thick + pixel, abs(offset))) * fade;
    let spark = exp(-(offset * offset + behind * behind) / 60.0);
    let ink = mix(uniforms.accent.rgb, uniforms.foreground.rgb, fade * fade * fade);
    color = mix(color, ink, clamp(body + spark, 0.0, 1.0) * (0.55 + 0.45 * hash(lane, 6u)));
  }
  return vec4f(color, 1.0);
}
`,
  beams: `
fn shade(uv: vec2f) -> vec4f {
  let p = (uv - vec2f(0.5, -0.22)) * nsh.size / max(nsh.size.x, nsh.size.y);
  let angle = atan2(p.x, p.y);
  let spread = atan2(0.5 * nsh.size.x, 0.72 * nsh.size.y);
  var color = uniforms.background.rgb;
  for (var i = 0.0; i < 7.0; i += 1.0) {
    let turn = TAU * (cycle() * (1.0 + floor(hash(i, 1u) * 2.0)) + hash(i, 2u));
    let center = ((i - 3.0) / 3.2 + 0.11 * sin(turn)) * spread;
    let width = (0.03 + 0.07 * hash(i, 3u)) * spread;
    let gap = (angle - center) / width;
    let power = 0.34 + 0.26 * sin(TAU * (cycle() + hash(i, 4u)));
    let ink = mix(uniforms.accent.rgb, uniforms.foreground.rgb, 0.35 * step(0.7, hash(i, 5u)));
    color = mix(color, ink, clamp(exp(-gap * gap) * power * exp(-length(p) * 1.1), 0.0, 1.0));
  }
  color = mix(color, uniforms.accent.rgb, exp(-length(p - vec2f(0.0, 0.1)) * 7.0) * 0.8);
  return vec4f(color, 1.0);
}
`,
  "speed-lines": `
fn shade(uv: vec2f) -> vec4f {
  let p = (uv - vec2f(0.5)) * nsh.size / unit();
  let radius = length(p);
  let reach = 0.5 * length(nsh.size) / unit();
  let around = (atan2(p.y, p.x) / TAU + 0.5) * 180.0;
  let ray = floor(around) % 180.0;
  let speed = 3.0 + floor(hash(ray, 1u) * 5.0);
  let turn = TAU * (cycle() * speed + hash(ray, 2u));
  let inner = reach * (0.4 + 0.3 * hash(ray, 3u) + 0.12 * sin(turn));
  let grow = clamp((radius - inner) / (reach * 0.45), 0.0, 1.0);
  let half_width = 0.42 * grow * hash(ray, 4u);
  let soft = 180.0 / (TAU * max(radius, 1.0) * unit() * nsh.scale);
  let body = 1.0 - smoothstep(half_width - soft, half_width + soft, abs(fract(around) - 0.5));
  var color = mix(uniforms.background.rgb, uniforms.accent.rgb, 0.16 * smoothstep(0.2, 1.0, radius / reach));
  let ink = mix(uniforms.accent.rgb, uniforms.foreground.rgb, step(0.65, hash(ray, 5u)) * 0.75);
  color = mix(color, ink, body * step(0.001, grow) * step(hash(ray, 6u), 0.75) * 0.85);
  return vec4f(color, 1.0);
}
`,
};

type BgStreaksVariant = keyof typeof VARIANTS;

export type BgStreaksProps = {
  variant?: BgStreaksVariant;
  loopFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

export function BgStreaks(props: BgStreaksProps) {
  const frame = useCurrentFrame();
  const clock = useAnimatedFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const variant = props.variant ?? "meteors";
  if (!Object.hasOwn(VARIANTS, variant)) {
    throw new Error(`BgStreaks: variant "${variant}" is not one of ${Object.keys(VARIANTS).join(", ")}`);
  }
  const loop = props.loopFrames ?? 180;
  if (!Number.isInteger(loop) || loop < 2) throw new Error(`BgStreaks: loopFrames must be a whole number of at least 2, got ${loop}`);
  const fade = (): number => {
    const end = props.durationInFrames;
    if (end === undefined) return 1;
    const limits = { extrapolateLeft: "clamp", extrapolateRight: "clamp" } as const;
    return Math.min(interpolate(frame(), [0, 15], [0, 1], limits), interpolate(frame(), [end - 15, end - 1], [1, 0], limits));
  };
  return (
    <View style={{ position: "absolute", left: 0, top: 0, width: "100%", height: "100%", backgroundColor: theme.background }}>
      <View style={{ width: "100%", height: "100%", opacity: fade() }}>
        <Shader
          source={SHARED + VARIANTS[variant]}
          uniforms={{
            // why: the clock can sit a few ulps under a whole frame, which would wrap to the end of the loop.
            frame: clock.add(0.001).mod(loop),
            loop_frames: loop,
            accent: theme.accent,
            foreground: theme.foreground,
            background: theme.background,
          }}
          style={{ width: "100%", height: "100%" }}
        />
      </View>
    </View>
  );
}
