import { mount } from "nsh";
import { Composition, Mesh, Scene3D, type Camera3D } from "supermotion";

const camera = { src: "shot.gltf", camera: "Shot", projection: "equirect" } as unknown as Camera3D;

mount(() => (
  <Composition
    id="panorama"
    width={64}
    height={32}
    fps={30}
    durationInFrames={1}
    component={() => (
      <Scene3D width={64} height={32} camera={camera} environment="none">
        <Mesh geometry="box" material={{ color: "#d04030", unlit: true }} />
      </Scene3D>
    )}
  />
));
