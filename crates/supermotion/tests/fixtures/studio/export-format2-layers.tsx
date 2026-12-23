import { View } from "nsh";
import { AbsoluteFill, Sequence, Img, Arrow, Easing, Ellipse, Layer, Star, interpolate, keyframes, useCurrentFrame } from "supermotion";

const EASE = {
  linear: Easing.linear,
  easeIn: Easing.in(Easing.cubic),
  easeOut: Easing.out(Easing.cubic),
  easeInOut: Easing.inOut(Easing.cubic),
  spring: (t: number) => 1 - Math.exp(-6 * t) * Math.cos(2.5 * Math.PI * t),
  hold: (t: number) => (t < 1 ? 0 : 1),
  bounceOut: Easing.bounce,
  elasticOut: (t: number) => (t <= 0 ? 0 : t >= 1 ? 1 : Math.pow(2, -10 * t) * Math.sin(((10 * t - 0.75) * 2 * Math.PI) / 3) + 1),
};

const held = (at: (frame: number) => number, min: number, max: number) => (frame: number) => Math.min(max, Math.max(min, at(frame)));

function Layer_Plate() {
  const frame = useCurrentFrame();
  const widthAt = held(keyframes([{ at: 0, value: 180, easing: Easing.bezier(0.34, 1.56, 0.64, 1) }, { at: 30, value: 240 }]), 0, Infinity);
  const heightAt = keyframes([{ at: 0, value: 100, easing: EASE.hold }, { at: 20, value: 60 }]);
  const scaleXAt = held(keyframes([{ at: 0, value: 1, easing: EASE.elasticOut }, { at: 40, value: -1 }]), -100, 100);
  const blurAt = keyframes([{ at: 40, value: 0 }, { at: 59, value: 6 }]);
  const radiusAt = held(keyframes([{ at: 0, value: 0, easing: EASE.spring }, { at: 30, value: 40 }]), 0, 400);
  const strokeWidthAt = keyframes([{ at: 0, value: 2 }, { at: 30, value: 12 }]);
  const brightnessAt = keyframes([{ at: 0, value: 1 }, { at: 30, value: 1.6 }]);
  const hueAt = keyframes([{ at: 0, value: 0, easing: EASE.bounceOut }, { at: 50, value: 180 }]);
  const fillAt = keyframes([{ at: 0, value: "#2255aa", easing: EASE.easeInOut }, { at: 50, value: "#ff660080" }]);
  const strokeAt = keyframes([{ at: 0, value: "#ffffff", easing: EASE.hold }, { at: 30, value: "#ffd54a" }]);
  return (
    <View
      style={{
        position: "absolute",
        left: 20,
        top: 20,
        width: widthAt(frame()),
        height: heightAt(frame()),
        transform: `scale(${scaleXAt(frame())}, 1)`,
        filter: `brightness(${brightnessAt(frame())}) contrast(1.2) saturate(1.5) hue-rotate(${hueAt(frame())}deg) grayscale(0.2) sepia(0.1) invert(0.05) blur(${blurAt(frame())}px)`,
        backgroundColor: fillAt(frame()),
        borderRadius: Math.min(radiusAt(frame()), widthAt(frame()) / 2, heightAt(frame()) / 2),
        borderWidth: strokeWidthAt(frame()),
        borderColor: strokeAt(frame()),
      }}
    />
  );
}

function Layer_Flip() {
  return (
    <View
      style={{
        position: "absolute",
        left: 300,
        top: 30,
        width: 120,
        height: 80,
        transform: `rotate(15deg) scale(-1, 1.5)`,
      }}
    >
      <Arrow fill="none" from={[0, 40]} to={[120, 40]} headLength={24} headAngle={30} stroke="#ffd54a" strokeWidth={6} cap="round" join="round" />
    </View>
  );
}

function Layer_Star() {
  const frame = useCurrentFrame();
  const widthAt = keyframes([{ at: 0, value: 140 }, { at: 40, value: 80 }]);
  const heightAt = keyframes([{ at: 0, value: 140 }, { at: 40, value: 150 }]);
  const enter = () => interpolate(frame(), [0, 20], [0, 1], { easing: EASE.easeOut, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  const irisEnter = () => enter() * Math.hypot(widthAt(frame()) / 2, heightAt(frame()) / 2);
  return (
    <View
      style={{
        position: "absolute",
        left: 460,
        top: 20,
        width: widthAt(frame()),
        height: heightAt(frame()),
      }}
    >
      <View style={{ position: "absolute", left: widthAt(frame()) / 2 - irisEnter(), top: heightAt(frame()) / 2 - irisEnter(), borderRadius: irisEnter(), width: irisEnter() * 2, height: irisEnter() * 2, overflow: enter() < 1 ? "hidden" : "visible" }}>
          <View
            style={{
              position: "absolute",
              left: -widthAt(frame()) / 2 + irisEnter(),
              top: -heightAt(frame()) / 2 + irisEnter(),
              width: widthAt(frame()),
              height: heightAt(frame()),
            }}
          >
            <Star fill="#ff3366" cx={widthAt(frame()) / 2} cy={heightAt(frame()) / 2} outerRadius={Math.min(widthAt(frame()), heightAt(frame())) / 2} innerRadius={(Math.min(widthAt(frame()), heightAt(frame())) / 2) * 0.45} points={5} stroke="none" />
          </View>
      </View>
    </View>
  );
}

function Layer_Soft() {
  return (
    <View
      style={{
        position: "absolute",
        left: 30,
        top: 180,
        width: 200,
        height: 140,
      }}
    >
      <Layer style={{ position: "absolute", left: -10, top: -16, width: 220, height: 172 }} matte={{ element: <View style={{ position: "absolute", left: 30, top: 30, width: 160, height: 112, filter: "blur(10px)" }}><Ellipse cx={80} cy={56} radiusX={80} radiusY={56} fill="#ffffff" stroke="none" /></View> }}>
          <View
            style={{
              position: "absolute",
              left: 10,
              top: 16,
              width: 200,
              height: 140,
              filter: "saturate(0)",
              overflow: "hidden",
              borderRadius: 12,
              justifyContent: "center",
            }}
          >
            <Img src="asset:/media/card.png" style={{ width: "100%", height: "100%", objectFit: "cover", borderRadius: 12 }} />
          </View>
      </Layer>
    </View>
  );
}

function Layer_Hole() {
  const frame = useCurrentFrame();
  const enter = () => interpolate(frame(), [0, 20], [0, 1], { easing: EASE.linear, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  return (
    <View
      style={{
        position: "absolute",
        left: 260,
        top: 190,
        width: 160,
        height: 120,
      }}
    >
      <View style={{ position: "absolute", left: 0, top: 0, width: 160, height: 120, clipPath: enter() < 1 ? `inset(0 ${(1 - enter()) * 100}% 0 0)` : "none" }}>
          <Layer style={{ position: "absolute", left: -256, top: -256, width: 672, height: 632 }} matte={{ element: <View style={{ position: "absolute", left: 296, top: 286, width: 80, height: 60, backgroundColor: "#ffffff", borderRadius: 12 }} />, invert: true }}>
              <View
                style={{
                  position: "absolute",
                  left: 256,
                  top: 256,
                  width: 160,
                  height: 120,
                  backgroundImage: "linear-gradient(90deg, #00d4ff 0%, #7a00ff 100%)",
                  borderRadius: 12,
                }}
              />
          </Layer>
        </View>
    </View>
  );
}

function Layer_Grow() {
  const frame = useCurrentFrame();
  const widthAt = keyframes([{ at: 0, value: 60 }, { at: 50, value: 150 }]);
  const maskXFrom = () => Math.floor(widthAt(frame()) * 0 - 12);
  const maskXLength = () => Math.ceil(widthAt(frame()) * 0.5 + 12) - maskXFrom();
  return (
    <View
      style={{
        position: "absolute",
        left: 460,
        top: 200,
        width: widthAt(frame()),
        height: 100,
      }}
    >
      <Layer style={{ position: "absolute", left: maskXFrom(), top: -12, width: maskXLength(), height: 124 }} matte={{ element: <View style={{ position: "absolute", left: widthAt(frame()) * 0 - maskXFrom(), top: 12, width: widthAt(frame()) * 0.5, height: 100, backgroundColor: "#ffffff", filter: "blur(4px)" }} /> }}>
          <View
            style={{
              position: "absolute",
              left: -maskXFrom(),
              top: 12,
              width: widthAt(frame()),
              height: 100,
            }}
          >
            <Ellipse fill="#34d399" cx={widthAt(frame()) / 2} cy={50} radiusX={widthAt(frame()) / 2} radiusY={50} stroke="none" />
          </View>
      </Layer>
    </View>
  );
}

function Layer_Popped() {
  const frame = useCurrentFrame();
  const enter = () => interpolate(frame(), [0, 20], [0, 1], { easing: EASE.linear, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
  const popEnter = () => 1 + 2.70158 * Math.pow(enter() - 1, 3) + 1.70158 * Math.pow(enter() - 1, 2);
  return (
    <View
      style={{
        position: "absolute",
        left: 20,
        top: 315,
        width: 80,
        height: 36,
        opacity: Math.max(0, Math.min(1, 2.5 * enter())),
        transform: `scale(${1 * popEnter()})`,
        backgroundColor: "#f472b6",
        borderRadius: 0,
      }}
    />
  );
}

export function StudioOverlay() {
  return (
    <AbsoluteFill>
      <Sequence from={0} durationInFrames={60} name={"Plate"}>
        <Layer_Plate />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Flip"}>
        <Layer_Flip />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Star"}>
        <Layer_Star />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Soft"}>
        <Layer_Soft />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Hole"}>
        <Layer_Hole />
      </Sequence>
      <Sequence from={0} durationInFrames={60} name={"Grow"}>
        <Layer_Grow />
      </Sequence>
      <Sequence from={20} durationInFrames={40} name={"Popped"}>
        <Layer_Popped />
      </Sequence>
    </AbsoluteFill>
  );
}
