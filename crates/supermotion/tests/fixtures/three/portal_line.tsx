import { mount } from "nsh";
import { carry, Composition, Light, Mesh, Portal3D, type PortalDoor3D, type Shot3D } from "supermotion";

const SIZE = 540;

const base: Shot3D = {
  width: SIZE,
  height: SIZE,
  camera: { position: [0, 1.6, 7], target: [0, 0.8, 0], fov: 42 },
  background: "#3399ff",
  antialias: 4,
};

const doors: PortalDoor3D[] = [
  { a: { at: [-1.4, 0, 1], yaw: 10 }, b: { at: [1.4, 0, 1], yaw: -10 }, size: [1.6, 2.4] },
];

const make = (id: string, extra: Partial<Shot3D>, background?: string) => (
  <Composition
    id={id}
    width={SIZE}
    height={SIZE}
    fps={30}
    durationInFrames={2}
    background={background}
    component={() => (
      <Portal3D scene={{ ...base, ...extra }} doors={doors}>
        <Light type="directional" position={[3, 6, 5]} intensity={3} />
        <Mesh geometry="plane" args={[20, 20]} rotation={[-90, 0, 0]} material={{ color: "#ccbb99" }} />
        <Mesh geometry="sphere" args={[0.6]} position={[-1.4, 0.6, -1]} material={{ color: "#dd3333" }} />
      </Portal3D>
    )}
  />
);

const carryDoor: PortalDoor3D = {
  a: { at: [-1.5, 0, 0], yaw: 90 },
  b: { at: [1.5, 0, 0], yaw: -90 },
  size: [1.6, 2.4],
};

const carryScene: Shot3D = {
  width: SIZE,
  height: SIZE,
  camera: { position: [0, 0.8, 6], target: [0, 0.8, 0], fov: 42 },
  background: "#000000",
  environment: "none",
  toneMapping: "linear",
  antialias: 4,
};

function Carry() {
  const carried = carry({ position: [-1.5, 0.8, 0] }, carryDoor);
  if (Math.abs(carried.here.clipPlane[3] - 1.501) > 1e-9 || Math.abs(carried.there.clipPlane[3] - 1.501) > 1e-9) {
    throw new Error(`carry overlap changed: here=${carried.here.clipPlane[3]} there=${carried.there.clipPlane[3]}`);
  }
  return (
    <Portal3D scene={carryScene} doors={[carryDoor]}>
      <Mesh
        geometry="box"
        args={[1.2, 0.6, 0.6]}
        position={carried.here.position}
        rotation={carried.here.rotation}
        material={{ color: "#ff2222", unlit: true, doubleSided: true, clipPlane: carried.here.clipPlane }}
      />
      <Mesh
        geometry="box"
        args={[1.2, 0.6, 0.6]}
        position={carried.there.position}
        rotation={carried.there.rotation}
        material={{ color: "#22ff22", unlit: true, doubleSided: true, clipPlane: carried.there.clipPlane }}
      />
    </Portal3D>
  );
}

mount(() => (
  <>
    {make("aa4", {})}
    {make("dof", { dof: { focusDistance: 4, aperture: 2, maxBlur: 0.03 } })}
    {make("clear", { background: undefined }, "transparent")}
    <Composition id="carry" width={SIZE} height={SIZE} fps={30} durationInFrames={1} component={Carry} />
  </>
));
