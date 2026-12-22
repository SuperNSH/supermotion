import { mount, View } from "nsh";
import { Composition, Light, materials, Mesh, Scene3D, type Material3D } from "supermotion";

function Glass(props: { material: Material3D }) {
  return (
    <Scene3D width={120} height={120} camera={{ position: [0, 0, 5], target: [0, 0, 0], fov: 30 }} background="#e2e8f0" environment="studio" antialias={1}>
      <Light type="directional" position={[3, 5, 4]} intensity={2} />
      {[-3, -2, -1, 0, 1, 2, 3].map((x) => (
        <Mesh geometry="box" args={[0.18, 6, 0.1]} position={[x * 0.4, 0, -1.5]} material={{ color: "#0f172a", unlit: true }} />
      ))}
      <Mesh geometry="sphere" args={[0.9]} material={props.material} />
    </Scene3D>
  );
}

function Pair() {
  return (
    <View style={{ width: 240, height: 120, flexDirection: "row" }}>
      <Glass material={materials.glass} />
      <Glass material={{ ...materials.glass, thickness: 0 }} />
    </View>
  );
}

mount(() => <Composition id="glass" width={240} height={120} fps={30} durationInFrames={1} component={Pair} />);
