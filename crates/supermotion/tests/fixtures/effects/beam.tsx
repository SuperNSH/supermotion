import { mount } from "nsh";
import { AbsoluteFill, Beam, Composition } from "supermotion";

type Props = { flicker: number; bloom: number; seed: number; width?: number };

function Scene(props: Props) {
  return (
    <AbsoluteFill>
      <Beam d="M 40 100 L 280 100" color="#0060ff" width={props.width ?? 10} flicker={props.flicker} bloom={props.bloom} seed={props.seed} />
    </AbsoluteFill>
  );
}

mount(() => (
  <>
    <Composition id="plain" width={320} height={200} fps={30} durationInFrames={8} component={Scene} defaultProps={{ flicker: 0.4, bloom: 0, seed: 1 }} />
    <Composition id="steady" width={320} height={200} fps={30} durationInFrames={8} component={Scene} defaultProps={{ flicker: 0, bloom: 0, seed: 1 }} />
    <Composition id="seeded" width={320} height={200} fps={30} durationInFrames={8} component={Scene} defaultProps={{ flicker: 0.4, bloom: 0, seed: 2 }} />
    <Composition id="bloom" width={320} height={200} fps={30} durationInFrames={8} component={Scene} defaultProps={{ flicker: 0.4, bloom: 1.5, seed: 1 }} />
    <Composition id="wide" width={320} height={200} fps={30} durationInFrames={1} component={Scene} defaultProps={{ flicker: 0, bloom: 0, seed: 1, width: 40 }} />
    <Composition id="wide-bloom" width={320} height={200} fps={30} durationInFrames={1} component={Scene} defaultProps={{ flicker: 0, bloom: 1.5, seed: 1, width: 40 }} />
  </>
));
