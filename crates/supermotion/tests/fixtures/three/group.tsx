import { mount, View } from "nsh";
import { Composition, Group3D, Light, Mesh, Scene3D, useCurrentFrame } from "supermotion";

const CONDITION_WIDTH = 160;
const CONDITION_HEIGHT = 90;

function Offset() {
  return (
    <View style={{ width: 320, height: 240 }}>
      <Scene3D width={320} height={240} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }} environment="none" antialias={1}>
        <Light type="ambient" intensity={1} color="#ffffff" />
        <Group3D position={[1, 0, 0]}>
          <Mesh geometry="box" material={{ color: "#ff0000", roughness: 0.5 }} />
        </Group3D>
      </Scene3D>
    </View>
  );
}

function RedBox(props: { x: number }) {
  return <Mesh geometry="box" args={[1.2, 1.2, 1.2]} position={[props.x, 0, 0]} material={{ color: "#ff0000", unlit: true }} />;
}

function GroupConditionOn() {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={CONDITION_WIDTH}
      height={CONDITION_HEIGHT}
      camera={{ position: [0, 0, 6], target: [0, 0, 0], fov: 40 }}
      background="#000000"
      environment="none"
      toneMapping="linear"
      antialias={1}
    >
      <Light type="ambient" intensity={1} color="#ffffff" />
      {frame() > 4 && <RedBox x={-1.5} />}
      <Group3D>{frame() > 4 && <RedBox x={1.5} />}</Group3D>
    </Scene3D>
  );
}

function GroupConditionOff() {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={CONDITION_WIDTH}
      height={CONDITION_HEIGHT}
      camera={{ position: [0, 0, 6], target: [0, 0, 0], fov: 40 }}
      background="#000000"
      environment="none"
      toneMapping="linear"
      antialias={1}
    >
      <Light type="ambient" intensity={1} color="#ffffff" />
      {frame() < 5 && <RedBox x={-1.5} />}
      <Group3D>{frame() < 5 && <RedBox x={1.5} />}</Group3D>
    </Scene3D>
  );
}

function ModelCondition() {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={CONDITION_WIDTH}
      height={CONDITION_HEIGHT}
      camera={{ position: [0, 0, 6], target: [0, 0, 0], fov: 40 }}
      background="#000000"
      environment="none"
      toneMapping="linear"
      antialias={1}
    >
      <Light type="ambient" intensity={1} color="#ffffff" />
      <Mesh src="arm.gltf" position={[-1.5, 0, 0]}>
        {frame() > 4 && <RedBox x={0} />}
      </Mesh>
      <Mesh src="arm.gltf" position={[1.5, 0, 0]}>
        {frame() < 5 && <RedBox x={0} />}
      </Mesh>
    </Scene3D>
  );
}

function SmallRedBox(props: { x: number }) {
  return <Mesh geometry="box" args={[0.8, 0.8, 0.8]} position={[props.x, 0, 0]} material={{ color: "#ff0000", unlit: true }} />;
}

function NestedGroupMixedSiblings() {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={CONDITION_WIDTH}
      height={CONDITION_HEIGHT}
      camera={{ position: [0, 0, 6], target: [0, 0, 0], fov: 40 }}
      background="#000000"
      environment="none"
      toneMapping="linear"
      antialias={1}
    >
      <Light type="ambient" intensity={1} color="#ffffff" />
      <Group3D position={[0.5, 0, 0]}>
        <SmallRedBox x={-3.4} />
        {frame() > 4 && <SmallRedBox x={-1.5} />}
        <Group3D position={[0.5, 0, 0]}>{frame() > 4 && <SmallRedBox x={0} />}</Group3D>
        <Group3D position={[2.4, 0, 0]}>{() => frame() < 5 && <SmallRedBox x={0} />}</Group3D>
      </Group3D>
    </Scene3D>
  );
}

mount(() => (
  <>
    <Composition id="group" width={320} height={240} fps={30} durationInFrames={1} component={Offset} />
    <Composition id="group-on" width={CONDITION_WIDTH} height={CONDITION_HEIGHT} fps={30} durationInFrames={11} component={GroupConditionOn} />
    <Composition id="group-off" width={CONDITION_WIDTH} height={CONDITION_HEIGHT} fps={30} durationInFrames={11} component={GroupConditionOff} />
    <Composition id="model-condition" width={CONDITION_WIDTH} height={CONDITION_HEIGHT} fps={30} durationInFrames={11} component={ModelCondition} />
    <Composition id="nested-mixed" width={CONDITION_WIDTH} height={CONDITION_HEIGHT} fps={30} durationInFrames={11} component={NestedGroupMixedSiblings} />
  </>
));
