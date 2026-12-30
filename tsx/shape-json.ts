import { bakeNamed, LiveBakeContext } from "./bake";
import type { Cut3D, Tool3D } from "./cut";
import type { Cage3D, Deform3D } from "./deform";
import { FrameContext, isLive } from "./host";
import type { Material3D, Vec3 } from "./three";

type Json = Record<string, unknown>;

export type ReadCage = (cage: Cage3D) => Json | null;

export type ToolContext = {
  material: (material: Material3D) => Json | null;
  matrix: (place: { position?: Vec3; rotation?: Vec3 }) => number[];
};

function toolJson(tool: Tool3D, context: ToolContext): Json {
  if (tool.kind === "block") {
    const { kind, size, position, rotation } = tool;
    return { kind, size, matrix: context.matrix({ position, rotation }) };
  }
  if (tool.kind === "wedge") return { ...tool, axis: tool.axis ?? "y", at: tool.at ?? [0, 0, 0] };
  return tool;
}

export function cutJson(cut: Cut3D, context: ToolContext): Json {
  const { away = [], keep, inside, insideScale, thickness, fill, space } = cut;
  return {
    away: (Array.isArray(away) ? away : [away]).map((tool) => toolJson(tool, context)),
    keep: keep ? toolJson(keep, context) : null,
    inside: inside ? context.material(inside) : null,
    insideScale,
    thickness,
    fill,
    space,
  };
}

export function deformJson(deform: Deform3D | null | undefined, readCage: ReadCage): Json[] | null {
  if (deform === undefined || deform === null) return null;
  const steps: Json[] = [];
  for (const step of Array.isArray(deform) ? deform : [deform]) {
    if (!("kind" in step)) {
      const cage = readCage(step);
      if (cage === null) return null;
      steps.push(cage);
    } else if (step.kind === "lattice") {
      const { kind, box, points } = step;
      const sides = [points.length, points[0]?.length ?? 0, points[0]?.[0]?.length ?? 0];
      steps.push({ kind, box, sides, points: points.flat(3) });
    } else if (step.kind === "smear" && step.ragged !== undefined) {
      steps.push({ ...step, ragged: { width: step.ragged.width, seed: step.ragged.seed ?? 0 } });
    } else {
      steps.push(step);
    }
  }
  return steps.length === 0 ? null : steps;
}

export function cageReader(component: string): ReadCage {
  const live = isLive() ? LiveBakeContext() : undefined;
  const { frame } = FrameContext();
  return ({ baked, of, at, box }) => {
    if (box === undefined && component === "Group3D") {
      throw new Error(`${component}: a deform cage needs box: [low, high], in the space of the group`);
    }
    const points = bakeNamed(baked, live).points(of, at ?? frame());
    return points === null ? null : { kind: "cage", baked: points.baked, box: box ?? null };
  };
}

export function noCage(component: string): ReadCage {
  return () => {
    throw new Error(`${component}: a scene description has no bakes for a deform cage; use lattice`);
  };
}
