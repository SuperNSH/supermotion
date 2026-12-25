import { mount, View } from "nsh";
import { Composition, Mesh, Scene3D, Schema } from "supermotion";

const schema = Schema.object({ color: Schema.color({ default: "tomato" }) });

function Swatches(props: { color: string }) {
  return (
    <View style={{ width: 80, height: 40, backgroundColor: "#ffffff" }}>
      <View style={{ position: "absolute", left: 0, top: 0, width: 40, height: 40, backgroundColor: props.color }} />
      <View style={{ position: "absolute", left: 40, top: 0, width: 40, height: 40 }}>
        <Scene3D width={40} height={40} camera={{ position: [0, 0, 2], target: [0, 0, 0] }} toneMapping="linear">
          <Mesh geometry="plane" args={[8, 8]} material={{ color: props.color, unlit: true }} />
        </Scene3D>
      </View>
    </View>
  );
}

mount(() => (
  <Composition id="css-colors" width={80} height={40} fps={30} durationInFrames={1} component={Swatches} schema={schema} />
));
