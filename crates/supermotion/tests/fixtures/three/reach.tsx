import { mount, View } from "nsh";
import { Composition, Light, Mesh, Scene3D, useCurrentFrame, useModelInfo } from "supermotion";

type Props = { mode: string };

function Arm(props: Props) {
  const frame = useCurrentFrame();
  const info = useModelInfo("arm.gltf");
  const reach = () => {
    if (props.mode === "rig") {
      const rig = info().rig.map((node) => `${node.name}<${node.parent}@${node.position.join(",")}`).join(" ");
      return [{ end: rig || "Hand", target: [0, 1, 0] as [number, number, number] }];
    }
    if (props.mode === "zero") return [{ end: "Hand", target: [0, 1, 0] as [number, number, number], weight: 0 }];
    if (props.mode === "reach") return [{ end: "Hand", target: [0, 1, 0] as [number, number, number] }];
    if (props.mode === "floor") return [{ end: "Hand", target: [0, -1, 0] as [number, number, number] }];
    if (props.mode === "move") return [{ end: "Hand", target: [0, 0.25 * frame(), 0] as [number, number, number], pole: [0, 0, 2] as [number, number, number] }];
    if (props.mode === "chain") return [{ end: "Tip", target: [-0.9 * frame(), 0.4 * frame(), 0] as [number, number, number], chain: 3 }];
    if (props.mode === "bad") return [{ end: "Paw", target: [0, 1, 0] as [number, number, number] }];
    return undefined;
  };
  const lookAt = () => (props.mode === "look" ? [{ node: "Elbow", target: [4.33, 0, 2.5] as [number, number, number] }] : undefined);
  return (
    <View style={{ width: 320, height: 240, backgroundColor: "#000000" }}>
      <Scene3D width={320} height={240} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }} environment="none" antialias={1}>
        <Light type="ambient" intensity={1} color="#ffffff" />
        <Mesh src={props.mode === "chain" || props.mode === "tail" ? "tail.gltf" : "arm.gltf"} position={[-1, 0, 0]} reach={reach()} lookAt={lookAt()} floor={props.mode === "floor" ? 0 : undefined} />
      </Scene3D>
    </View>
  );
}

mount(() => [<Composition key="arm" id="arm" width={320} height={240} fps={2} durationInFrames={4} component={Arm} />]);
