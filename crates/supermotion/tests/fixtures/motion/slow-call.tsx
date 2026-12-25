import { mount } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";

function Scene({ steps = 0 }: { steps?: number }) {
  let mixed = 1;
  for (let i = 0; i < steps; i++) mixed = (Math.imul(mixed, 31) + i) | 0;
  return <AbsoluteFill style={{ backgroundColor: mixed === 0 ? "#000000" : "#ffffff" }} />;
}

mount(() => <Composition id="slow-call" component={Scene} durationInFrames={1} fps={30} width={100} height={100} />);
