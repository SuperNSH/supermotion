import { mount, ShaderEffect, View } from "nsh";
import { Composition, Group3D, Layer, Mesh, Scene3D, sceneDesc, SceneOutput, type Output3D, type Scene3DProps, useCurrentFrame } from "supermotion";

const SAME = `fn shade(uv: vec2f) -> vec4f { return sample_content(uv); }`;
const FILL = { position: "absolute", left: 0, top: 0, width: 64, height: 64 } as const;
const camera = { position: [0, 0, 5] as [number, number, number], target: [0, 0, 0] as [number, number, number], fov: 40 };

const stored = sceneDesc({ camera, output: { kind: "matte", ids: [7] }, objects: [{ kind: "mesh", geometry: "box", objectId: 7 }] });
if (JSON.stringify(stored.output) !== '{"kind":"matte","ids":[7]}') throw new Error("sceneDesc drops output");
if ((stored.objects![0] as { objectId?: number }).objectId !== 7) throw new Error("sceneDesc drops objectId");

function Boxes(props: { output?: Scene3DProps["output"] }) {
  return (
    <Scene3D width={64} height={64} camera={camera} environment="none" toneMapping="linear" output={props.output}>
      <Group3D objectId={37}>
        <Mesh geometry="box" args={[1, 1, 1]} material={{ color: "#ff0000", unlit: true }} />
        <Mesh geometry="box" args={[0.6, 0.6, 0.6]} position={[1.4, 0, 0]} objectId={200} />
      </Group3D>
    </Scene3D>
  );
}

const ids = () => (
  <ShaderEffect source={SAME} style={FILL}>
    <Boxes output="objectId" />
  </ShaderEffect>
);

const behind = () => (
  <View style={FILL}>
    <Boxes />
    <View style={{ position: "absolute", left: 0, top: 28, width: 64, height: 8, backgroundColor: "#00ff00" }} />
    <View style={FILL}>
      <Layer matte={{ element: <Boxes output={{ kind: "matte", ids: [37] }} /> }} style={FILL}>
        <Boxes />
      </Layer>
    </View>
  </View>
);

const OUTPUTS: Record<"ink" | "ids" | "hero", Output3D> = { ink: "normal", ids: "objectId", hero: { kind: "matte", ids: [37] } };

function Turning(props: Pick<Scene3DProps, "output" | "outputs" | "children">) {
  const frame = useCurrentFrame();
  return (
    <Scene3D width={64} height={64} camera={camera} environment="none" output={props.output} outputs={props.outputs}>
      <Group3D objectId={37} rotation={() => [0, frame() * 20, 0]}>
        <Mesh geometry="box" args={[1, 1, 1]} material={{ color: "#ff0000", unlit: true }} />
      </Group3D>
      {props.children}
    </Scene3D>
  );
}

const named = ({ show = "ink" }: { show?: keyof typeof OUTPUTS }) => (
  <View style={{ ...FILL, backgroundColor: "#0000ff" }}>
    <Turning outputs={OUTPUTS}>
      <View style={{ ...FILL, backgroundColor: "#0000ff" }}>
        <SceneOutput of={show} />
      </View>
    </Turning>
  </View>
);

const alone = ({ show = "ink" }: { show?: keyof typeof OUTPUTS }) => (
  <View style={{ ...FILL, backgroundColor: "#0000ff" }}>
    <Turning output={OUTPUTS[show]} />
  </View>
);

const picture = ({ outputs = false }: { outputs?: boolean }) => (
  <View style={{ ...FILL, backgroundColor: "#0000ff" }}>{outputs ? <Turning outputs={OUTPUTS} /> : <Turning />}</View>
);

const layered = () => (
  <Turning outputs={OUTPUTS}>
    <View style={{ position: "absolute", left: 0, top: 28, width: 64, height: 8, backgroundColor: "#00ff00" }} />
    <Layer matte={{ element: <SceneOutput of="hero" /> }} style={FILL}>
      <View style={{ ...FILL, backgroundColor: "#ff0000" }} />
    </Layer>
  </Turning>
);

const unknown = () => (
  <Turning outputs={OUTPUTS}>
    <SceneOutput of="pencil" />
  </Turning>
);

const unnamed = () => (
  <Turning>
    <SceneOutput of="ink" />
  </Turning>
);

const outside = () => <SceneOutput of="ink" />;

const taken = () => <Turning outputs={{ color: "normal" }} />;

mount(() => (
  <>
    <Composition id="named" width={64} height={64} fps={30} durationInFrames={3} component={named} />
    <Composition id="alone" width={64} height={64} fps={30} durationInFrames={3} component={alone} />
    <Composition id="picture" width={64} height={64} fps={30} durationInFrames={3} component={picture} />
    <Composition id="layered" width={64} height={64} fps={30} durationInFrames={2} component={layered} />
    <Composition id="unknown" width={64} height={64} fps={30} durationInFrames={1} component={unknown} />
    <Composition id="unnamed" width={64} height={64} fps={30} durationInFrames={1} component={unnamed} />
    <Composition id="outside" width={64} height={64} fps={30} durationInFrames={1} component={outside} />
    <Composition id="taken" width={64} height={64} fps={30} durationInFrames={1} component={taken} />
    <Composition id="ids" width={64} height={64} fps={30} durationInFrames={2} component={ids} />
    <Composition id="behind" width={64} height={64} fps={30} durationInFrames={2} component={behind} />
  </>
));
