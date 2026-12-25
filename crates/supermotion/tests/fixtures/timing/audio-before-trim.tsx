import { mount, type JSX } from "nsh";
import {
  AbsoluteFill,
  Audio,
  Composition,
  Freeze,
  MotionBlurTrail,
  Sequence,
  Trail,
  transitionSeries,
  Video,
} from "supermotion";

const Sound = () => <Audio src={"tone.wav"} />;
const Early = () => <Sequence from={2}><Sound /></Sequence>;

const scenes: Record<string, () => JSX.Element> = {
  "below-trim": () => <Sequence from={10} trimBefore={8}><Early /></Sequence>,
  "below-zero": () => <Sequence from={10}><Sequence from={-4}><Sound /></Sequence></Sequence>,
  deeper: () => <Sequence from={10} trimBefore={8}><Early /><Sequence from={1}><Sequence from={3}><Sound /></Sequence></Sequence></Sequence>,
  frozen: () => <Sequence from={10} trimBefore={8}><Freeze frame={5}><Early /></Freeze></Sequence>,
  trail: () => <Sequence from={10} trimBefore={8}><Trail layers={1} lag={0}>{() => <Early />}</Trail></Sequence>,
  transitions: () => (
    <Sequence from={10} trimBefore={8}>{transitionSeries([{ durationInFrames: 20, component: Sound }])}</Sequence>
  ),
  video: () => <Sequence from={10} trimBefore={8}><Sequence from={2}><Video src="clip.mp4" /></Sequence></Sequence>,
  "at-trim": () => <Sequence from={10} trimBefore={8}><Sequence from={8}><Sound /></Sequence></Sequence>,
  "after-trim": () => <Sequence from={10} trimBefore={8}><Sequence from={2}><Audio src="tone.wav" from={9} /></Sequence></Sequence>,
  "lagging-trail": () => <Sequence from={10}><Trail layers={3} lag={2}>{() => <Sound />}</Trail></Sequence>,
  "motion-blur": () => (
    <Sequence from={10}>
      <MotionBlurTrail samples={2} shutterAngle={360}>{() => <Sequence><Sound /></Sequence>}</MotionBlurTrail>
    </Sequence>
  ),
  "muted-video": () => <Sequence from={10} trimBefore={8}><Sequence from={2}><Video src="clip.mp4" muted /></Sequence></Sequence>,
  "fast-trim": () => <Sequence from={10} trimBefore={0.7} playbackRate={1.1}><Sequence from={0.7}><Sound /></Sequence></Sequence>,
};

const Scene = (props: { kind: string }) => <AbsoluteFill>{scenes[props.kind]()}</AbsoluteFill>;

mount(() => (
  <Composition
    id="audio-before-trim"
    width={320}
    height={180}
    fps={30}
    durationInFrames={60}
    defaultProps={{ kind: "below-trim" }}
    component={Scene}
  />
));
