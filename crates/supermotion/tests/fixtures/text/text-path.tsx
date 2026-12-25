import { mount } from "nsh";
import { AbsoluteFill, Composition, parsePath, TextPath } from "supermotion";

const ARC = "M 40 360 A 320 320 0 0 1 360 40";

function Scene(props: { mode: string }) {
  const path = () => {
    if (props.mode === "data") return { d: parsePath(ARC) };
    if (props.mode === "both") return { d: ARC, points: [[0, 0], [400, 0]] as [number, number][] };
    if (props.mode === "neither") return {};
    return { d: ARC };
  };
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <TextPath {...path()} width={400} height={400} fontSize={40} fontWeight={700} color="#ffffff">
        QUARTER CIRCLE ARC
      </TextPath>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="text-path" width={400} height={400} fps={30} durationInFrames={1} component={Scene} defaultProps={{ mode: "string" }} />
));
