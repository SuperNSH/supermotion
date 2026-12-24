import { mount } from "nsh";
import {
  Composition,
  Mesh,
  Scene3D,
  dollyZoom,
  pixelSize,
  projectToScreen,
  sceneDesc,
  sceneTexture,
  stereoCameras,
  type Camera3D,
  type Dof3D,
  type Vec3,
} from "supermotion";

function assert(cond: boolean, message: string): void {
  if (!cond) throw new Error(message);
}

function near(a: number, b: number, eps = 1e-6): boolean {
  return Math.abs(a - b) <= eps;
}

function message(run: () => unknown): string {
  try {
    run();
  } catch (caught) {
    return (caught as Error).message;
  }
  return "no error";
}

const lens: Camera3D = { position: [0, 0, 4], target: [0, 0, 0], focalLength: 50, sensorWidth: 36 };
const fov = (2 * Math.atan(20.25 / 100) * 180) / Math.PI;

type Sent = { camera: { fov: number }; dof: { aperture: number } | null };
function sent(camera: Camera3D, dof?: Dof3D | null): Sent {
  return sceneTexture({ camera, dof }, 1920, 1080).scene as unknown as Sent;
}

assert(near(fov, 22.9, 0.01), `50 mm on 36 x 20.25 mm is ${fov}`);
assert(near(sent(lens).camera.fov, fov), `focalLength gives fov ${sent(lens).camera.fov}`);
assert(near(sent({ ...lens, sensorWidth: undefined }).camera.fov, fov), "sensorWidth defaults to 36");

const aperture = sent({ ...lens, fStop: 1.8 }, { focusDistance: 2, maxBlur: 0.02 }).dof!.aperture;
const thinLens = 0.05 ** 2 / (2 * 1.8 * (2 - 0.05) * 0.02025 * 0.02);
assert(near(aperture, thinLens), `fStop gives aperture ${aperture}, not ${thinLens}`);
assert(sent({ ...lens, fStop: 1.8 }, null).dof === null, "dof={null} stays off");

const expect = (run: () => unknown, text: string) => assert(message(run) === text, `"${message(run)}" is not "${text}"`);
expect(() => sent({ ...lens, fov: 40 }), "camera: give fov or focalLength, not both");
expect(() => sent({ ...lens, fStop: 1.8 }, { focusDistance: 2, aperture: 0.1 }), "dof: give aperture or camera.fStop, not both");
expect(() => sent({ ...lens, fStop: 1.8 }), "dof: camera.fStop needs dof.focusDistance");
expect(() => sent({ ...lens, fStop: 1.8 }, {}), "dof: camera.fStop needs dof.focusDistance");
expect(() => sent({ ...lens, fStop: 1.8 }, { focusDistance: 0.05 }), "dof: focusDistance must be farther than the focal length");
expect(() => sent({ position: [0, 0, 4], target: [0, 0, 0], fStop: 2 }), "camera: fStop needs focalLength");
expect(() => sent({ position: [0, 0, 4], target: [0, 0, 0], sensorWidth: 36 }), "camera: sensorWidth needs focalLength");
expect(() => sent({ ...lens, orthoHeight: 2 }), "camera: give orthoHeight or focalLength, not both");
expect(() => sceneDesc({ camera: lens }), "camera: focalLength needs the picture size; use sceneTexture, or give fov");
expect(() => pixelSize(lens, [0, 0, 0], 1, 1080), "pixelSize: a focalLength camera needs viewportWidth");

const point: Vec3 = [0.5, 0.25, 0];
const frame = { width: 320, height: 180 };
const byLens = projectToScreen(point, { camera: lens, ...frame });
const byFov = projectToScreen(point, { camera: { position: lens.position, target: lens.target, fov }, ...frame });
assert(near(byLens.x, byFov.x) && near(byLens.y, byFov.y), "projectToScreen uses the lens fov");
assert(near(pixelSize(lens, [0, 0, 0], 1, 180, 320), 180 / (2 * 4 * Math.tan((fov * Math.PI) / 360))), "pixelSize uses the lens fov");

for (const camera of [lens, { position: [0, 0, 4], target: [0, 0, 0], fov: 40 } as Camera3D]) {
  const moved = dollyZoom(camera, { distance: 9 });
  assert(near(moved.position[2], 9) && moved.target[2] === 0, "dollyZoom moves along the view");
  const before = projectToScreen(point, { camera, ...frame });
  const after = projectToScreen(point, { camera: moved, ...frame });
  assert(near(before.x, after.x) && near(before.y, after.y), "dollyZoom keeps the subject size");
}

const [left, right] = stereoCameras(lens, { separation: 0.2 });
assert(near(left.position[0], -0.1) && near(right.position[0], 0.1), "left is left of right");
assert(near(left.target[0], -0.1) && near(right.target[0], 0.1), "both eyes look the same way");
assert(left.focalLength === 50 && right.focalLength === 50, "the lens is kept");

const shot = (camera: Camera3D, dof?: Dof3D) => () => (
  <Scene3D width={320} height={180} camera={camera} dof={dof} antialias={1} environment="studio">
    <Mesh geometry="box" rotation={[0.4, 0.6, 0]} />
    <Mesh geometry="sphere" position={[1, 0, -3]} />
  </Scene3D>
);
const plain: Camera3D = { position: [0, 0, 4], target: [0, 0, 0], fov };

mount(() => (
  <>
    <Composition id="lens" width={320} height={180} fps={30} durationInFrames={2} component={shot(lens)} />
    <Composition id="fov" width={320} height={180} fps={30} durationInFrames={2} component={shot(plain)} />
    <Composition id="fstop" width={320} height={180} fps={30} durationInFrames={2} component={shot({ ...lens, fStop: 0.2 }, { focusDistance: 4 })} />
  </>
));
