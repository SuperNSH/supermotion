import { mount, View } from "nsh";
import { Composition, Light, Scene3D, Text3D, useCurrentFrame, type Letter3D, type Vec3 } from "supermotion";

type Props = { only?: number; offset?: number; spin?: boolean };

const RING: Vec3[] = Array.from({ length: 361 }, (_, i) => {
  const a = Math.PI - ((i % 360) / 360) * Math.PI * 2;
  return [Math.cos(a) * 2, Math.sin(a) * 2, 0];
});

function Ring(props: Props) {
  const frame = useCurrentFrame();
  const letter = (l: Letter3D) => (props.only === undefined || l.index === props.only ? {} : { scale: 0 });
  return (
    <View style={{ width: 240, height: 240 }}>
      <Scene3D width={240} height={240} camera={{ position: [0, 0, 6], target: [0, 0, 0], orthoHeight: 6 }} environment="none" antialias={1}>
        <Light type="ambient" intensity={1} color="#ffffff" />
        <Text3D
          size={0.8}
          depth={0.1}
          align="left"
          path={RING}
          pathOffset={() => (props.spin ? frame() / 8 : (props.offset ?? 0))}
          letter={props.only === undefined ? undefined : letter}
          material={{ color: "#ff0000", roughness: 0.5 }}
        >
          IIIIIIII
        </Text3D>
      </Scene3D>
    </View>
  );
}

mount(() => <Composition id="ring" width={240} height={240} fps={30} durationInFrames={4} component={Ring} />);
