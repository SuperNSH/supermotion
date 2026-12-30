import type { JSX } from "nsh";
import { useBake } from "./bake";
import { planes } from "./cut";
import type { Fracture, FracturePiece } from "./fracture";
import { FrameContext } from "./host";
import { type Baked3D, type Material3D, Mesh, type MeshProps } from "./three";

type Look3D = Omit<MeshProps, "src" | "geometry" | "args" | "baked" | "cut" | "deform" | "instances" | "subdivide">;

export type Pieces3DProps = Look3D & {
  of: Fracture;
  baked: string;
  at?: number;
  inside?: Material3D;
  insideScale?: number;
};

export function Pieces3D(props: Pieces3DProps): JSX.Element {
  const bake = useBake(props.baked);
  const { frame } = FrameContext();
  const { src, thickness, fill } = props.of;
  const pieces = bake.ready ? props.of.pieces : [];
  const names = new Set(pieces.map((piece) => `${piece.name}[0]`));
  const releases = bake.events({ kind: "release" }).filter(({ a }) => a !== null && names.has(a));
  const first = releases.reduce((least, event) => Math.min(least, event.frame + event.sub), Infinity);
  const at = () => props.at ?? frame();
  const whole = () => at() <= first;
  const placed = ({ name, center }: FracturePiece): Baked3D | null => {
    const moved = whole() ? null : bake.transform(name, 0, at());
    return moved === null ? null : { ...moved, from: center };
  };
  return (
    <>
      <Mesh {...props} src={src} baked={whole() ? undefined : null} />
      {pieces.map((piece) => (
        <Mesh
          {...props}
          src={src}
          baked={placed(piece)}
          cut={{ keep: planes(piece.planes), inside: props.inside, insideScale: props.insideScale, thickness, fill }}
        />
      ))}
    </>
  );
}
