import { createAnimatedValue, mount, View } from "nsh";
import { AbsoluteFill, Animate, Composition, Easing, Idle } from "supermotion";

function Box() {
  return <View style={{ width: 40, height: 40, backgroundColor: "#ffffff" }} />;
}

function Scene() {
  const half = createAnimatedValue(0.5);
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Animate in="slide-left" inFrames={10} distance={20} easing={Easing.linear} style={{ position: "absolute", left: 20, top: 20, transform: [{ translateX: 30 }] }}>
        <Box />
      </Animate>
      <Animate in="fade" inFrames={10} easing={Easing.linear} style={{ position: "absolute", left: 140, top: 20, opacity: half }}>
        <Box />
      </Animate>
      <Idle kind="spin" period={8} amount={360} style={{ position: "absolute", left: 220, top: 20, transform: [{ translateX: 30 }] }}>
        <View style={{ width: 80, height: 40, backgroundColor: "#ffffff" }} />
      </Idle>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="native-style" width={360} height={120} fps={30} durationInFrames={20} component={Scene} />);
