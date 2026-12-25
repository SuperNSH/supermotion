import { mount, Text } from "nsh";
import {
  AbsoluteFill,
  Composition,
  cameraPath,
  interpolate,
  interpolateColors,
  interpolatePaths,
  interpolateStyle,
  keyframes,
  mouthWeights,
  orbit,
  shake,
  smoothedBands,
  smoothedVolume,
  spring,
  turntable,
  useAudioData,
  useBeats,
  useCurrentFrame,
  wiggle,
} from "supermotion";

function Scene() {
  const accessor = useCurrentFrame();
  const frame = accessor as unknown as number;
  const audio = useAudioData("crates/supermotion/tests/fixtures/voice/tone.wav");
  const beats = useBeats("crates/supermotion/tests/fixtures/voice/tone.wav");
  const helpers: Record<string, () => unknown> = {
    interpolate: () => interpolate(frame, [0, 10], [0, 1]),
    interpolateColors: () => interpolateColors(frame, [0, 10], ["#000", "#fff"]),
    oklab: () => interpolateColors(frame, [0, 10], ["#000", "#fff"], { space: "oklab" }),
    interpolateStyle: () => interpolateStyle(frame, [0, 10], ["0px", "8px"]),
    interpolatePaths: () => interpolatePaths(frame, [0, 10], ["M0 0L1 1", "M0 0L2 2"]),
    keyframes: () => keyframes([{ at: 0, value: 0 }, { at: 9, value: 1 }])(frame),
    spring: () => spring({ frame, fps: 30 }),
    wiggle: () => wiggle(frame),
    cameraPath: () => cameraPath([{ frame: 0, x: 0 }, { frame: 9, x: 5 }])(frame),
    shake: () => shake({ seed: 1, amp: 2, freq: 0.1 })(frame),
    audio: () => audio().at(frame),
    smoothedBands: () => smoothedBands(audio(), frame, { fps: 30 }),
    smoothedVolume: () => smoothedVolume(audio(), frame, { fps: 30 }),
    beatAt: () => beats.beatAt(frame),
    pulse: () => beats.pulse(frame),
    onsetAt: () => beats.onsetAt(frame),
    onsetPulse: () => beats.onsetPulse(frame),
    orbit: () => orbit(frame, { radius: 4, height: 1, speed: 0.1 }),
    turntable: () => turntable(frame, 60),
    mouthWeights: () => mouthWeights([], frame, { fps: 30 }),
  };
  const answers = Object.entries(helpers).map(([name, run]) => {
    try {
      return `${name}: accepted ${run()}`;
    } catch (error) {
      return `${name}: ${(error as Error).message}`;
    }
  });
  return <AbsoluteFill><Text>{answers.join("\n")}</Text></AbsoluteFill>;
}

mount(() => <Composition id="accessor" width={320} height={180} fps={30} durationInFrames={2} component={Scene} />);
