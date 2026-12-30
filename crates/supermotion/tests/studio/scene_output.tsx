import { mount, View } from "nsh";
import { enablePreview, previewCompositions, setPreviewView } from "../../../../tsx/host.ts";
import { createPlayer } from "../../../../tsx/player.tsx";
import { NativeStudio } from "../../../../tsx/native-studio.tsx";
import { AbsoluteFill, Composition } from "../../../../tsx/index.tsx";
import { Mesh, Scene3D, SceneOutput } from "../../../../tsx/three.tsx";

enablePreview();

function Shot() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0a0d14" }}>
      <Scene3D width={320} height={180} camera={{ position: [0, 1, 4], target: [0, 0, 0] }} outputs={{ ink: "normal" }}>
        <Mesh geometry="box" args={[1, 1, 1]} />
        <SceneOutput of="ink" />
      </Scene3D>
    </AbsoluteFill>
  );
}

const state = createPlayer({ entries: () => previewCompositions() });
setPreviewView(() => <NativeStudio state={state} />);

mount(() => (
  <View style={{ flex: 1 }}>
    <Composition id="shot3d" width={320} height={180} fps={30} durationInFrames={30} component={Shot} />
  </View>
));
