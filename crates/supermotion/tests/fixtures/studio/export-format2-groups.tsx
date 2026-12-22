import { Text, View } from "nsh";
import { AbsoluteFill, Sequence, Easing, Ellipse, Layer, interpolate, keyframes, useCurrentFrame } from "supermotion";

const EASE = {
  linear: Easing.linear,
  easeIn: Easing.in(Easing.cubic),
  easeOut: Easing.out(Easing.cubic),
  easeInOut: Easing.inOut(Easing.cubic),
  spring: (t: number) => 1 - Math.exp(-6 * t) * Math.cos(2.5 * Math.PI * t),
};

function Layer_Leaf() {
  const frame = useCurrentFrame();
  const enter = () => interpolate(frame(), [0, 12], [0, 1], { easing: EASE.easeOut, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  return (
    <View
      style={{
        position: "absolute",
        left: 10 + (1 - enter()) * (640 - 10),
        top: 10,
        width: 60,
        height: 40,
        opacity: Math.max(0, Math.min(1, 2 * enter())),
        backgroundColor: "#ff3366",
        borderRadius: 12,
      }}
    />
  );
}

function Layer_Label() {
  return (
    <View
      style={{
        position: "absolute",
        left: 0,
        top: 50,
        width: 140,
        height: 40,
        justifyContent: "center",
      }}
    >
      <Text style={{ fontSize: 24, fontFamily: "Inter", fontWeight: 700, lineHeight: 28.800001, textAlign: "center", color: "#ffffff" }}>{"nested"}</Text>
    </View>
  );
}

function Layer_Inner() {
  const frame = useCurrentFrame();
  const xAt = keyframes([{ at: 0, value: 40 }, { at: 40, value: 200 }]);
  return (
    <View
      style={{
        position: "absolute",
        left: xAt(frame()),
        top: 30,
        width: 140,
        height: 100,
        transform: `rotate(-10deg)`,
      }}
    >
      <Sequence from={5} durationInFrames={40} name={"Leaf"}>
        <Layer_Leaf />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Label"}>
        <Layer_Label />
      </Sequence>
    </View>
  );
}

function Layer_Dot() {
  return (
    <View
      style={{
        position: "absolute",
        left: 250,
        top: 20,
        width: 60,
        height: 60,
        mixBlendMode: "multiply",
      }}
    >
      <Ellipse fill="#ffd54a" cx={30} cy={30} radiusX={30} radiusY={30} stroke="none" />
    </View>
  );
}

function Layer_Outer() {
  const frame = useCurrentFrame();
  const leave = () => 1 - interpolate(frame(), [40, 50], [0, 1], { easing: EASE.linear, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  return (
    <View
      style={{
        position: "absolute",
        left: 100,
        top: 80,
        width: 360,
        height: 180,
        opacity: 0.8 * leave(),
        transform: `rotate(8deg) scale(1.1) scale(-1, 1)`,
      }}
    >
      <Layer style={{ position: "absolute", left: -6, top: -6, width: 336, height: 192 }} matte={{ element: <View style={{ position: "absolute", left: 6, top: 6, width: 324, height: 180, backgroundColor: "#ffffff", borderRadius: 20, filter: "blur(2px)" }} /> }}>
          <View
            style={{
              position: "absolute",
              left: 6,
              top: 6,
              width: 360,
              height: 180,
              filter: "drop-shadow(6px 8px 10px #000000a0) brightness(1.2)",
            }}
          >
            <Sequence from={5} durationInFrames={45} name={"Inner"}>
              <Layer_Inner />
            </Sequence>
            <Sequence from={0} durationInFrames={60} name={"Dot"}>
              <Layer_Dot />
            </Sequence>
          </View>
      </Layer>
    </View>
  );
}

function Layer_Off_child() {
  return (
    <View
      style={{
        position: "absolute",
        left: 0,
        top: 0,
        width: 40,
        height: 40,
        backgroundColor: "#00ff00",
        borderRadius: 12,
      }}
    />
  );
}

function Layer_Hidden() {
  return (
    <View
      style={{
        position: "absolute",
        display: "none",
        left: 500,
        top: 20,
        width: 100,
        height: 100,
      }}
    >
      <Sequence from={0} durationInFrames={60} name={"Off child"}>
        <Layer_Off_child />
      </Sequence>
    </View>
  );
}

export function StudioOverlay() {
  return (
    <AbsoluteFill>
      <Sequence from={5} durationInFrames={50} name={"Outer"}>
        <Layer_Outer />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Hidden"}>
        <Layer_Hidden />
      </Sequence>
    </AbsoluteFill>
  );
}
