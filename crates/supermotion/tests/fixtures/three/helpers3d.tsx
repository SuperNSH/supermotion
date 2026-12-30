import { mount } from "nsh";
import {
  Composition,
  Fx,
  GroupLook3D,
  Ink3D,
  Mesh,
  Portal3D,
  RegionLook3D,
  Scene3D,
  Shake3D,
  Trail3D,
  type PortalDoor3D,
  type Shot3D,
} from "supermotion";

const SIZE = { width: 128, height: 96, fps: 30, durationInFrames: 3 };
const scene: Shot3D = {
  width: 128,
  height: 96,
  camera: { position: [0, 1, 6], target: [0, 1, 0], fov: 40 },
  environment: "none",
  toneMapping: "linear",
  background: "#203040",
};
const samePlace: PortalDoor3D[] = [{ a: { at: [0, 0, 0], yaw: 0 }, b: { at: [0, 0, 0], yaw: 180 }, size: [2, 2] }];
const apart: PortalDoor3D[] = [{ a: { at: [-1.2, 0, 0], yaw: 0 }, b: { at: [1.2, 0, -1], yaw: 180 }, size: [1.4, 2] }];

const Things = () => (
  <>
    <Mesh geometry="box" args={[0.8, 0.8, 0.8]} position={[-0.4, 1, -2]} rotation={[0, 30, 0]} objectId={1} material={{ color: "#ff5030", unlit: true }} />
    <Mesh geometry="sphere" args={[0.5]} position={[0.9, 0.8, -1.5]} material={{ color: "#30c0ff", unlit: true }} />
    <Mesh geometry="box" args={[0.4, 0.4, 0.4]} position={[0.2, 0.5, 1.5]} material={{ color: "#ffe060", unlit: true }} />
  </>
);

mount(() => (
  <>
    <Composition id="plain" {...SIZE} component={() => <Scene3D {...scene}><Things /></Scene3D>} />
    <Composition id="group" {...SIZE} component={() => <GroupLook3D scene={scene} ids={[1]} rest={[Fx.saturate(0)]}><Things /></GroupLook3D>} />
    <Composition id="region" {...SIZE} component={() => <RegionLook3D scene={scene} region={{ kind: "ball", position: [0, 1, -2], radius: 1 }} look={[Fx.saturate(0)]}><Things /></RegionLook3D>} />
    <Composition id="ink" {...SIZE} component={() => <Ink3D scene={scene} wobble={0.4} boil={15}><Things /></Ink3D>} />
    <Composition id="same-place" {...SIZE} component={() => <Portal3D scene={scene} doors={samePlace}><Things /></Portal3D>} />
    <Composition id="apart" {...SIZE} component={() => <Portal3D scene={scene} doors={apart} depth={2}><Things /></Portal3D>} />
    <Composition id="shake" {...SIZE} component={() => <Shake3D scene={scene} seed={7} amp={0.5}><Things /></Shake3D>} />
    <Composition id="trail" {...SIZE} component={() => <Scene3D {...scene}><Things /><Trail3D base={(at) => [at / 4 - 1, 0.5, 0]} tip={(at) => [at / 4 - 1, 1.5, 0]} frames={2} /></Scene3D>} />
  </>
));
