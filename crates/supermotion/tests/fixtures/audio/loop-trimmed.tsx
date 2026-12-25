import { mount, type JSX } from "nsh";
import { Audio, Composition, Freeze, Loop, Sequence, Video } from "supermotion";

const Sound = () => <Audio src={"clip.wav"} />;

const scenes: Record<string, () => JSX.Element> = {
  direct: () => <Sequence from={10} trimBefore={8}><Loop durationInFrames={9}><Sound /></Loop></Sequence>,
  counted: () => <Sequence from={10} trimBefore={8}><Loop durationInFrames={9} times={2}><Sound /></Loop></Sequence>,
  "past-a-pass": () => <Sequence trimBefore={20}><Loop durationInFrames={9}><Sound /></Loop></Sequence>,
  nested: () => (
    <Sequence from={10} trimBefore={8}>
      <Loop durationInFrames={9}><Sequence from={3}><Sound /></Sequence></Loop>
    </Sequence>
  ),
  short: () => (
    <Sequence from={10} trimBefore={8}>
      <Loop durationInFrames={9}><Sequence from={3} durationInFrames={2}><Sound /></Sequence></Loop>
    </Sequence>
  ),
  ended: () => (
    <Sequence from={10} trimBefore={8}>
      <Loop durationInFrames={9}><Audio src="clip.wav" trimEnd={0.2} /></Loop>
    </Sequence>
  ),
  frozen: () => (
    <Sequence from={10} trimBefore={8}>
      <Loop durationInFrames={9}><Freeze frame={2}><Sound /></Freeze></Loop>
    </Sequence>
  ),
  fast: () => (
    <Sequence from={10} trimBefore={4} playbackRate={2}>
      <Loop durationInFrames={10}><Sequence from={2} durationInFrames={4}><Sound /></Sequence></Loop>
    </Sequence>
  ),
  video: () => (
    <Sequence from={10} trimBefore={8}>
      <Loop durationInFrames={9}><Video src="clip.mp4" trimStart={0.5} playbackRate={2} /></Loop>
    </Sequence>
  ),
  curve: () => (
    <Sequence from={10} trimBefore={4}>
      <Loop durationInFrames={9}><Audio src="clip.wav" volume={(frame) => frame / 9} /></Loop>
    </Sequence>
  ),
  early: () => (
    <Sequence from={10} trimBefore={8}>
      <Loop durationInFrames={9}><Sequence from={-2}><Sound /></Sequence></Loop>
    </Sequence>
  ),
};

mount(() => (
  <Composition
    id="loop-trimmed"
    width={320}
    height={180}
    fps={30}
    durationInFrames={30}
    defaultProps={{ kind: "direct" }}
    component={(props: { kind: string }) => scenes[props.kind]()}
  />
));
