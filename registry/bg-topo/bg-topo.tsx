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

fn noise(p: vec2f) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let u = f * f * (3.0 - 2.0 * f);
  let row = u32(i32(i.y) + 4096);
  let next = u32(i32(i.y) + 4097);
  let top = mix(hash(i.x, row), hash(i.x + 1.0, row), u.x);
  let bottom = mix(hash(i.x, next), hash(i.x + 1.0, next), u.x);
  return mix(top, bottom, u.y);
}
`;

const SHADE = `

fn height(p: vec2f) -> f32 {
  let turn = TAU * uniforms.frame / uniforms.loop_frames;
  let drift = 0.3 * vec2f(cos(turn), sin(turn));
  let base = noise(p + drift);
  let detail = noise(p * 2.1 + vec2f(7.3, 2.9) - drift);
  return (base * 0.78 + detail * 0.22) * 14.0;
}

fn shade(uv: vec2f) -> vec4f {
  let short = min(nsh.size.x, nsh.size.y);
  let p = (uv - vec2f(0.5)) * nsh.size / short * 2.6;
  let level = height(p);
  let probe = 0.004;
  let slope = vec2f(height(p + vec2f(probe, 0.0)) - level, height(p + vec2f(0.0, probe)) - level) / probe;
  let per_point = max(length(slope) * 2.6 / 1080.0, 0.00001);
  let nearest = floor(level + 0.5);
  let away = abs(level - nearest) / per_point;
  let pixel = 1080.0 / (short * nsh.scale);
  let major = major_of(nearest);
  let half_width = 0.9 + 1.3 * major;
  let line = 1.0 - smoothstep(half_width - pixel, half_width + pixel, away);
  let ground = mix(uniforms.background.rgb, uniforms.accent.rgb, floor(level) / 14.0 * 0.2);
  let ink = mix(uniforms.accent.rgb, uniforms.foreground.rgb, 0.3 * major);
  return vec4f(mix(ground, ink, line * (0.55 + 0.4 * major)), 1.0);
}

fn major_of(level: f32) -> f32 {
  return 1.0 - step(0.5, abs(level % 4.0));
}
`;

export type BgTopoProps = {
  loopFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

export function BgTopo(props: BgTopoProps) {
  const frame = useCurrentFrame();
  const clock = useAnimatedFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const loop = props.loopFrames ?? 240;
  if (!Number.isInteger(loop) || loop < 2) throw new Error(`BgTopo: loopFrames must be a whole number of at least 2, got ${loop}`);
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
          source={SHARED + SHADE}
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
