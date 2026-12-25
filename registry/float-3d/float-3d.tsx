import type { JSX } from "nsh";
import { Group3D, useCurrentFrame, type Vec3 } from "supermotion";

export type Float3DProps = {
  children?: JSX.Element;
  position?: Vec3;
  lift?: number;
  tilt?: number;
  loopFrames?: number;
};

export function Float3D(props: Float3DProps) {
  const frame = useCurrentFrame();
  const loop = props.loopFrames ?? 120;
  if (!Number.isInteger(loop) || loop < 2) throw new Error(`Float3D: loopFrames must be a whole number of at least 2, got ${loop}`);
  const lift = props.lift ?? 0.12;
  if (!(lift >= 0 && lift <= 100)) throw new Error(`Float3D: lift must be from 0 to 100, got ${lift}`);
  const tilt = props.tilt ?? 5;
  if (!(Math.abs(tilt) <= 45)) throw new Error(`Float3D: tilt must be from -45 to 45 degrees, got ${tilt}`);
  const turn = (): number => ((frame() % loop) / loop) * Math.PI * 2;
  const place = (): Vec3 => {
    const [x, y, z] = props.position ?? [0, 0, 0];
    return [x, y + Math.sin(turn()) * lift, z];
  };
  const lean = (): Vec3 => [Math.cos(turn()) * tilt * 0.6, 0, Math.sin(turn() + 1.7) * tilt];
  return (
    <Group3D position={place()} rotation={lean()}>
      {props.children}
    </Group3D>
  );
}
