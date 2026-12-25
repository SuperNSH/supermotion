import { mount, Text } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";

function Scene() {
  return <AbsoluteFill><Text>duplicate</Text></AbsoluteFill>;
}

mount(() => (
  <>
    {["dup", "dup"].map((id) => (
      <Composition id={id} width={320} height={180} fps={30} durationInFrames={10} component={Scene} />
    ))}
  </>
));
