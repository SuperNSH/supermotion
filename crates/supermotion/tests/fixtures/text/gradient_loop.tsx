import { mount } from "nsh";
import { AbsoluteFill, Composition, GradientText, oklabStops } from "supermotion";

const ENDS = ["#404040", "#f0f0f0"];
const LISTS: Record<string, string[]> = {
  many: oklabStops(ENDS),
  two: ENDS,
  closed: [...oklabStops(ENDS), ...oklabStops([...ENDS].reverse())],
  white: ["#ffffff", "#ffffff"],
};

function Scene(props: { colors: string; shift: number }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000", justifyContent: "center" }}>
      <GradientText fontSize={80} fontWeight={900} colors={LISTS[props.colors]} shift={props.shift}>
        MMMMMMMM
      </GradientText>
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="main"
    width={640}
    height={160}
    fps={30}
    durationInFrames={60}
    defaultProps={{ colors: "many", shift: 6 }}
    component={Scene}
  />
));
