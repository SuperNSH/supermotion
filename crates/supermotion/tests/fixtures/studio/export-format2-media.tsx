import { View } from "nsh";
import { AbsoluteFill, Sequence, Audio, Easing, Video, keyframes } from "supermotion";

const EASE = {
  linear: Easing.linear,
  easeIn: Easing.in(Easing.cubic),
  easeOut: Easing.out(Easing.cubic),
  easeInOut: Easing.inOut(Easing.cubic),
  spring: (t: number) => 1 - Math.exp(-6 * t) * Math.cos(2.5 * Math.PI * t),
};

function Layer_Clip() {
  const volume = (f: number) => 0.8 * (f < 10 ? 0.5 - 0.5 * Math.cos((Math.PI * f) / 10) : 1) * (49 - f < 15 ? 0.5 - 0.5 * Math.cos((Math.PI * (49 - f)) / 15) : 1);
  return (
    <View
      style={{
        position: "absolute",
        left: 20,
        top: 20,
        width: 320,
        height: 200,
        overflow: "hidden",
        borderRadius: 16,
        borderWidth: 3,
        borderColor: "#ffffff",
        justifyContent: "center",
      }}
    >
      <Video src="asset:/media/loop.mp4" trimStart={0.5} playbackRate={1.5} volume={volume} pan={-0.5} resizeMode="cover" style={{ borderRadius: 13 }} />
    </View>
  );
}

function Layer_Looped() {
  return (
    <View
      style={{
        position: "absolute",
        left: 360,
        top: 20,
        width: 240,
        height: 135,
        overflow: "hidden",
        borderRadius: 0,
        justifyContent: "center",
      }}
    >
      <Video src="asset:/media/loop.mp4" loop muted resizeMode="fill" style={{ borderRadius: 0 }} />
    </View>
  );
}

function Layer_Music() {
  const volumeAt = keyframes([{ at: 0, value: 0, easing: EASE.easeOut }, { at: 20, value: 0.6 }, { at: 54, value: 0.2 }]);
  return (
    <Audio src="asset:/media/bed.wav" trimStart={1.25} loop volume={volumeAt} pan={0.25} />
  );
}

function Layer_Note() {
  return (
    <Audio src="asset:/media/bed.wav" volume={0} />
  );
}

function Layer_Muted() {
  return (
    <View
      style={{
        position: "absolute",
        display: "none",
        left: 0,
        top: 0,
        width: 320,
        height: 240,
      }}
    >
      <Sequence from={0} durationInFrames={30} name={"Note"}>
        <Layer_Note />
      </Sequence>
    </View>
  );
}

export function StudioOverlay() {
  return (
    <AbsoluteFill>
      <Sequence from={0} durationInFrames={50} name={"Clip"}>
        <Layer_Clip />
      </Sequence>
      <Sequence from={10} durationInFrames={50} name={"Looped"}>
        <Layer_Looped />
      </Sequence>
      <Sequence from={5} durationInFrames={55} name={"Music"}>
        <Layer_Music />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Muted"}>
        <Layer_Muted />
      </Sequence>
    </AbsoluteFill>
  );
}
