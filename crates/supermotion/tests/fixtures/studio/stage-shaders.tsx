import { mount, ShaderEffect, View } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";

import { BLUR_SOURCE, LOOK_SOURCE, lookUniforms, SHADOW_SOURCE, shadowUniforms } from "../../../../../tsx/native-studio-stage-look";
import { defaultLayer, DEFAULT_FILTERS, FILTER_NAMES, type FilterName } from "../../../../../tsx/native-studio-state";

const SIZE = 60;
const SHADOWS = [
  { color: "#ff0000", x: 10, y: 0, blur: 0, inset: false },
  { color: "#0000ff", x: 0, y: 15, blur: 0, inset: false },
];

const at = (column: number) => ({ position: "absolute", left: column * SIZE, top: 0, width: SIZE, height: SIZE }) as const;

function look(filterOrder: readonly FilterName[]) {
  return lookUniforms({ ...defaultLayer("shape", "rect", 30), filters: { ...DEFAULT_FILTERS, brightness: 2, invert: 1 }, filterOrder }, SIZE, SIZE, 0);
}

function Scene() {
  const inverted = FILTER_NAMES.filter((name) => name !== "invert");
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <ShaderEffect source={SHADOW_SOURCE} uniforms={shadowUniforms(SHADOWS)} style={at(0)}>
        <View style={{ position: "absolute", left: 20, top: 20, width: 20, height: 20, backgroundColor: "#ffffff" }} />
      </ShaderEffect>
      <ShaderEffect source={LOOK_SOURCE} uniforms={look(FILTER_NAMES)} style={at(1)}>
        <View style={{ width: SIZE, height: SIZE, backgroundColor: "#808080" }} />
      </ShaderEffect>
      <ShaderEffect source={LOOK_SOURCE} uniforms={look(["invert", ...inverted])} style={at(2)}>
        <View style={{ width: SIZE, height: SIZE, backgroundColor: "#808080" }} />
      </ShaderEffect>
      <ShaderEffect source={BLUR_SOURCE} uniforms={{ along: [2, 0, 0, 0] }} style={at(3)}>
        <View style={{ width: SIZE, height: SIZE, backgroundColor: "#ffffff" }} />
      </ShaderEffect>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="main" width={SIZE * 4} height={SIZE} fps={30} durationInFrames={2} component={Scene} />);
