import { mount } from "nsh";
import { AbsoluteFill, Composition, Svg } from "supermotion";

const SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><title>100% café, 50%22 & more #1</title>' +
  '<rect id="a%22b" width="50%" height="100" fill="#ff0000" opacity="1"/><rect x="50" width="50" height="100" fill="#0000ff"/></svg>';

const Scene = () => (
  <AbsoluteFill style={{ backgroundColor: "#000000" }}>
    <Svg src={SVG.replace("& more", "&amp; more")} width={100} height={100} />
  </AbsoluteFill>
);

mount(() => <Composition id="svg-as-image" width={100} height={100} fps={30} durationInFrames={2} component={Scene} />);
