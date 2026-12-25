import { interpolate, Points3D, random, svgTexture, toBlockTheme, useCurrentFrame, useTheme, type BlockTheme, type Vec3 } from "supermotion";

const STAR = svgTexture(
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><path fill="#fff" d="M32 0Q36 28 64 32Q36 36 32 64Q28 36 0 32Q28 28 32 0Z"/></svg>`,
  64,
  64,
);

export type Sparkles3DProps = {
  position?: Vec3;
  radius?: number;
  count?: number;
  size?: number;
  seed?: number;
  loopFrames?: number;
  theme?: Partial<BlockTheme>;
  durationInFrames?: number;
};

export function Sparkles3D(props: Sparkles3DProps) {
  const frame = useCurrentFrame();
  const theme = { ...toBlockTheme(useTheme()), ...props.theme };
  const loop = props.loopFrames ?? 60;
  if (!Number.isInteger(loop) || loop < 2) throw new Error(`Sparkles3D: loopFrames must be a whole number of at least 2, got ${loop}`);
  const count = props.count ?? 40;
  if (!Number.isInteger(count) || count < 1 || count > 300) throw new Error(`Sparkles3D: count must be a whole number from 1 to 300, got ${count}`);
  const radius = props.radius ?? 1.4;
  if (!(radius > 0 && radius <= 1000)) throw new Error(`Sparkles3D: radius must be above 0 and at most 1000, got ${radius}`);
  const size = props.size ?? 0.16;
  if (!(size > 0 && size <= 100)) throw new Error(`Sparkles3D: size must be above 0 and at most 100, got ${size}`);
  const seed = props.seed ?? 1;
  const draw = (index: number, salt: string): number => random(`sparkles-3d ${seed} ${index} ${salt}`);
  const stars = Array.from({ length: count }, (_, index) => {
    const height = draw(index, "height") * 2 - 1;
    const around = draw(index, "around") * Math.PI * 2;
    const reach = radius * (0.75 + 0.25 * draw(index, "reach"));
    const level = Math.sqrt(1 - height * height) * reach;
    const at: Vec3 = [Math.cos(around) * level, height * reach, Math.sin(around) * level];
    return { at, phase: draw(index, "phase"), big: 0.5 + draw(index, "big") * 0.5 };
  });
  const sizes = (): number[] =>
    stars.map((star) => size * star.big * (0.15 + 0.85 * Math.max(0, Math.sin(((frame() % loop) / loop + star.phase) * Math.PI * 2)) ** 2));
  const fade = (): number => {
    const end = props.durationInFrames;
    if (end === undefined) return 1;
    const limits = { extrapolateLeft: "clamp", extrapolateRight: "clamp" } as const;
    return Math.min(interpolate(frame(), [0, 12], [0, 1], limits), interpolate(frame(), [end - 12, end - 1], [1, 0], limits));
  };
  return (
    <Points3D
      position={props.position}
      positions={stars.map((star) => star.at)}
      sizes={sizes()}
      color={theme.accent}
      opacity={fade()}
      map={STAR}
    />
  );
}
