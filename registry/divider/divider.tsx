import { View } from "nsh";
import { Easing, interpolate, useCurrentFrame } from "supermotion";

export type DividerProps = {
  color?: string;
  width?: number;
  thickness?: number;
  drawInFrames?: number;
};

export function Divider(props: DividerProps) {
  const frame = useCurrentFrame();
  const thickness = () => props.thickness ?? 4;
  const drawn = () =>
    interpolate(frame(), [0, props.drawInFrames ?? 20], [0, 1], {
      easing: Easing.out(Easing.cubic),
      extrapolateLeft: "clamp",
      extrapolateRight: "clamp",
    });
  return (
    <View
      style={{
        width: props.width ?? 480,
        height: thickness(),
        borderRadius: thickness() / 2,
        backgroundColor: props.color ?? "#ffffff",
        transform: [{ scaleX: drawn() }],
      }}
    />
  );
}
