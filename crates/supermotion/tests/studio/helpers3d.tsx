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
  Trail3D,
  type PortalDoor3D,
  type Shot3D,
} from "../../../../tsx/index.tsx";

const SIZE = { width: 64, height: 48, fps: 30, durationInFrames: 10 };
const scene: Shot3D = { width: 64, height: 48, camera: { position: [0, 1, 6], target: [0, 1, 0], fov: 40 } };
const doors: PortalDoor3D[] = [{ a: { at: [-1, 0, 0], yaw: 0 }, b: { at: [1, 0, 0], yaw: 180 }, size: [1, 2] }];
const Boxes = () => (
  <>
    <Mesh geometry="box" objectId={1} />
    <Mesh geometry="sphere" position={[1, 0, 0]} />
  </>
);

mount(() => (
  <>
    <Composition id="group" {...SIZE} component={() => <GroupLook3D scene={scene} ids={[1]} rest={[Fx.saturate(0)]}><Boxes /></GroupLook3D>} />
    <Composition id="region" {...SIZE} component={() => <RegionLook3D scene={scene} region={{ kind: "ball", position: [0, 0, 0], radius: 1 }} look={[Fx.saturate(0)]}><Boxes /></RegionLook3D>} />
    <Composition id="ink" {...SIZE} component={() => <Ink3D scene={scene} ids={{ 1: 4 }} wobble={0.4} boil={8}><Boxes /></Ink3D>} />
    <Composition id="portal" {...SIZE} component={() => <Portal3D scene={scene} doors={doors}><Boxes /></Portal3D>} />
    <Composition id="portal-deep" {...SIZE} component={() => <Portal3D scene={scene} doors={doors} depth={2}><Boxes /></Portal3D>} />
    <Composition id="trail" {...SIZE} component={() => <Scene3D {...scene}><Trail3D base={(at) => [at, 0, 0]} tip={(at) => [at, 1, 0]} frames={2} /></Scene3D>} />
    <Composition id="no-look" {...SIZE} component={() => <GroupLook3D scene={scene} ids={[1]}><Boxes /></GroupLook3D>} />
    <Composition id="bad-radius" {...SIZE} component={() => <RegionLook3D scene={scene} region={{ kind: "disc", position: [0, 0, 0], radius: -1 }} look={[]}><Boxes /></RegionLook3D>} />
    <Composition id="bad-width" {...SIZE} component={() => <Ink3D scene={scene} width={40}><Boxes /></Ink3D>} />
    <Composition id="bad-depth" {...SIZE} component={() => <Portal3D scene={scene} doors={doors} depth={9}><Boxes /></Portal3D>} />
    <Composition id="bad-trail" {...SIZE} component={() => <Scene3D {...scene}><Trail3D base={() => [0, 0, 0]} tip={() => [0, 1, 0]} frames={0} /></Scene3D>} />
  </>
));
