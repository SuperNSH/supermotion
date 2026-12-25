import { mount, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

const BACKDROP = "linear-gradient(120deg, #f97316, #22d3ee, #a3e635, #f472b6)";

function Scene() {
  const frame = useCurrentFrame();
  const pane = (left: number, top: number, turn: number, blur: number) => (
    <View
      style={{
        position: "absolute",
        left,
        top,
        width: 361,
        height: 231,
        transform: `rotate(${turn + frame() * 3}deg)`,
        backdropFilter: `blur(${blur}px)`,
      }}
    />
  );
  return (
    <AbsoluteFill style={{ backgroundImage: BACKDROP }}>
      {pane(24, 90, 7, 3)}
      {pane(224, 30, -17, 17)}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="tilted-glass" width={640} height={360} fps={30} durationInFrames={12} component={Scene} />
));
