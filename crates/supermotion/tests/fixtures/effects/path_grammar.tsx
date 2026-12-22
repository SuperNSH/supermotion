import { mount, View } from "nsh";
import { AbsoluteFill, ClipTo, Composition } from "supermotion";

const PATHS = [
  "M 10 10 H 90 S 100 50 90 90 H 10 Z",
  "M10 50a40 40 0 1180 0a40 40 0 11-80 0z",
  "M0 0H100V100H0ZM30 30V70H70V30Z",
  "M0 0H100V100H0ZM30 30V70H70V50V30Z",
  "M10 50Q30 10 50 50T90 50V90H10z",
];

function Clip(props: { path: string; left: number }) {
  return (
    <ClipTo path={props.path} box={[100, 100]} style={{ position: "absolute", left: props.left, top: 0, width: 100, height: 100 }}>
      <View style={{ position: "absolute", left: 0, top: 0, width: 100, height: 100, backgroundColor: "#ff0000" }} />
    </ClipTo>
  );
}

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      {PATHS.map((path, index) => (
        <Clip path={path} left={index * 100} />
      ))}
    </AbsoluteFill>
  );
}

mount(() => <Composition id="path_grammar" width={500} height={100} fps={30} durationInFrames={2} component={Scene} />);
