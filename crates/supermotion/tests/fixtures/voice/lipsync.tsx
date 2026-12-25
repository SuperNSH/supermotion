import { mount, Text, View } from "nsh";
import { Composition, mouthWeights, visemes, type MouthWeights } from "supermotion";

const word = (text: string, startMs: number, endMs: number) => ({ text, startMs, endMs });

const spelled = (text: string) => `${text}=${visemes([word(text, 0, 600)]).map((cue) => cue.shape).join(" ")}`;

const listed = (weights: MouthWeights) =>
  Object.entries(weights)
    .filter(([, weight]) => weight >= 0.005)
    .map(([shape, weight]) => `${shape} ${weight.toFixed(2)}`)
    .join(" ");

function Shapes() {
  const cues = visemes([word("map", 1000, 1400)]);
  const at = (frame: number, blend?: number) => listed(mouthWeights(cues, frame, { fps: 30, blend }));
  return (
    <View>
      <Text>{cues.map((cue) => `${cue.shape} ${cue.fromMs}-${cue.toMs}`).join(", ")}</Text>
      <Text>{[0, 36, 90].map((frame) => at(frame)).join(" / ")}</Text>
      <Text>{[at(33), at(33, 0), at(30)].join(" / ")}</Text>
      <Text>{["Make", "the", "moon,", "five", "she", "Été", "2026", "..."].map(spelled).join("; ")}</Text>
    </View>
  );
}

mount(() => <Composition id="lipsync" width={320} height={180} fps={30} durationInFrames={120} component={Shapes} />);
