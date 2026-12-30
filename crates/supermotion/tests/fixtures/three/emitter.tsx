import { mount } from "nsh";
import { Composition, Emitter3D, Mesh, Points3D, Scene3D, Sprite3D, type Camera3D, type Vec3 } from "supermotion";

const camera: Camera3D = { position: [0, 0, 5], target: [0, 0, 0], orthoHeight: 4 };
const flight = (frame: number): Vec3 => [frame * 0.2 - 1, 0, 0];

function Comet({ life = 2, time }: { life?: number; time?: number }) {
  return (
    <Scene3D width={96} height={64} camera={camera} background="#000000" environment="none" toneMapping="linear">
      <Emitter3D
        origin={flight}
        rate={60}
        speed={0}
        size={0.6}
        opacity={1}
        colors={["#ff0000"]}
        life={life}
        {...(time === undefined ? {} : { time })}
      />
    </Scene3D>
  );
}

function Bad({ name = "Points3D" }: { name?: string }) {
  return (
    <Scene3D width={96} height={64} camera={camera}>
      {name === "Points3D" ? <Points3D positions={[[0, 0, 0]]} soft={-1} /> : null}
      {name === "Sprite3D" ? <Sprite3D soft={-1} /> : null}
      {name === "Emitter3D" ? <Emitter3D soft={-1} /> : null}
      {name === "Mesh" ? <Mesh geometry="plane" material={{ opacity: 0.5, soft: -1 }} /> : null}
    </Scene3D>
  );
}

mount(() => (
  <>
    <Composition id="comet" width={96} height={64} fps={30} durationInFrames={11} component={Comet} />
    <Composition id="long" width={96} height={64} fps={30} durationInFrames={1} component={Comet} defaultProps={{ life: 30, time: 25 }} />
    <Composition id="bad" width={96} height={64} fps={30} durationInFrames={1} component={Bad} defaultProps={{ name: "Points3D" }} />
  </>
));
