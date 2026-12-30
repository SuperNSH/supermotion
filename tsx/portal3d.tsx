import { parseColor } from "./color-parse";
import { Layer } from "./layer";
import {
  type ClipPlane3D,
  finite,
  MATTE_ONLY_ID,
  point,
  read,
  ShotBox,
  type ShotChildren3D,
  type ShotPicture,
  shotPicture,
  type ShotView3D,
  viewOf,
  within,
} from "./shot3d";
import { type Camera3D, Group3D, Mesh, projectToScreen, type Vec2, type Vec3 } from "./three";

export type PortalEnd3D = { at: Vec3; yaw: number };

export type PortalDoor3D = { a: PortalEnd3D; b: PortalEnd3D; size: Vec2 };

export type Portal3DProps = ShotChildren3D & { doors: readonly PortalDoor3D[]; depth?: number };

export type CarriedPose3D = { position: Vec3; rotation: Vec3; clipPlane: ClipPlane3D };

export type CarryOptions3D = { end?: "a" | "b"; side?: "front" | "back" };

type Link = { from: PortalEnd3D; to: PortalEnd3D; size: Vec2 };

type Screen = { width: number; height: number };

const MAX_DEPTH = 4;
const OCCLUDER_ID = 254;
const SILL_OVERLAP = 1e-3;
const SILL_SHARE = 0.02;
const BLURRED_SILL_SHARE = 0.12;
const OFFSCREEN_MARGIN = 0.25;

function turned([x, y, z]: Vec3, degrees: number): Vec3 {
  const angle = (degrees * Math.PI) / 180;
  const c = Math.cos(angle);
  const s = Math.sin(angle);
  return [x * c + z * s, y, z * c - x * s];
}

function minus(a: Vec3, b: Vec3): Vec3 {
  return [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
}

function plus(a: Vec3, b: Vec3): Vec3 {
  return [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
}

function halfTurnBetween(from: PortalEnd3D, to: PortalEnd3D): number {
  return to.yaw - from.yaw + 180;
}

function throughPoint(at: Vec3, { from, to }: Pick<Link, "from" | "to">): Vec3 {
  return plus(turned(minus(at, from.at), halfTurnBetween(from, to)), to.at);
}

function sideOf(at: Vec3, end: PortalEnd3D): 1 | -1 {
  return turned(minus(at, end.at), -end.yaw)[2] < 0 ? -1 : 1;
}

function facingPlane(end: PortalEnd3D, side: 1 | -1, overlap = SILL_OVERLAP): ClipPlane3D {
  const [x, y, z] = turned([0, 0, side], end.yaw);
  return [x, y, z, overlap - (x * end.at[0] + y * end.at[1] + z * end.at[2])];
}

function isBehind([x, y, z, offset]: ClipPlane3D, at: Vec3): boolean {
  return x * at[0] + y * at[1] + z * at[2] + offset < 0;
}

function checkedEnd(component: string, name: string, end: PortalEnd3D): PortalEnd3D {
  point(component, `${name}.at`, end.at);
  finite(component, `${name}.yaw`, end.yaw);
  return end;
}

function checkedDoor(component: string, name: string, door: PortalDoor3D): PortalDoor3D {
  within(component, `${name}.size[0]`, door.size[0], 1e-6);
  within(component, `${name}.size[1]`, door.size[1], 1e-6);
  checkedEnd(component, `${name}.a`, door.a);
  checkedEnd(component, `${name}.b`, door.b);
  return door;
}

function linksOf(doors: readonly PortalDoor3D[]): Link[] {
  return doors.flatMap((given, index) => {
    const { a, b, size } = checkedDoor("Portal3D", `doors[${index}]`, given);
    return [
      { from: a, to: b, size },
      { from: b, to: a, size },
    ];
  });
}

function otherWay(link: number): number {
  return link ^ 1;
}

function isClearBackground(background: unknown): boolean {
  if (background === undefined || background === null) return true;
  if (typeof background === "string") return background !== "environment" && parseColor(background, "Portal3D")[3] < 1;
  if (Array.isArray(background)) return background.length === 4 && Number(background[3]) < 1;
  return false;
}

function throughView({ camera, clipPlanes }: ShotView3D, link: Link, ownPlanes: number, blurred: boolean): ShotView3D {
  const up = turned(camera.up ?? [0, 1, 0], halfTurnBetween(link.from, link.to));
  const moved: Camera3D = { ...camera, up, position: throughPoint(camera.position, link), target: throughPoint(camera.target, link) };
  // why: antialiasing and blur read past the sill, so the far floor must go on a few pixels in front of it.
  const share = blurred ? BLURRED_SILL_SHARE : SILL_SHARE;
  const overlap = Math.max(SILL_OVERLAP, share * Math.hypot(...minus(camera.position, link.from.at)));
  const cut = facingPlane(link.to, sideOf(camera.position, link.from), overlap);
  return { camera: moved, clipPlanes: [...clipPlanes.slice(0, ownPlanes), cut] };
}

function corners({ from, size: [width, height] }: Link): Vec3[] {
  const flat: Vec3[] = [
    [-width / 2, 0, 0],
    [width / 2, 0, 0],
    [width / 2, height, 0],
    [-width / 2, height, 0],
  ];
  return flat.map((corner) => plus(turned(corner, from.yaw), from.at));
}

function mayShow(link: Link, { camera, clipPlanes }: ShotView3D, screen: Screen): boolean {
  const points = corners(link);
  if (clipPlanes.some((plane) => points.every((corner) => isBehind(plane, corner)))) return false;
  const seen = points.map((corner) => projectToScreen(corner, { camera, ...screen }));
  const inFront = seen.filter((at) => Number.isFinite(at.x) && Number.isFinite(at.y) && at.depth >= 0);
  if (inFront.length === 0) return false;
  if (inFront.length < seen.length || camera.lensShift !== undefined) return true;
  const outside = (values: number[], length: number) =>
    Math.max(...values) < -OFFSCREEN_MARGIN * length || Math.min(...values) > (1 + OFFSCREEN_MARGIN) * length;
  return !outside(seen.map((at) => at.x), screen.width) && !outside(seen.map((at) => at.y), screen.height);
}

function DoorFill(props: { link: Link; objectId: number }) {
  return (
    <Group3D position={props.link.from.at} rotation={[0, props.link.from.yaw, 0]}>
      <Mesh
        geometry="plane"
        args={[props.link.size[0], props.link.size[1]]}
        position={[0, props.link.size[1] / 2, 0]}
        objectId={props.objectId}
        material={{ unlit: true, doubleSided: true }}
      />
    </Group3D>
  );
}

type OpeningsProps = {
  picture: ShotPicture;
  links: () => Link[];
  count: number;
  ownPlanes: () => number;
  blurred: () => boolean;
  screen: () => Screen;
  view: () => ShotView3D;
  exit: number | null;
  depth: number;
};

function Openings(props: OpeningsProps) {
  const { picture, links, count, ownPlanes, blurred, screen, view, exit, depth } = props;
  const open = Array.from({ length: count }, (_, index) => index).filter((index) => index !== exit);
  return (
    <>
      {open.map((index) => {
        const next = () => throughView(view(), links()[index], ownPlanes(), blurred());
        const Fills = () => (
          <>
            {open.map((other) => (
              <DoorFill link={links()[other]} objectId={other === index ? MATTE_ONLY_ID : OCCLUDER_ID} />
            ))}
          </>
        );
        return (
          <If when={mayShow(links()[index], view(), screen())}>
            {() => (
              <Layer matte={{ element: picture({ output: { kind: "matte", ids: [MATTE_ONLY_ID] }, view, extra: () => <Fills /> }) }}>
                {picture({ view: next })}
                {depth > 1 ? <Openings {...props} view={next} exit={otherWay(index)} depth={depth - 1} /> : null}
              </Layer>
            )}
          </If>
        );
      })}
    </>
  );
}

export function Portal3D(props: Portal3DProps) {
  const component = "Portal3D";
  const depth = props.depth ?? 1;
  if (!Number.isInteger(depth) || depth < 1 || depth > MAX_DEPTH) {
    throw new Error(`${component}: depth must be a whole number from 1 to ${MAX_DEPTH}, got ${depth}`);
  }
  if (!Array.isArray(props.doors) || props.doors.length === 0) {
    throw new Error(`${component}: doors needs at least one { a: { at, yaw }, b: { at, yaw }, size: [width, height] }`);
  }
  const count = linksOf(props.doors).length;
  const picture = shotPicture(component, props);
  const links = () => {
    const all = linksOf(props.doors);
    if (all.length !== count) throw new Error(`${component}: the number of doors must stay the same; move a door out of view instead`);
    return all;
  };
  const view = () => viewOf(component, props.scene);
  const screen = () => ({ width: read(props.scene.width), height: read(props.scene.height) });
  const plain = picture();
  let base = plain;
  if (isClearBackground(read(props.scene.background))) {
    const allIndices = Array.from({ length: count }, (_, index) => index);
    const AllDoors = () => (
      <>
        {allIndices.map((index) => (
          <If when={mayShow(links()[index], view(), screen())}>
            {() => <DoorFill link={links()[index]} objectId={MATTE_ONLY_ID} />}
          </If>
        ))}
      </>
    );
    base = (
      <Layer
        matte={{
          element: picture({ output: { kind: "matte", ids: [MATTE_ONLY_ID] }, view, extra: () => <AllDoors /> }),
          invert: true,
        }}
      >
        {plain}
      </Layer>
    );
  }
  return (
    <ShotBox scene={props.scene}>
      {base}
      <Openings
        picture={picture}
        links={links}
        count={count}
        ownPlanes={() => view().clipPlanes.length}
        blurred={() => read(props.scene.dof) !== undefined}
        screen={screen}
        view={view}
        exit={null}
        depth={depth}
      />
    </ShotBox>
  );
}

export function carry(
  pose: { position: Vec3; rotation?: Vec3 },
  door: PortalDoor3D,
  options: CarryOptions3D = {},
): { here: CarriedPose3D; there: CarriedPose3D } {
  const component = "carry";
  const { a, b } = checkedDoor(component, "door", door);
  const [from, to] = options.end === "b" ? [b, a] : [a, b];
  const side = options.side === "back" ? -1 : 1;
  const position = point(component, "position", pose.position);
  const [pitch, yaw, roll] = point(component, "rotation", pose.rotation ?? [0, 0, 0]);
  return {
    here: { position, rotation: [pitch, yaw, roll], clipPlane: facingPlane(from, side) },
    there: {
      position: throughPoint(position, { from, to }),
      rotation: [pitch, yaw + halfTurnBetween(from, to), roll],
      clipPlane: facingPlane(to, side),
    },
  };
}
