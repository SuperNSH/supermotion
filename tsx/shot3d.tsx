import { View, type JSX } from "nsh";

import { type CopiedContent, ownContent } from "./copies";
import { shownNumber } from "./math";
import { type Camera3D, type ModelCamera3D, type Output3D, Scene3D, type Scene3DProps, type Vec3 } from "./three";

export type Shot3D = Omit<Scene3DProps, "output" | "children">;

export type ShotChildren3D = { scene: Shot3D; children?: CopiedContent };

export type ClipPlane3D = [number, number, number, number];

export type ShotView3D = { camera: Camera3D; clipPlanes: ClipPlane3D[] };

export type ShotPicture = (options?: { output?: Output3D | (() => Output3D); extra?: () => JSX.Element; view?: () => ShotView3D }) => JSX.Element;

export const MATTE_ONLY_ID = 255;

export function read<T>(value: T | (() => T)): T {
  return typeof value === "function" ? (value as () => T)() : value;
}

export function within(component: string, name: string, value: number, min: number, max: number = Infinity): number {
  if (Number.isFinite(value) && value >= min && value <= max) return value;
  const range = max === Infinity ? `${min} or more` : `from ${min} to ${max}`;
  throw new Error(`${component}: ${name} must be a number ${range}, got ${shownNumber(value)}`);
}

export function finite(component: string, name: string, value: number): number {
  if (Number.isFinite(value)) return value;
  throw new Error(`${component}: ${name} must be a finite number, got ${shownNumber(value)}`);
}

export function point(component: string, name: string, value: Vec3): Vec3 {
  if (Array.isArray(value) && value.length === 3 && value.every((part) => Number.isFinite(part))) return value;
  throw new Error(`${component}: ${name} must be [x, y, z] with finite numbers, got ${JSON.stringify(value)}`);
}

export function objectIds(component: string, ids: readonly number[]): number[] {
  if (!Array.isArray(ids) || ids.length === 0) throw new Error(`${component}: ids needs at least one objectId`);
  for (const id of ids) {
    if (!Number.isInteger(id) || id < 1 || id > MATTE_ONLY_ID) {
      throw new Error(`${component}: ids takes whole numbers from 1 to ${MATTE_ONLY_ID}, got ${shownNumber(id)}`);
    }
  }
  return [...ids];
}

export function shotPicture(component: string, props: ShotChildren3D): ShotPicture {
  const content = ownContent(component, () => props.children);
  let copies = 0;
  return ({ output = "color", extra, view } = {}) => {
    const copy = copies++;
    const Extra = extra;
    if (view === undefined) {
      return (
        <Scene3D {...props.scene} output={output}>
          {content(copy)}
          {Extra === undefined ? null : <Extra />}
        </Scene3D>
      );
    }
    return (
      <Scene3D {...props.scene} output={output} camera={view().camera} clipPlanes={view().clipPlanes}>
        {content(copy)}
        {Extra === undefined ? null : <Extra />}
      </Scene3D>
    );
  };
}

export function viewOf(component: string, scene: Shot3D): ShotView3D {
  const camera: Camera3D | ModelCamera3D = read(scene.camera);
  if ("src" in camera || camera.projection !== undefined || camera.projectionMatrix !== undefined) {
    throw new Error(`${component}: scene.camera must be { position, target }, not a model camera, a 360 projection or a projectionMatrix`);
  }
  return { camera, clipPlanes: read(scene.clipPlanes) ?? [] };
}

export function ShotBox(props: { scene: Shot3D; children?: JSX.Element }) {
  return <View style={{ width: read(props.scene.width), height: read(props.scene.height) }}>{props.children}</View>;
}
