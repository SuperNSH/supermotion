import { mount, View } from "nsh";
import { Composition, Light, Scene3D, Text3D } from "supermotion";
import bold from "../fonts/Stem-Bold.ttf";
import regular from "../fonts/Stem-Regular.ttf";
import variable from "../fonts/StemVariable.ttf";

function Scene(props: { family: "static" | "variable"; weight: number }) {
  const stem = props.weight > 500 ? bold : regular;
  return (
    <View style={{ width: 320, height: 240 }}>
      <Scene3D width={320} height={240} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }} environment="none" antialias={1}>
        <Light type="ambient" intensity={1} color="#ffffff" />
        <Text3D size={1.2} depth={0.1} fontFamily={props.family === "static" ? stem : variable} fontWeight={props.weight} material={{ color: "#ff0000", roughness: 0.5 }}>
          I
        </Text3D>
      </Scene3D>
    </View>
  );
}

mount(() => (
  <Composition
    id="weights"
    width={320}
    height={240}
    fps={30}
    durationInFrames={1}
    component={Scene}
    defaultProps={{ family: "static" as const, weight: 400 }}
  />
));
