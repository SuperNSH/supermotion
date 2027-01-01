import { mount } from "nsh";
import { AbsoluteFill, Composition, parsePath, svgPaths } from "supermotion";

const PADDING = "0".repeat(1_500_000);
const SOURCES = 220;

function Scene(props: { kind: "svg" | "path" }) {
  for (let i = 0; i < SOURCES; i++) {
    if (props.kind === "path") parsePath(`M0 0H9V${i}.${PADDING}Z`);
    else svgPaths(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9"><title>${i}${PADDING}</title><path d="M0 0H9V${i}Z"/></svg>`);
  }
  return <AbsoluteFill style={{ backgroundColor: "#ff0000" }} />;
}

mount(() => (
  <Composition id="many-sources" width={16} height={16} fps={30} durationInFrames={2} defaultProps={{ kind: "svg" }} component={Scene} />
));
