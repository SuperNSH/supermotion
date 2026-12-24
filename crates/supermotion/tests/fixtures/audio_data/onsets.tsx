import { mount, View } from "nsh";
import { AbsoluteFill, Composition, useBeats, useCurrentFrame } from "supermotion";

type Props = { src: string };

function Scene(props: Props) {
  const frame = useCurrentFrame();
  const sound = useBeats(props.src);
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <View style={{ position: "absolute", left: 0, top: 0, width: (sound.onsetAt(frame()) + 1) * 8, height: 20, backgroundColor: "#ffffff" }} />
      <View style={{ position: "absolute", left: 0, top: 40, width: 160, height: 120, backgroundColor: "#ffffff", opacity: sound.onsetPulse(frame()) }} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="onsets" width={160} height={160} fps={30} durationInFrames={240} component={Scene} defaultProps={{ src: "" }} />
));
