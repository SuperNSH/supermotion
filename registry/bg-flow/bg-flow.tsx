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

fn fbm(p: vec2f) -> f32 {
  var q = p;
  var sum = 0.0;
  var amp = 0.53;
  for (var i = 0; i < 4; i++) {
    sum += amp * noise(q);
    q = mat2x2f(1.6, 1.2, -1.2, 1.6) * q + vec2f(3.1, 1.7);
    amp *= 0.48;
  }
  return sum;
}

fn soft(p: vec2f) -> f32 {
  return 0.72 * noise(p) + 0.28 * noise(p * 2.03 + vec2f(17.1, 9.2));
}

fn orbit(radius: f32, phase: f32) -> vec2f {
  let turn = TAU * (cycle() + phase);
  return radius * vec2f(cos(turn), sin(turn));
}

fn place(uv: vec2f) -> vec2f {
  return (uv - vec2f(0.5)) * nsh.size / min(nsh.size.x, nsh.size.y);
}
`;

const VARIANTS = {
  silk: `
fn shade(uv: vec2f) -> vec4f {
  let p = mat2x2f(0.866, -0.5, 0.5, 0.866) * place(uv);
  let bend = soft(p * 1.1 + orbit(0.4, 0.0));
  let sway = soft(p * 1.4 + vec2f(5.2, 1.3) + orbit(0.35, 0.25));
  let fold = p.x * 8.0 + bend * 7.0 + 1.6 * sin(p.y * 2.3 + sway * 4.0);
  let wide = 0.5 + 0.5 * sin(fold);
  let fine = 0.5 + 0.5 * sin(fold * 1.9 + p.y * 3.0 + sway * 6.0);
  let body = wide * (0.72 + 0.28 * fine);
  var color = mix(uniforms.background.rgb, uniforms.accent.rgb, 0.06 + 0.82 * body);
  color = mix(color, uniforms.foreground.rgb, pow(wide, 18.0) * (0.25 + 0.45 * fine));
  return vec4f(color, 1.0);
}
`,
  "liquid-metal": `
fn surface(p: vec2f) -> f32 {
  let warp = vec2f(soft(p + orbit(0.4, 0.0)), soft(p + vec2f(4.3, 2.8) + orbit(0.4, 0.3)));
  return soft(p + 2.2 * warp);
}

fn shade(uv: vec2f) -> vec4f {
  let p = place(uv) * 1.5;
  let height = surface(p);
  let slope = vec2f(surface(p + vec2f(0.01, 0.0)) - height, surface(p + vec2f(0.0, 0.01)) - height) / 0.01;
  let normal = normalize(vec3f(-slope * 0.7, 1.0));
  let mirror = 0.5 + 0.5 * sin(normal.x * 4.0 + normal.y * 6.0 + height * 9.0);
  let glint = pow(max(dot(normal, normalize(vec3f(-0.5, -0.6, 0.62))), 0.0), 24.0);
  var color = mix(uniforms.background.rgb, uniforms.accent.rgb, smoothstep(0.1, 0.75, mirror));
  color = mix(color, uniforms.foreground.rgb, clamp(smoothstep(0.78, 1.0, mirror) * 0.8 + glint * 0.7, 0.0, 1.0));
  return vec4f(color, 1.0);
}
`,
  "domain-warp": `
fn shade(uv: vec2f) -> vec4f {
  let p = place(uv) * 1.6;
  let q = vec2f(fbm(p + orbit(0.3, 0.0)), fbm(p + vec2f(5.2, 1.3) + orbit(0.3, 0.33)));
  let r = vec2f(fbm(p + 2.6 * q + vec2f(1.7, 9.2) + orbit(0.25, 0.5)), fbm(p + 2.6 * q + vec2f(8.3, 2.8)));
  let n = fbm(p + 2.6 * r);
  var color = mix(uniforms.background.rgb, uniforms.accent.rgb, smoothstep(0.28, 0.68, n));
  let second = mix(uniforms.accent.gbr, uniforms.accent.rgb, 0.35);
  color = mix(color, second, smoothstep(0.42, 0.72, q.x) * 0.75);
  color = mix(color, uniforms.foreground.rgb, smoothstep(0.52, 0.82, r.y) * 0.45);
  color = mix(color, uniforms.background.rgb, smoothstep(0.5, 0.75, q.y) * 0.55);
  return vec4f(color, 1.0);
}
`,
};

type BgFlowVariant = keyof typeof VARIANTS;

export type BgFlowProps = {
  variant?: BgFlowVariant;
  loopFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

export function BgFlow(props: BgFlowProps) {
  const frame = useCurrentFrame();
  const clock = useAnimatedFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const variant = props.variant ?? "silk";
  if (!Object.hasOwn(VARIANTS, variant)) {
    throw new Error(`BgFlow: variant "${variant}" is not one of ${Object.keys(VARIANTS).join(", ")}`);
  }
  const loop = props.loopFrames ?? 240;
  if (!Number.isInteger(loop) || loop < 2) throw new Error(`BgFlow: loopFrames must be a whole number of at least 2, got ${loop}`);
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
