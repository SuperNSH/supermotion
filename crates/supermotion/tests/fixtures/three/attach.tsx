import { mount, View } from "nsh";
import { Composition, Group3D, Light, Mesh, Scene3D, useCurrentFrame, useModelPose } from "supermotion";

type Point = [number, number, number];
type Props = { mode: string };

const PLACE: Point = [-1, 0, 0];

function Held(props: Props) {
  const frame = useCurrentFrame();
  const reach = () => [{ end: "Hand", target: [0, 1 - 0.25 * frame(), 0] as Point }];
  const nodes = useModelPose("arm.gltf", () => ({ position: PLACE, reach: reach() }));
  const hand = (): Point => {
    const matrix = nodes().Hand;
    return matrix === undefined ? [0, 0, 50] : [matrix[12], matrix[13], matrix[14]];
  };
  const box = () => <Mesh geometry="box" args={[0.5, 0.5, 0.02]} />;
  return (
    <View style={{ width: 320, height: 240, backgroundColor: "#000000" }}>
      <Scene3D width={320} height={240} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }} environment="none" antialias={1}>
        <Light type="ambient" intensity={1} color="#ffffff" />
        {props.mode === "held" ? (
          <Mesh src="arm.gltf" position={PLACE} reach={reach()}>
            <Group3D node="Hand">{box()}</Group3D>
          </Mesh>
        ) : (
          <Mesh src="arm.gltf" position={PLACE} reach={reach()} hide={props.mode === "hidden" ? ["Hand"] : undefined} />
        )}
        {props.mode === "posed" ? <Mesh geometry="box" args={[0.5, 0.5, 0.02]} position={hand()} /> : null}
        {props.mode === "outside" ? <Group3D node="Hand">{box()}</Group3D> : null}
        {props.mode === "shape" ? <Mesh geometry="box">{box()}</Mesh> : null}
      </Scene3D>
    </View>
  );
}

mount(() => <Composition id="held" width={320} height={240} fps={2} durationInFrames={4} component={Held} />);
