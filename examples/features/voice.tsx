import { mount, Text, View } from "nsh";
import {
  AbsoluteFill,
  Captions,
  Composition,
  Narration,
  NarrationScene,
  interpolate,
  mouthWeights,
  narrationDuration,
  narrationWords,
  sceneSequence,
  spring,
  useCurrentFrame,
  useScene,
  visemes,
  type MouthShape,
  type SceneSlot,
} from "supermotion";

import timings from "./assets/narration.json";

const FPS = 30;
const INK = "#f8fafc";
const MUTED = "#94a3b8";
const ACCENT = "#7dd3fc";
const WARM = "#fbbf24";
const TRACK = "#1e2a3a";
const CANVAS = "#0b0d12";
const LEFT = 120;
const STRIP_WIDTH = 1100;

const LEGEND = [
  { name: "<Narration>", note: "plays the WAV once, from frame 0" },
  { name: "<NarrationScene>", note: "mounts children in its window" },
  { name: "useScene()", note: "{ from, durationInFrames }" },
  { name: "sceneSequence()", note: "series items: scenes and gaps" },
  { name: "narrationWords()", note: "CaptionWord[] for <Captions>" },
  { name: "narrationDuration()", note: "length for calculateMetadata" },
];

const MOUTHS: Record<MouthShape, { width: number; height: number }> = {
  rest: { width: 64, height: 8 },
  open: { width: 64, height: 54 },
  wide: { width: 90, height: 28 },
  round: { width: 40, height: 44 },
  closed: { width: 72, height: 6 },
  teeth: { width: 74, height: 22 },
};

function reveal(frame: number, from: number, length: number): number {
  return interpolate(frame, [from, from + length], [0, 1], { extrapolateLeft: "clamp", extrapolateRight: "clamp" });
}

function slotStarts(slots: SceneSlot[]): number[] {
  let end = 0;
  return slots.map((slot) => {
    const from = end + slot.offset;
    end = from + slot.durationInFrames;
    return from;
  });
}

function Headline(props: { id: string; text: string; note: string }) {
  const frame = useCurrentFrame();
  const scene = useScene(props.id);
  return (
    <View
      style={{
        position: "absolute",
        left: LEFT,
        top: 300 + (1 - spring({ frame: frame(), fps: FPS })) * 40,
        width: 1200,
        gap: 28,
        opacity: Math.min(reveal(frame(), 0, 10), 1 - reveal(frame(), scene.durationInFrames - 8, 8)),
      }}
    >
      <Text style={{ color: INK, fontSize: 88, fontWeight: 700 }}>{props.text}</Text>
      <Text style={{ color: MUTED, fontSize: 34 }}>{props.note}</Text>
    </View>
  );
}

function clamp01(value: number): number {
  return Math.min(1, Math.max(0, value));
}

function Bar(props: { label: string; left: number; width: number; fill: () => number }) {
  return (
    <View style={{ position: "absolute", left: props.left, top: 0, width: props.width, height: 96 }}>
      <View style={{ position: "absolute", left: 0, top: 36, width: "100%", height: 24, borderRadius: 12, backgroundColor: TRACK, overflow: "hidden" }}>
        <View style={{ width: `${props.fill() * 100}%`, height: 24, backgroundColor: ACCENT }} />
      </View>
      <Text style={{ position: "absolute", left: 0, top: 70, color: MUTED, fontSize: 28 }}>{props.label}</Text>
    </View>
  );
}

function Strip(props: { frame: () => number }) {
  const total = narrationDuration(timings, FPS);
  const slots = sceneSequence(timings, FPS);
  const starts = slotStarts(slots);
  return (
    <View style={{ position: "absolute", left: LEFT, top: 700, width: STRIP_WIDTH, height: 96 }}>
      <View style={{ position: "absolute", left: 0, top: 36, width: STRIP_WIDTH, height: 24, borderRadius: 12, backgroundColor: TRACK }} />
      {slots.map((slot, index) => (
        <Bar
          label={slot.id}
          left={(starts[index] / total) * STRIP_WIDTH}
          width={(slot.durationInFrames / total) * STRIP_WIDTH}
          fill={() => clamp01((props.frame() - starts[index]) / slot.durationInFrames)}
        />
      ))}
      <View
        style={{
          position: "absolute",
          left: (Math.min(props.frame(), total) / total) * STRIP_WIDTH - 2,
          top: 18,
          width: 4,
          height: 60,
          borderRadius: 2,
          backgroundColor: WARM,
          opacity: props.frame() <= total ? 1 : 0,
        }}
      />
    </View>
  );
}

function Legend(props: { frame: () => number }) {
  return (
    <View style={{ position: "absolute", left: 1340, top: 260, width: 460, gap: 26 }}>
      {LEGEND.map((item, index) => (
        <View style={{ gap: 6, opacity: reveal(props.frame(), index * 6, 12) }}>
          <Text style={{ color: ACCENT, fontSize: 30, fontWeight: 700 }}>{item.name}</Text>
          <Text style={{ color: MUTED, fontSize: 28 }}>{item.note}</Text>
        </View>
      ))}
    </View>
  );
}

function Face(props: { frame: () => number }) {
  const cues = visemes(narrationWords(timings));
  const weights = () => mouthWeights(cues, props.frame(), { fps: FPS });
  const mouth = (side: "width" | "height") => {
    const now = weights();
    return (Object.keys(MOUTHS) as MouthShape[]).reduce((sum, shape) => sum + now[shape] * MOUTHS[shape][side], 0);
  };
  return (
    <View style={{ position: "absolute", left: 1000, top: 70, width: 200, height: 200, borderRadius: 100, backgroundColor: WARM }}>
      <View style={{ position: "absolute", left: 52, top: 56, width: 22, height: 22, borderRadius: 11, backgroundColor: CANVAS }} />
      <View style={{ position: "absolute", left: 126, top: 56, width: 22, height: 22, borderRadius: 11, backgroundColor: CANVAS }} />
      <View
        style={{
          position: "absolute",
          left: 100 - mouth("width") / 2,
          top: 135 - mouth("height") / 2,
          width: mouth("width"),
          height: mouth("height"),
          borderRadius: Math.min(mouth("width"), mouth("height")) / 2,
          backgroundColor: CANVAS,
          overflow: "hidden",
        }}
      >
        <View style={{ width: "100%", height: 9, backgroundColor: INK, opacity: weights().teeth }} />
      </View>
    </View>
  );
}

function Reel() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: CANVAS }}>
      <Narration timings={timings} src="assets/narration.wav">
        <NarrationScene id="intro">
          <Headline id="intro" text="Timed by the audio." note={'useScene("intro") gives this scene its window'} />
        </NarrationScene>
        <NarrationScene id="captions">
          <Headline id="captions" text="Captions follow the words." note="narrationWords() feeds the captions below" />
        </NarrationScene>
        <Captions words={narrationWords(timings)} mode="highlight" preset="bold" placement="bottom" safeArea />
      </Narration>
      <View style={{ position: "absolute", left: LEFT, top: 120, width: 1400 }}>
        <Text style={{ color: ACCENT, fontSize: 28, fontWeight: 700, letterSpacing: 6 }}>NARRATION</Text>
      </View>
      <View style={{ position: "absolute", right: 120, top: 120 }}>
        <Text style={{ color: MUTED, fontSize: 28 }}>{`${(frame() / FPS).toFixed(1)} s`}</Text>
      </View>
      <Face frame={frame} />
      <Strip frame={frame} />
      <Legend frame={frame} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition
    id="voice"
    width={1920}
    height={1080}
    fps={FPS}
    durationInFrames={1}
    component={Reel}
    calculateMetadata={() => ({ durationInFrames: narrationDuration(timings, FPS) })}
  />
));
