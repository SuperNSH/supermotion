import { mount, View } from "nsh";
import { Composition, Light, Mesh, Scene3D, useCurrentFrame } from "supermotion";

function Block(props: { levels: number }) {
  const frame = useCurrentFrame();
  return (
    <View style={{ width: 320, height: 240, backgroundColor: "#000000" }}>
      <Scene3D width={320} height={240} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }} environment="none" antialias={1}>
        <Light type="ambient" intensity={1} color="#ffffff" />
        <Mesh geometry="box" args={[2, 2, 2]} rotation={() => [0, 10 * frame(), 0]} subdivide={props.levels} />
      </Scene3D>
    </View>
  );
}

mount(() => [<Composition key="block" id="block" width={320} height={240} fps={2} durationInFrames={4} component={Block} />]);
