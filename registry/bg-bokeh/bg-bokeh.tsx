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

const SHADE = `

fn shade(uv: vec2f) -> vec4f {
  let short = min(nsh.size.x, nsh.size.y);
  let span = nsh.size / short * 1080.0;
  let p = uv * span;
  let cycle = uniforms.frame / uniforms.loop_frames;
  let wash = exp(-length(uv - vec2f(0.3, 0.8)) * 2.4) * 0.22;
  var color = mix(uniforms.background.rgb, uniforms.accent.rgb, wash);
  let warm = mix(uniforms.accent.rgb, uniforms.foreground.rgb, 0.55);
  let cool = mix(uniforms.accent.gbr, uniforms.accent.rgb, 0.55);
  for (var i = 0.0; i < 34.0; i += 1.0) {
    let turn = TAU * (cycle + hash(i, 1u));
    let base = vec2f(hash(i, 2u), hash(i, 3u)) * span;
    let drift = vec2f(cos(turn), sin(turn)) * vec2f(40.0 + 80.0 * hash(i, 4u), 60.0 + 90.0 * hash(i, 5u));
    let near = hash(i, 6u);
    let size = 28.0 + 130.0 * near * near;
    let blur = size * (0.08 + 0.4 * hash(i, 7u));
    let gap = length(p - base - drift);
    let disc = 1.0 - smoothstep(size - blur, size + blur, gap);
    let rim = 1.0 + 0.6 * smoothstep(size * 0.55, size, gap);
    let breathe = 0.75 + 0.25 * sin(TAU * (cycle * 2.0 + hash(i, 8u)));
    let tone = hash(i, 9u);
    var ink = uniforms.accent.rgb;
    if (tone > 0.8) {
      ink = warm;
    } else if (tone > 0.62) {
      ink = cool;
    }
    color = mix(color, ink, clamp(disc * rim * breathe * (0.42 - 0.25 * near), 0.0, 1.0));
  }
  return vec4f(color, 1.0);
}
`;

export type BgBokehProps = {
  loopFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

export function BgBokeh(props: BgBokehProps) {
  const frame = useCurrentFrame();
  const clock = useAnimatedFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const loop = props.loopFrames ?? 240;
  if (!Number.isInteger(loop) || loop < 2) throw new Error(`BgBokeh: loopFrames must be a whole number of at least 2, got ${loop}`);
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
