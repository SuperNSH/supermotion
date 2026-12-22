import { View } from "nsh";
import { AbsoluteFill, Sequence, CueText, Easing, MotionText, keyframes, useCurrentFrame } from "supermotion";

const EASE = {
  linear: Easing.linear,
  easeIn: Easing.in(Easing.cubic),
  easeOut: Easing.out(Easing.cubic),
  easeInOut: Easing.inOut(Easing.cubic),
  spring: (t: number) => 1 - Math.exp(-6 * t) * Math.cos(2.5 * Math.PI * t),
};

function Layer_Outline() {
  return (
    <View
      style={{
        position: "absolute",
        left: 10,
        top: 10,
        width: 300,
        height: 70,
        justifyContent: "flex-start",
      }}
    >
      <MotionText style={{ width: 300, fontSize: 32, fontFamily: "Inter", fontWeight: 700, lineHeight: 38.4, textAlign: "center", color: "#ffffff", textShadow: "3px 4px 4px #00000080" }} outline={{ color: "#c01010", width: 4 }}>{"Outlined AVA fi"}</MotionText>
    </View>
  );
}

function Layer_Rise() {
  return (
    <View
      style={{
        position: "absolute",
        left: 330,
        top: 10,
        width: 300,
        height: 110,
        justifyContent: "flex-end",
      }}
    >
      <MotionText style={{ width: 300, fontSize: 36, fontFamily: "Inter", fontWeight: 700, lineHeight: 43.2, textAlign: "left", color: "#ffffff" }} enter={{ kind: "rise", unit: "character", duration: 14, stagger: 1, easing: EASE.easeOut }} leave={{ kind: "blur", unit: "word", duration: 12, stagger: 3, easing: EASE.easeIn }} durationInFrames={60}>{"Rises by the letter"}</MotionText>
    </View>
  );
}

function Layer_Pop() {
  return (
    <View
      style={{
        position: "absolute",
        left: 10,
        top: 100,
        width: 300,
        height: 90,
        justifyContent: "center",
      }}
    >
      <MotionText style={{ width: 300, fontSize: 34, fontFamily: "Inter", fontWeight: 700, lineHeight: 40.800003, textAlign: "right", color: "#ffd54a" }} outline={{ color: "#203050", width: 3 }} enter={{ kind: "pop", unit: "line", duration: 16, stagger: 8, easing: Easing.bezier(0.2, 0, 0, 1) }}>{"Pop two\nlines in"}</MotionText>
    </View>
  );
}

function Layer_Grow() {
  const frame = useCurrentFrame();
  const strokeWidthAt = keyframes([{ at: 0, value: 0 }, { at: 50, value: 5 }]);
  const fontSizeAt = keyframes([{ at: 0, value: 20, easing: EASE.easeInOut }, { at: 50, value: 44 }]);
  const letterSpacingAt = keyframes([{ at: 0, value: 0 }, { at: 50, value: 4 }]);
  const colorAt = keyframes([{ at: 0, value: "#ffffff" }, { at: 50, value: "#34d399" }]);
  return (
    <View
      style={{
        position: "absolute",
        left: 330,
        top: 130,
        width: 300,
        height: 60,
        justifyContent: "center",
      }}
    >
      <MotionText style={{ width: 300, fontSize: fontSizeAt(frame()), fontFamily: "Inter", fontWeight: 700, letterSpacing: letterSpacingAt(frame()), lineHeight: fontSizeAt(frame()) * 1.2, textAlign: "center", color: colorAt(frame()) }} outline={{ color: "#000000", width: strokeWidthAt(frame()) }}>{"Growing"}</MotionText>
    </View>
  );
}

function Layer_Type() {
  return (
    <View
      style={{
        position: "absolute",
        left: 10,
        top: 200,
        width: 620,
        height: 40,
        justifyContent: "center",
      }}
    >
      <MotionText style={{ width: 620, fontSize: 24, fontFamily: "Inter", fontWeight: 700, lineHeight: 28.800001, textAlign: "left", color: "#ffffff" }} enter={{ kind: "typewriter", unit: "character", duration: 1, stagger: 2, easing: EASE.linear }}>{"typewriter by character"}</MotionText>
    </View>
  );
}

function Layer_Karaoke() {
  return (
    <View
      style={{
        position: "absolute",
        left: 10,
        top: 250,
        width: 300,
        height: 90,
        justifyContent: "flex-start",
      }}
    >
      <CueText cues={[{ from: 0, to: 30, text: "Sing along with me" }, { from: 30, to: 60, text: "now, with word times", words: [{ from: 30, to: 38, text: "now" }, { from: 38, to: 46, text: "with" }, { from: 46, to: 52, text: "word" }, { from: 52, to: 60, text: "times" }] }]} mode="karaoke" activeColor="#ff66cc" style={{ width: 300, fontSize: 26, fontFamily: "Inter", fontWeight: 700, lineHeight: 31.2, textAlign: "center", color: "#ffffff" }} />
    </View>
  );
}

function Layer_Pop_cap() {
  return (
    <View
      style={{
        position: "absolute",
        left: 330,
        top: 250,
        width: 300,
        height: 90,
        justifyContent: "flex-end",
      }}
    >
      <CueText cues={[{ from: 0, to: 55, text: "Every word pops when spoken" }]} mode="pop" activeColor="#ffd54a" style={{ width: 300, fontSize: 26, fontFamily: "Inter", fontWeight: 700, lineHeight: 31.2, textAlign: "center", color: "#ffffff" }} outline={{ color: "#000000", width: 3 }} />
    </View>
  );
}

export function StudioOverlay() {
  return (
    <AbsoluteFill>
      <Sequence from={0} durationInFrames={60} name={"Outline"}>
        <Layer_Outline />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Rise"}>
        <Layer_Rise />
      </Sequence>
      <Sequence from={5} durationInFrames={50} name={"Pop"}>
        <Layer_Pop />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Grow"}>
        <Layer_Grow />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Type"}>
        <Layer_Type />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Karaoke"}>
        <Layer_Karaoke />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Pop cap"}>
        <Layer_Pop_cap />
      </Sequence>
    </AbsoluteFill>
  );
}
