import { computed, View, type ViewStyle } from "nsh";

import { Effects, Fx } from "./effects";
import { FrameContext, isAudioPass } from "./host";
import { random } from "./math";
import { Path, type PathProps } from "./shapes";
import { atLeast, fail } from "./text-layout";

export type BeamProps = {
  d: PathProps["d"];
  color?: string;
  width?: number;
  flicker?: number;
  seed?: number;
  bloom?: number;
  draw?: PathProps["draw"];
  style?: ViewStyle;
};

const FILL: ViewStyle = { position: "absolute", left: 0, top: 0, width: "100%", height: "100%" };

export function Beam(props: BeamProps) {
  if (isAudioPass()) return null;
  const width = atLeast("Beam", "width", props.width ?? 8, 0);
  const flicker = atLeast("Beam", "flicker", props.flicker ?? 0.2, 0);
  if (flicker > 1) fail("Beam", `flicker must be from 0 to 1, not ${flicker}`);
  const seed = props.seed ?? 0;
  const bloom = atLeast("Beam", "bloom", props.bloom ?? 0.8, 0);
  const frame = FrameContext().frame;
  const level = computed(() => 1 - flicker * random(`beam:${seed}:${frame()}`));
  const taper = { start: width * 4, end: width * 4 };
  const outerBlur = `blur(${width * 1.2}px)`;
  const innerBlur = `blur(${width * 0.5}px)`;
  const bloomChain = bloom > 0 ? [Fx.bloom({ intensity: bloom, threshold: 0.4, radius: Math.min(width, 8) })] : null;
  const line = (color: string, strokeWidth: number) => (
    <Path d={props.d} stroke={color} strokeWidth={strokeWidth} taper={taper} draw={props.draw} />
  );
  const glow = (scale: number, blurFilter: string, alpha: number) => (
    <View style={{ ...FILL, opacity: alpha * level(), filter: blurFilter }}>
      {line(props.color ?? "#38bdf8", width * scale)}
    </View>
  );
  const layers = () => (
    <View style={FILL}>
      {glow(5, outerBlur, 0.5)}
      {glow(2.4, innerBlur, 0.9)}
      {line("#ffffff", width)}
    </View>
  );
  return (
    <View style={{ ...FILL, ...props.style }}>
      {bloomChain !== null ? <Effects chain={bloomChain}>{layers()}</Effects> : layers()}
    </View>
  );
}
