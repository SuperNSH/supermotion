import { mount, View } from "nsh";
import { Composition, Light, Mesh, Scene3D, useCurrentFrame, useModelInfo } from "supermotion";

type Props = { mode: string };

function Face(props: Props) {
  const frame = useCurrentFrame();
  const info = useModelInfo("named.gltf");
  const weights = (): Record<string, number> | undefined => {
    if (props.mode === "bad") return { smil: 1 };
    if (props.mode === "name") return { Tall: 1 };
    if (props.mode === "index") return { "0": 1 };
    if (props.mode === "clip") return { Wide: frame() / 4 };
    return undefined;
  };
  return (
    <View style={{ width: 320, height: 240, backgroundColor: "#000000" }}>
      <Scene3D width={320} height={240} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }} environment="none" antialias={1}>
        <Light type="ambient" intensity={1} color="#ffffff" />
        {props.mode === "report" ? (
          <Mesh src="named.gltf" morphWeights={{ [info().morphs.join(" ")]: 1 }} />
        ) : (
          <Mesh src="named.gltf" morphWeights={weights()} animation={props.mode === "clip" ? "Blink" : undefined} animationTime={props.mode === "clip" ? frame() / 2 : undefined} />
        )}
      </Scene3D>
    </View>
  );
}

mount(() => [<Composition key="face" id="face" width={320} height={240} fps={2} durationInFrames={4} component={Face} />]);
