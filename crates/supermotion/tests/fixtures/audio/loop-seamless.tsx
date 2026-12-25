import { mount } from "nsh";
import { Audio, Composition, SeamlessLoop } from "supermotion";

function Scene() {
  return (
    <SeamlessLoop durationInFrames={10} blendFrames={4}>
      <Audio src="clip.wav" />
    </SeamlessLoop>
  );
}

mount(() => <Composition id="loop-seamless" width={320} height={180} fps={30} durationInFrames={30} component={Scene} />);
