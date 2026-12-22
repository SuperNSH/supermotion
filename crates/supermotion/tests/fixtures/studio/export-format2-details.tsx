import { Text, View } from "nsh";
import { AbsoluteFill, Sequence, Img, Audio, Easing, Ellipse, Star, Video, interpolate, keyframes, useCurrentFrame, useVideoConfig } from "supermotion";

const EASE = {
  linear: Easing.linear,
  easeIn: Easing.in(Easing.cubic),
  easeOut: Easing.out(Easing.cubic),
  easeInOut: Easing.inOut(Easing.cubic),
  spring: (t: number) => 1 - Math.exp(-6 * t) * Math.cos(2.5 * Math.PI * t),
  hold: (t: number) => (t < 1 ? 0 : 1),
};

function Layer_Card() {
  const frame = useCurrentFrame();
  const rotationAt = keyframes([{ at: 0, value: 0, easing: EASE.easeInOut }, { at: 50, value: 8 }]);
  const radiusTopRightAt = keyframes([{ at: 0, value: 0 }, { at: 40, value: 50 }]);
  return (
    <View
      style={{
        position: "absolute",
        left: 30,
        top: 24,
        width: 180,
        height: 110,
        transform: `rotate(${rotationAt(frame())}deg)`,
        transformOrigin: "0% 100%",
        filter: "invert(0.3) contrast(1.6) brightness(1.2)",
        backgroundColor: "#3b6ea5",
        borderTopLeftRadius: 40,
        borderTopRightRadius: radiusTopRightAt(frame()),
        borderBottomRightRadius: 8,
        borderBottomLeftRadius: 16,
        borderWidth: 3,
        borderColor: "#ffffff",
        boxShadow: "0px 6px 12px #000000aa, -6px -4px 0px #ff3366, inset 0px 5px 10px #00000088",
      }}
    />
  );
}

function Layer_Photo() {
  const frame = useCurrentFrame();
  const framingXAt = keyframes([{ at: 0, value: 0.2 }, { at: 50, value: 0.9 }]);
  const framingZoomAt = keyframes([{ at: 0, value: 1, easing: EASE.easeInOut }, { at: 50, value: 2.2 }]);
  const enter = () => interpolate(frame(), [8, 18], [0, 1], { easing: EASE.easeOut, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  return (
    <View
      style={{
        position: "absolute",
        left: 230,
        top: 20,
        width: 180,
        height: 110,
        opacity: enter(),
        overflow: "hidden",
        borderTopLeftRadius: 0,
        borderTopRightRadius: 20,
        borderBottomRightRadius: 20,
        borderBottomLeftRadius: 20,
        borderWidth: 4,
        borderColor: "#ffd54a",
        justifyContent: "center",
      }}
    >
      <View style={{ width: "100%", height: "100%", overflow: "hidden", borderTopLeftRadius: 0, borderTopRightRadius: 16, borderBottomRightRadius: 16, borderBottomLeftRadius: 16 }}><Img src="asset:/media/card.png" style={{ width: "100%", height: "100%", objectFit: "cover", objectPosition: `${framingXAt(frame()) * 100}% 80%`, transform: `scale(${framingZoomAt(frame())})`, transformOrigin: `${framingXAt(frame()) * 100}% 80%` }} /></View>
      <View style={{ position: "absolute", left: 0, top: 0, right: 0, bottom: 0, borderTopLeftRadius: 0, borderTopRightRadius: 16, borderBottomRightRadius: 16, borderBottomLeftRadius: 16, boxShadow: "inset 0px 0px 18px #000000cc" }} />
    </View>
  );
}

function Layer_Clip() {
  return (
    <View
      style={{
        position: "absolute",
        left: 430,
        top: 20,
        width: 190,
        height: 110,
        overflow: "hidden",
        borderRadius: 12,
        boxShadow: "0px 4px 8px #00000099, 5px 5px 0px #22d3ee",
        justifyContent: "center",
      }}
    >
      <Video src="asset:/media/loop.mp4" trimStart={0.5} playbackRate={1.25} trimEnd={0.5 + 50 / useVideoConfig().fps} reverse muted resizeMode="cover" toneMapping="none" style={{ borderRadius: 12, objectPosition: "100% 50%" }} />
    </View>
  );
}

function Layer_Back() {
  return (
    <View
      style={{
        position: "absolute",
        left: 20,
        top: 160,
        width: 160,
        height: 90,
        overflow: "hidden",
        borderRadius: 0,
        justifyContent: "center",
      }}
    >
      <View style={{ width: "100%", height: "100%", overflow: "hidden", borderRadius: 0 }}><Video src="asset:/media/loop.mp4" trimStart={1} loop reverse muted resizeMode="fill" style={{ objectPosition: "25% 100%", transform: `scale(1.5)`, transformOrigin: "25% 100%" }} /></View>
    </View>
  );
}

function Layer_Pill() {
  const frame = useCurrentFrame();
  const widthAt = keyframes([{ at: 0, value: 150, easing: EASE.hold }, { at: 50, value: 170 }]);
  return (
    <View
      style={{
        position: "absolute",
        left: 210,
        top: 160,
        transform: `rotate(-4deg)`,
        transformOrigin: "100% 0%",
      }}
    >
      <View
        style={{
          minWidth: widthAt(frame()),
          minHeight: 44,
          backgroundColor: "#ffffff",
          borderTopLeftRadius: 22,
          borderTopRightRadius: 22,
          borderBottomRightRadius: 22,
          borderBottomLeftRadius: 0,
          boxShadow: "inset 0px -3px 6px #7c3aedaa",
          padding: 10,
          justifyContent: "center",
        }}
      >
        <Text style={{ fontSize: 20, fontFamily: "Inter", fontWeight: 700, lineHeight: 24, textAlign: "center", color: "#0b0d11" }}>{"On air"}</Text>
      </View>
    </View>
  );
}

function Layer_Star() {
  return (
    <View
      style={{
        position: "absolute",
        left: 400,
        top: 150,
        width: 100,
        height: 90,
        transform: `scale(-1.2, 1)`,
        transformOrigin: "50% 0%",
        filter: "drop-shadow(3px 3px 2px #000000) drop-shadow(6px 0px 4px #ff336699) hue-rotate(40deg)",
      }}
    >
      <Star fill="#ffcc33" cx={50} cy={45} outerRadius={45} innerRadius={20.25} points={5} stroke="none" />
    </View>
  );
}

function Layer_Title() {
  const frame = useCurrentFrame();
  const leave = () => 1 - interpolate(frame(), [42, 54], [0, 1], { easing: EASE.easeIn, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  return (
    <View
      style={{
        position: "absolute",
        left: 24,
        top: 280,
        width: 280,
        height: 50,
        opacity: leave(),
        transform: `scale(1.1)`,
        transformOrigin: "0% 50%",
        filter: "drop-shadow(2px 2px 3px #000000) drop-shadow(0px 4px 6px #38bdf8)",
        justifyContent: "center",
      }}
    >
      <Text style={{ fontSize: 36, fontFamily: "Inter", fontWeight: 700, lineHeight: 43.2, textAlign: "left", color: "#ffffff" }}>{"Details"}</Text>
    </View>
  );
}

function Layer_Dot() {
  return (
    <View
      style={{
        position: "absolute",
        left: 10,
        top: 10,
        width: 70,
        height: 50,
        backgroundColor: "#34d399",
        borderRadius: 8,
      }}
    />
  );
}

function Layer_Ring() {
  return (
    <View
      style={{
        position: "absolute",
        left: 70,
        top: 20,
        width: 70,
        height: 50,
      }}
    >
      <Ellipse fill="#f472b6" cx={35} cy={25} radiusX={35} radiusY={25} stroke="none" />
    </View>
  );
}

function Layer_Pair() {
  const frame = useCurrentFrame();
  const enter = () => interpolate(frame(), [5, 19], [0, 1], { easing: EASE.linear, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  const irisEnter = () => enter() * Math.hypot(80, 42.5);
  return (
    <View
      style={{
        position: "absolute",
        left: 360,
        top: 255,
        width: 160,
        height: 85,
        transform: `rotate(10deg)`,
        transformOrigin: "25% 75%",
      }}
    >
      <View style={{ position: "absolute", left: 80 - irisEnter(), top: 42.5 - irisEnter(), borderRadius: irisEnter(), width: irisEnter() * 2, height: irisEnter() * 2, overflow: "hidden" }}>
          <View
            style={{
              position: "absolute",
              left: -80 + irisEnter(),
              top: -42.5 + irisEnter(),
              width: 160,
              height: 85,
              filter: "drop-shadow(0px 4px 4px #00000099) drop-shadow(-4px 0px 0px #fde047)",
            }}
          >
            <Sequence from={0} durationInFrames={60} name={"Dot"}>
              <Layer_Dot />
            </Sequence>
            <Sequence from={0} durationInFrames={60} name={"Ring"}>
              <Layer_Ring />
            </Sequence>
          </View>
      </View>
    </View>
  );
}

function Layer_Note() {
  return (
    <Audio src="asset:/media/bed.wav" lowpass={900} highpass={120} />
  );
}

export function StudioOverlay() {
  return (
    <AbsoluteFill>
      <Sequence from={0} durationInFrames={60} name={"Card"}>
        <Layer_Card />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Photo"}>
        <Layer_Photo />
      </Sequence>
      <Sequence from={0} durationInFrames={40} name={"Clip"}>
        <Layer_Clip />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Back"}>
        <Layer_Back />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Pill"}>
        <Layer_Pill />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Star"}>
        <Layer_Star />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Title"}>
        <Layer_Title />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Pair"}>
        <Layer_Pair />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Note"}>
        <Layer_Note />
      </Sequence>
    </AbsoluteFill>
  );
}
