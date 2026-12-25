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
`;

const BODY = `
fn shade(uv: vec2f) -> vec4f {
  let short = min(nsh.size.x, nsh.size.y);
  let horizon = select(0.56, 0.48, nsh.size.x > nsh.size.y);
  let drop = (uv.y - horizon) * nsh.size.y / short;
  let side = (uv.x - 0.5) * nsh.size.x / short;
  let depth = 0.5 / max(drop, 0.002);
  let cell = 0.22;
  let world = vec2f(side * depth, depth) / cell + vec2f(0.5, cycle() * 4.0);
  let away = abs(fract(world + vec2f(0.5)) - vec2f(0.5)) / max(fwidth(world), vec2f(1e-5));
  let near = min(away.x, away.y);
  let width = max(2.4 * unit() * nsh.scale, 1.0);
  let core = clamp(width * 0.5 + 0.5 - near, 0.0, 1.0);
  let halo = exp(-near / (width * 3.0));
  let fog = smoothstep(0.0, 0.3, drop);
  let beat = 1.0 + 0.12 * sin(TAU * cycle());
  let dome = exp(-length(vec2f(side * 0.9, drop * 2.6)) * 3.2) * beat;
  let pale = dot(uniforms.background.rgb, vec3f(0.2126, 0.7152, 0.0722));
  var color = mix(uniforms.background.rgb, uniforms.accent.rgb, clamp(dome * mix(0.75, 0.38, pale) + exp(-abs(drop) * 9.0) * 0.22, 0.0, 1.0));
  let ink = mix(uniforms.accent.rgb, uniforms.foreground.rgb, core * 0.25 * fog);
  color = mix(color, ink, clamp(core * 0.8 + halo * 0.22, 0.0, 1.0) * fog);
  let rim = 1.0 - smoothstep(0.0, 2.5 / (short * nsh.scale) + 0.002, abs(drop));
  color = mix(color, mix(uniforms.accent.rgb, uniforms.foreground.rgb, 0.45), rim * exp(-abs(side) * 1.4));
  return vec4f(color, 1.0);
}
`;

export type BgFloorGridProps = {
  loopFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

export function BgFloorGrid(props: BgFloorGridProps) {
  const frame = useCurrentFrame();
  const clock = useAnimatedFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const loop = props.loopFrames ?? 180;
  if (!Number.isInteger(loop) || loop < 2) throw new Error(`BgFloorGrid: loopFrames must be a whole number of at least 2, got ${loop}`);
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
          source={SHARED + BODY}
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
