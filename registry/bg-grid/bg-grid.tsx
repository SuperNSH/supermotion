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

fn glow(uv: vec2f) -> f32 {
  let turn = TAU * cycle();
  let center = vec2f(0.5 + 0.28 * cos(turn), 0.45 + 0.22 * sin(turn));
  let d = (uv - center) * nsh.size / max(nsh.size.x, nsh.size.y);
  return exp(-dot(d, d) * 9.0);
}

fn pixel() -> f32 {
  return 1.0 / (unit() * nsh.scale);
}

fn line(distance: f32, half_width: f32) -> f32 {
  return 1.0 - smoothstep(half_width - pixel(), half_width + pixel(), distance);
}

fn paint(uv: vec2f, mask: f32, strength: f32) -> vec4f {
  let light = glow(uv);
  let base = mix(uniforms.background.rgb, uniforms.accent.rgb, 0.22 * light);
  let ink = mix(uniforms.foreground.rgb, uniforms.accent.rgb, clamp(light * 1.6, 0.0, 1.0));
  return vec4f(mix(base, ink, mask * strength * (0.55 + 1.6 * light)), 1.0);
}
`;

const VARIANTS = {
  grid: `
fn shade(uv: vec2f) -> vec4f {
  let cell = 90.0;
  let p = uv * nsh.size / unit() + vec2f(cycle() * cell);
  let d = abs(fract(p / cell + vec2f(0.5)) - vec2f(0.5)) * cell;
  return paint(uv, line(min(d.x, d.y), 1.2), 0.22);
}
`,
  dots: `
fn shade(uv: vec2f) -> vec4f {
  let cell = 54.0;
  let p = uv * nsh.size / unit() + vec2f(cycle() * cell);
  let d = (fract(p / cell) - vec2f(0.5)) * cell;
  return paint(uv, line(length(d), 3.0 + 4.0 * glow(uv)), 0.34);
}
`,
  hexagons: `
fn shade(uv: vec2f) -> vec4f {
  let side = 100.0;
  let step = vec2f(side, side * 1.7320508);
  let p = uv * nsh.size / unit() + vec2f(cycle() * step.x, 0.0);
  let a = (fract(p / step) - vec2f(0.5)) * step;
  let b = (fract(p / step + vec2f(0.5)) - vec2f(0.5)) * step;
  var q = a;
  if (dot(b, b) < dot(a, a)) {
    q = b;
  }
  q = abs(q);
  let edge = side * 0.5 - max(q.x, q.x * 0.5 + q.y * 0.8660254);
  return paint(uv, line(edge, 1.2), 0.24);
}
`,
  stripes: `
fn shade(uv: vec2f) -> vec4f {
  let gap = 120.0;
  let p = uv * nsh.size / unit();
  let along = (p.x + p.y) * 0.70710678 / gap - cycle();
  let d = abs(fract(along) - 0.5) * gap;
  return paint(uv, line(d, gap * 0.25), 0.07);
}
`,
  checks: `
fn shade(uv: vec2f) -> vec4f {
  let cell = 120.0;
  let p = uv * nsh.size / unit() + vec2f(cycle() * cell);
  let d = (fract(p / (2.0 * cell)) - vec2f(0.5)) * 2.0 * cell;
  let near = min(abs(d), vec2f(cell) - abs(d));
  let inside = clamp(min(near.x, near.y) / pixel() + 0.5, 0.0, 1.0);
  let odd = step(0.0, d.x * d.y);
  return paint(uv, mix(0.5, odd, inside), 0.075);
}
`,
};

type BgGridVariant = keyof typeof VARIANTS;

export type BgGridProps = {
  variant?: BgGridVariant;
  loopFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

export function BgGrid(props: BgGridProps) {
  const frame = useCurrentFrame();
  const clock = useAnimatedFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const variant = props.variant ?? "grid";
  if (!Object.hasOwn(VARIANTS, variant)) {
    throw new Error(`BgGrid: variant "${variant}" is not one of ${Object.keys(VARIANTS).join(", ")}`);
  }
  const loop = props.loopFrames ?? 180;
  if (!Number.isInteger(loop) || loop < 2) throw new Error(`BgGrid: loopFrames must be a whole number of at least 2, got ${loop}`);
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
