import { expect, open, test } from "nsh/test";
import {
  cameraPath3D,
  carry,
  faceRig,
  hitStop,
  shake3,
  type FaceRigOptions3D,
  type PortalDoor3D,
  type Vec3,
} from "../../../../tsx/index.tsx";

type Posted = { output?: unknown; objects: { kind: string; positions?: number[]; colors?: number[] }[]; clipPlanes?: number[][] };

const POSTS = ["supermotion:three-scene", "supermotion:three-scene-drop", "supermotion:wgsl-check", "supermotion:composition", "supermotion:kit"];
const CAMERA = { position: [0, 2, 10] as Vec3, target: [0, 2, 0] as Vec3 };

function opened() {
  const handlers = Object.fromEntries(POSTS.map((name) => [name, () => undefined]));
  return open("./helpers3d.tsx", { width: 640, height: 480, platform: "macos", host: { handlers } });
}

async function scenesOf(id: string, frame = 0): Promise<Posted[]> {
  const app = await opened();
  await app.host.send("supermotion:frame", frame);
  await app.host.send("supermotion:select", id);
  const latest = new Map<string, Posted>();
  for (const { name, data } of app.host.posts()) {
    const post = data as { id: string; scene?: string; scenes?: string[] };
    if (name === "supermotion:three-scene") latest.set(post.id, JSON.parse(post.scene ?? post.scenes![0]));
  }
  return [...latest.values()];
}

const outputs = (scenes: Posted[]) => scenes.map(({ output }) => (typeof output === "object" ? (output as { kind: string }).kind : (output ?? "color"))).sort();

async function failure(run: () => Promise<unknown>): Promise<string> {
  try {
    await run();
  } catch (error) {
    return (error as Error).message;
  }
  return "no error";
}

function thrown(run: () => unknown): string {
  try {
    run();
  } catch (error) {
    return (error as Error).message;
  }
  return "no error";
}

function near(found: readonly number[], wanted: readonly number[]): boolean {
  return found.length === wanted.length && found.every((value, index) => Math.abs(value - wanted[index]) < 1e-9);
}

test("each helper draws its scene once per picture it needs", async () => {
  expect(outputs(await scenesOf("group"))).toEqual(["color", "color", "matte", "matte"]);
  expect(outputs(await scenesOf("ink"))).toEqual(["color", "depth", "normal", "objectId"]);
  const region = await scenesOf("region");
  expect(region.map((scene) => scene.objects.length).sort()).toEqual([2, 2, 3, 3]);
});

test("a door shows the scene cut at its partner, and a second level adds the doors seen through it", async () => {
  const once = await scenesOf("portal");
  const cut = once.filter((scene) => (scene.clipPlanes?.length ?? 0) > 0);
  expect(cut.length > 0).toBe(true);
  expect(cut.every((scene) => scene.clipPlanes!.length === 1)).toBe(true);
  expect((await scenesOf("portal-deep")).length > once.length).toBe(true);
});

test("a trail runs from now back over its frames and fades to nothing", async () => {
  const [scene] = await scenesOf("trail", 5);
  const { positions, colors } = scene.objects[0];
  const xs = positions!.flat().filter((_, index) => index % 6 === 0);
  expect(near(xs, [5, 4.75, 4.5, 4.25, 4, 3.75, 3.5, 3.25, 3])).toBe(true);
  const alphas = colors!.flat().filter((_, index) => index % 8 === 3);
  expect([alphas[0], alphas[alphas.length - 1]]).toEqual([1, 0]);
});

test("each component refuses a wrong prop by name", async () => {
  for (const [id, wanted] of [
    ["no-look", "GroupLook3D: give look, rest or both"],
    ["bad-radius", "RegionLook3D: region.radius must be a number 0 or more, got -1"],
    ["bad-width", "Ink3D: width must be a number from 0 to 12, got 40"],
    ["bad-depth", "Portal3D: depth must be a whole number from 1 to 4, got 9"],
    ["bad-trail", "Trail3D: frames must be a number from 1 to 120, got 0"],
  ]) {
    expect((await failure(() => scenesOf(id))).includes(wanted), id).toBe(true);
  }
});

test("carry leaves a pose alone between doors that are one place, and cuts it in two", () => {
  const same: PortalDoor3D = { a: { at: [1, 0, 2], yaw: 30 }, b: { at: [1, 0, 2], yaw: 210 }, size: [2, 4] };
  const still = carry({ position: [4, 1, 5], rotation: [0, 15, 0] }, same);
  expect(near(still.there.position, [4, 1, 5])).toBe(true);
  expect(near([still.there.rotation[1] % 360], [15])).toBe(true);
  const door: PortalDoor3D = { a: { at: [0, 0, 0], yaw: 0 }, b: { at: [10, 0, 0], yaw: 90 }, size: [2, 4] };
  const { here, there } = carry({ position: [0.5, 0, 1] }, door);
  const shows = (plane: readonly number[], at: Vec3) => plane[0] * at[0] + plane[1] * at[1] + plane[2] * at[2] + plane[3] >= 0;
  expect(near(there.position, [9, 0, 0.5])).toBe(true);
  expect([shows(here.clipPlane, here.position), shows(there.clipPlane, there.position)]).toEqual([true, false]);
  const past = carry({ position: [0.5, 0, -1] }, door);
  expect([shows(past.here.clipPlane, past.here.position), shows(past.there.clipPlane, past.there.position)]).toEqual([false, true]);
});

test("hitStop holds each hit and then carries on from it", () => {
  const seen = Array.from({ length: 14 }, (_, frame) => hitStop(frame, [8, { frame: 3 }, 3], 2));
  expect(seen).toEqual([0, 1, 2, 3, 3, 3, 4, 5, 6, 7, 8, 8, 8, 9]);
});

test("shake3 moves nothing before a hit, fades over twenty frames and repeats itself", () => {
  const shake = shake3({ seed: 7, amp: 0.5, hits: [{ frame: 10, strength: 1 }] });
  const moved = (frame: number) => Math.hypot(...shake(frame, CAMERA).position.map((value, axis) => value - CAMERA.position[axis]));
  expect([moved(9), moved(30)]).toEqual([0, 0]);
  expect(moved(10) > 0.1 && moved(29) < 0.01 && moved(29) > 0).toBe(true);
  expect(shake(14, CAMERA)).toEqual(shake3({ seed: 7, amp: 0.5, hits: [{ frame: 10, strength: 1 }] })(14, CAMERA));
});

test("cameraPath3D passes through its keys and holds outside them", () => {
  const path = cameraPath3D([
    { frame: 0, position: [0, 0, 0], target: [0, 0, -1], fov: 30 },
    { frame: 10, position: [5, 0, 0], target: [0, 0, 0] },
    { frame: 30, position: [5, 5, 0], target: [1, 0, 0], fov: 50 },
  ]);
  expect([path(-4).position, path(10).position, path(99).position]).toEqual([[0, 0, 0], [5, 0, 0], [5, 5, 0]]);
  expect([path(0).fov, path(20).fov, path(30).fov]).toEqual([30, 40, 50]);
});

test("faceRig blinks, repeats for a seed, and turns the eyes to a point", () => {
  const face = (options: Partial<FaceRigOptions3D>) => {
    const { map } = faceRig({ part: "face", frame: 0, fps: 30, seed: 3, ...options }).face;
    return (map as { svg: string }).svg;
  };
  const lids = Array.from({ length: 300 }, (_, frame) => face({ frame }).includes('stroke-width="4.5"'));
  expect(lids.includes(true) && lids.includes(false)).toBe(true);
  expect(face({ frame: 141 })).toBe(face({ frame: 141 }));
  const pupil = (options: Partial<FaceRigOptions3D>) => Number(/<circle cx="([^"]+)"/.exec(face({ alive: false, ...options }))![1]);
  expect(pupil({ look: [1, 0] })).toBe(11.4);
  expect(pupil({ look: { from: [0, 0, 0], to: [3, 0, 3] } })).toBe(11.4);
  expect(pupil({ look: { from: [0, 0, 0], to: [0, 0, 5] } })).toBe(0);
});

test("the functions refuse wrong input by name", () => {
  expect(thrown(() => hitStop(NaN, [], 1))).toBe("hitStop: frame must be a finite number, got NaN");
  expect(thrown(() => shake3({ seed: 1.5, amp: 1 }))).toBe("shake3: seed must be a whole number, got 1.5");
  expect(thrown(() => cameraPath3D([]))).toBe("cameraPath3D: needs at least one key");
  expect(thrown(() => faceRig({ part: "face", frame: 0, fps: 30, look: [2, 0] }))).toBe("faceRig: look[0] must be a number from -1 to 1, got 2");
  const door: PortalDoor3D = { a: { at: [0, 0, 0], yaw: NaN }, b: { at: [1, 0, 0], yaw: 0 }, size: [1, 2] };
  expect(thrown(() => carry({ position: [0, 0, 0] }, door))).toBe("carry: door.a.yaw must be a finite number, got NaN");
});
