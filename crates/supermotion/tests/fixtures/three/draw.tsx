import { mount, View } from "nsh";
import { Composition, Line3D, Scene3D, Tube3D, useCurrentFrame } from "supermotion";

type Props = { mode: string };

const PATH: [number, number, number][] = [[-2, 0, 0], [2, 0, 0]];

function Drawn(props: Props) {
  const frame = useCurrentFrame();
  const mode = props.mode;
  return (
    <View style={{ width: 320, height: 240, backgroundColor: "#000000" }}>
      <Scene3D width={320} height={240} camera={{ position: [0, 0, 4], target: [0, 0, 0], orthoHeight: 3 }} environment="none" toneMapping="linear" antialias={1}>
        {mode === "line" ? (
          <Line3D points={PATH} width={0.2} color="#ff0000" draw={0.5} />
        ) : mode === "line-full" ? (
          <Line3D points={PATH} width={0.2} color="#ff0000" />
        ) : mode === "grow" ? (
          <Tube3D path={PATH} radius={[0.3, 0.05]} caps draw={() => frame() / 3} material={{ color: "#ff0000", unlit: true }} />
        ) : mode === "bad" ? (
          <Tube3D path={PATH} radius={0.2} draw={2} />
        ) : (
          <Tube3D path={PATH} radius={0.2} draw={mode === "half" ? 0.5 : mode === "window" ? [0.25, 0.75] : undefined} material={{ color: "#ff0000", unlit: true }} />
        )}
      </Scene3D>
    </View>
  );
}

mount(() => [<Composition key="draw" id="draw" width={320} height={240} fps={30} durationInFrames={4} component={Drawn} />]);
