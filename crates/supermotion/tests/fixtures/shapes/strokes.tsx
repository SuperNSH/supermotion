import { mount } from "nsh";
import { AbsoluteFill, Composition, Path } from "supermotion";

type Props = { kind: string };

const RED = "#ff0000";
const BLUE = "#0000ff";
const LINE = "M 20 50 L 300 50";

function Scene(props: Props) {
  const kind = props.kind;
  return (
    <AbsoluteFill>
      {kind === "taper" ? <Path d={LINE} stroke={RED} strokeWidth={30} taper={{ start: 100, end: 100 }} /> : null}
      {kind === "profile" ? <Path d="M 60 50 L 260 50" stroke={RED} strokeWidth={20} cap="butt" widthProfile={() => 2} /> : null}
      {kind === "corner" ? <Path d="M 40 80 L 160 20 L 280 80" stroke={RED} strokeWidth={20} widthProfile={() => 1} /> : null}
      {kind === "loop butt" || kind === "loop square" ? (
        <Path d="M 20 20 H 200 V 80 H 20 Z" stroke={RED} strokeWidth={20} cap={kind === "loop butt" ? "butt" : "square"} widthProfile={() => 1} />
      ) : null}
      {kind === "loop drawn" ? <Path d="M 20 20 H 200 V 80 H 20 Z" stroke={RED} strokeWidth={20} cap="butt" widthProfile={() => 1} draw={0.5} /> : null}
      {kind === "arrows" ? <Path d="M 40 90 Q 40 20 200 20" stroke={RED} strokeWidth={6} arrowStart="triangle" arrowEnd="triangle" /> : null}
      {kind === "drawn" ? <Path d={LINE} stroke={RED} strokeWidth={6} arrowEnd="triangle" draw={0.5} /> : null}
      {kind === "gradient" ? <Path d={LINE} stroke={{ gradient: [RED, BLUE] }} strokeWidth={20} arrowEnd="triangle" /> : null}
      {kind === "ribbon gradient" ? <Path d={LINE} stroke={{ gradient: [RED, BLUE] }} strokeWidth={20} taper={{ end: 40 }} /> : null}
      {kind === "loop gradient" ? <Path d="M 20 20 H 300 V 80 H 20 Z" stroke={{ gradient: [RED, BLUE] }} strokeWidth={10} /> : null}
      {kind === "dash" ? <Path d={LINE} dash={[4, 4]} taper={{ start: 10 }} /> : null}
      {kind === "colours" ? <Path d={LINE} stroke={{ gradient: [RED] }} /> : null}
      {kind === "profile value" ? <Path d={LINE} widthProfile={() => -1} /> : null}
      {kind === "length" ? <Path d={LINE} taper={{ end: -5 }} /> : null}
      {kind === "head" ? <Path d={LINE} arrowEnd={"dot" as "triangle"} /> : null}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="strokes"
    width={320}
    height={100}
    fps={30}
    durationInFrames={1}
    background="transparent"
    defaultProps={{ kind: "taper" }}
    component={Scene}
  />
));
