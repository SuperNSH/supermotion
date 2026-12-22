import { mount, View } from "nsh";
import { Composition, GridHelper3D, Scene3D, type Camera3D } from "supermotion";

const ABOVE: Camera3D = { position: [0, 10, 0], target: [0, 0, 0], up: [0, 0, -1], orthoHeight: 5 };

function Grid(props: { divisions: number }) {
  return (
    <Scene3D width={100} height={100} camera={ABOVE} background="#000000" environment="none" toneMapping="linear">
      <GridHelper3D size={4} divisions={props.divisions} lineWidth={0.2} colorCenter="#ff0000" colorGrid="#0000ff" />
    </Scene3D>
  );
}

function Grids() {
  return (
    <View style={{ width: 200, height: 100, flexDirection: "row" }}>
      <Grid divisions={4} />
      <Grid divisions={3} />
    </View>
  );
}

mount(() => <Composition id="grid" width={200} height={100} fps={30} durationInFrames={1} component={Grids} />);
