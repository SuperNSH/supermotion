import { mount, View } from "nsh";
import { Composition, Light, Mesh, Scene3D } from "supermotion";

const LEFT = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, -1, 0, 0, 1];

type Props = { src?: string; material?: string; node?: string };

function Overrides(props: Props) {
  return (
    <View style={{ width: 160, height: 120, backgroundColor: "#000000" }}>
      <Scene3D width={160} height={120} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }} environment="none" toneMapping="linear" antialias={1}>
        <Light type="ambient" intensity={1} color="#ffffff" />
        <Mesh
          src={props.src ?? "model/quad.gltf"}
          rotation={[0, 180, 0]}
          materialOverrides={props.material === undefined ? undefined : { [props.material]: { color: "#00ff00" } }}
          nodeOverrides={props.node === undefined ? undefined : { [props.node]: LEFT }}
        />
      </Scene3D>
    </View>
  );
}

mount(() => <Composition id="overrides" width={160} height={120} fps={30} durationInFrames={1} component={Overrides} />);
