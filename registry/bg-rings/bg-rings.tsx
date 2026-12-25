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

fn hash(cell: f32, salt: u32) -> f32 {
  var n = bitcast<u32>(i32(cell)) * 1597334673u ^ (salt + 1u) * 3812015801u;
  n = (n ^ (n >> 16u)) * 2246822519u;
  n = n ^ (n >> 13u);
  return f32(n >> 8u) / 16777216.0;
}
`;

const VARIANTS = {
  ripple: `

fn shade(uv: vec2f) -> vec4f {
  let short = min(nsh.size.x, nsh.size.y);
  let p = (uv - vec2f(0.5)) * nsh.size / short * 1080.0;
  let radius = length(p);
  let reach = 540.0 * length(nsh.size) / short;
  let pixel = 1080.0 / (short * nsh.scale);
  let cycle = uniforms.frame / uniforms.loop_frames;
  let wave = radius / 190.0 - cycle * 3.0;
  let away = abs(fract(wave) - 0.5) * 190.0;
  let fade = pow(clamp(1.0 - radius / reach, 0.0, 1.0), 1.4);
  let line = 1.0 - smoothstep(3.0 - pixel, 3.0 + pixel, away);
  let halo = exp(-away * away / 900.0) * 0.3;
  var color = mix(uniforms.background.rgb, uniforms.accent.rgb, exp(-radius / 260.0) * 0.5);
  color = mix(color, uniforms.accent.rgb, clamp((line + halo) * fade * 1.3, 0.0, 1.0));
  return vec4f(color, 1.0);
}
`,
  radar: `

fn shade(uv: vec2f) -> vec4f {
  let short = min(nsh.size.x, nsh.size.y);
  let p = (uv - vec2f(0.5)) * nsh.size / short * 1080.0;
  let radius = length(p);
  let pixel = 1080.0 / (short * nsh.scale);
  let cycle = uniforms.frame / uniforms.loop_frames;
  let around = atan2(p.y, p.x) / TAU;
  let behind = fract(cycle * 2.0 - around);
  let inside = 1.0 - smoothstep(480.0 - pixel, 480.0 + pixel, radius);
  let ring = abs(fract(radius / 120.0 + 0.5) - 0.5) * 120.0;
  let spokes = min(abs(p.x), abs(p.y));
  let grid = max(1.0 - smoothstep(1.2, 1.2 + pixel, ring), 1.0 - smoothstep(1.0, 1.0 + pixel, spokes));
  var color = mix(uniforms.background.rgb, uniforms.accent.rgb, inside * 0.08);
  color = mix(color, uniforms.accent.rgb, grid * step(radius, 481.0) * 0.45);
  color = mix(color, uniforms.accent.rgb, pow(1.0 - behind, 4.0) * inside * 0.6);
  let edge = behind * TAU * radius;
  color = mix(color, uniforms.foreground.rgb, (1.0 - smoothstep(2.0, 2.0 + pixel, edge)) * inside);
  for (var i = 0.0; i < 7.0; i += 1.0) {
    let angle = hash(i, 1u);
    let at = (110.0 + 340.0 * hash(i, 2u)) * vec2f(cos(TAU * angle), sin(TAU * angle));
    let since = fract(cycle * 2.0 - angle);
    let gap = length(p - at);
    let dot_ink = exp(-gap * gap / 160.0) * pow(1.0 - since, 3.0);
    color = mix(color, uniforms.foreground.rgb, clamp(dot_ink * 1.4, 0.0, 1.0));
  }
  return vec4f(color, 1.0);
}
`,
};

type BgRingsVariant = keyof typeof VARIANTS;

export type BgRingsProps = {
  variant?: BgRingsVariant;
  loopFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

export function BgRings(props: BgRingsProps) {
  const frame = useCurrentFrame();
  const clock = useAnimatedFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const variant = props.variant ?? "ripple";
  if (!Object.hasOwn(VARIANTS, variant)) {
    throw new Error(`BgRings: variant "${variant}" is not one of ${Object.keys(VARIANTS).join(", ")}`);
  }
  const loop = props.loopFrames ?? 180;
  if (!Number.isInteger(loop) || loop < 2) throw new Error(`BgRings: loopFrames must be a whole number of at least 2, got ${loop}`);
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
