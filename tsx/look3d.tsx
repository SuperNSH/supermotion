import type { JSX } from "nsh";

import { Effects, type Effect } from "./effects";
import { Layer } from "./layer";
import { MATTE_ONLY_ID, objectIds, point, type Shot3D, ShotBox, type ShotChildren3D, type ShotPicture, shotPicture, within } from "./shot3d";
import { Mesh, type Vec3 } from "./three";

export type { Shot3D } from "./shot3d";

type Looks3D = { look?: readonly Effect[]; rest?: readonly Effect[] };

export type GroupLook3DProps = ShotChildren3D & Looks3D & { ids: readonly number[] };

export type Region3D =
  | { kind: "disc"; position: Vec3; radius: number; rotation?: Vec3 }
  | { kind: "ball"; position: Vec3; radius: number };

export type RegionLook3DProps = ShotChildren3D & Looks3D & { region: Region3D };

const DISC_SEGMENTS = 96;

function requireLook(component: string, props: Looks3D): void {
  if (props.look !== undefined || props.rest !== undefined) return;
  throw new Error(`${component}: give look, rest or both, such as rest={[Fx.saturate(0)]}`);
}

function TwoLooks(props: Looks3D & { scene: Shot3D; picture: ShotPicture; matte: () => JSX.Element }) {
  return (
    <ShotBox scene={props.scene}>
      <Effects chain={props.rest ?? []}>{props.picture()}</Effects>
      <Layer matte={{ element: props.matte() }}>
        <Effects chain={props.look ?? []}>{props.picture()}</Effects>
      </Layer>
    </ShotBox>
  );
}

export function GroupLook3D(props: GroupLook3DProps) {
  const component = "GroupLook3D";
  requireLook(component, props);
  const picture = shotPicture(component, props);
  const matte = () => picture({ output: () => ({ kind: "matte", ids: objectIds(component, props.ids) }) });
  return <TwoLooks scene={props.scene} look={props.look} rest={props.rest} picture={picture} matte={matte} />;
}

function regionOf(component: string, region: Region3D): Region3D {
  if (region.kind !== "disc" && region.kind !== "ball") {
    throw new Error(`${component}: region.kind must be "disc" or "ball", got ${JSON.stringify((region as { kind?: unknown }).kind)}`);
  }
  point(component, "region.position", region.position);
  within(component, "region.radius", region.radius, 0);
  return region;
}

export function RegionLook3D(props: RegionLook3DProps) {
  const component = "RegionLook3D";
  requireLook(component, props);
  const picture = shotPicture(component, props);
  const region = () => regionOf(component, props.region);
  const turned = (): Vec3 => {
    const shape = region();
    return shape.kind === "disc" ? (shape.rotation ?? [0, 0, 0]) : [0, 0, 0];
  };
  const Shape = () => (
    <Mesh
      geometry={region().kind === "disc" ? "circle" : "sphere"}
      args={region().kind === "disc" ? [1, DISC_SEGMENTS] : [1]}
      position={region().position}
      rotation={turned()}
      scale={Math.max(region().radius, 1e-6)}
      objectId={MATTE_ONLY_ID}
      material={{ unlit: true, doubleSided: true }}
    />
  );
  const matte = () => picture({ output: { kind: "matte", ids: [MATTE_ONLY_ID] }, extra: () => <Shape /> });
  return <TwoLooks scene={props.scene} look={props.look} rest={props.rest} picture={picture} matte={matte} />;
}
