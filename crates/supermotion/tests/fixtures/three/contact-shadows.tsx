import { mount, View } from "nsh";
import { Composition, ContactShadows3D, Group3D, Mesh, Scene3D, useCurrentFrame } from "supermotion";

type Props = { mode?: string };

function Floor(props: Props) {
  const frame = useCurrentFrame();
  const mode = props.mode ?? "move";
  const x = () => (mode === "move" ? -1 + frame() : 0);
  const plane = () => {
    switch (mode) {
      case "none":
        return null;
      case "fade":
        return <ContactShadows3D size={[4, 3]} height={1.5} blur={0.2} color="#0000ff" opacity={() => 0.8 - frame() * 0.4} />;
      case "bad-size":
        return <ContactShadows3D size={0} />;
      case "bad-opacity":
        return <ContactShadows3D opacity={() => 2} />;
      default:
        return <ContactShadows3D opacity={0.8} blur={0.3} />;
    }
  };
  return (
    <View style={{ width: 120, height: 120, backgroundColor: "#ffffff" }}>
      <Scene3D
        width={120}
        height={120}
        camera={{ position: [0, 6, 0], target: [0, 0, 0], up: [0, 0, -1], orthoHeight: 4, near: 5.9 }}
        environment="none"
        toneMapping="linear"
        antialias={1}
      >
        <Mesh geometry="box" args={[4, 0.1, 4]} position={[0, -0.05, 0]} material={{ color: "#ffffff", unlit: true }} />
        <Mesh geometry="box" args={[0.6, 0.6, 0.6]} position={() => [x(), 0.3, 0]} material={{ color: "#ff0000", unlit: true }} />
        <Group3D>{plane()}</Group3D>
      </Scene3D>
    </View>
  );
}

mount(() => [
  <Composition key="contact" id="contact" width={120} height={120} fps={30} durationInFrames={3} component={Floor} />,
]);
