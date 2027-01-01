import { mount } from "nsh";
import { AbsoluteFill, Composition, Path, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  const reads = new Map<number, number>();
  const square = (): string => {
    const count = (reads.get(frame()) ?? 0) + 1;
    reads.set(frame(), count);
    return count === 1 ? "M10 10H90V90H10Z" : "M10 10H11V11H10Z";
  };
  return (
    <AbsoluteFill>
      <Path d={square} fill="#ff0000" />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="path-read-once" width={100} height={100} fps={30} durationInFrames={4} component={Scene} />);
