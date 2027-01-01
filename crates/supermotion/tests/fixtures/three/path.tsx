import { mount } from "nsh";
import {
  AxesHelper3D,
  Composition,
  Edges3D,
  Emitter3D,
  GridHelper3D,
  LensFlare3D,
  Line3D,
  LineSegments3D,
  Mesh,
  Points3D,
  Scene3D,
  Sprite3D,
  sceneDesc,
  sceneTexture,
  shaderMaterial,
  useCurrentFrame,
  type Camera3D,
  type Quality3D,
} from "supermotion";

function assert(cond: boolean, message: string): void {
  if (!cond) throw new Error(message);
}

function message(run: () => unknown): string {
  try {
    run();
  } catch (caught) {
    return (caught as Error).message;
  }
  return "no error";
}

const camera: Camera3D = { position: [0, 1, 4], target: [0, 0, 0], fov: 40 };
const traced: Quality3D = { mode: "path", samples: 4, bounces: 2, denoise: false };

const sent = (quality: unknown): unknown => sceneTexture({ camera, quality: quality as Quality3D }, 64, 48).scene;
const expect = (quality: unknown, text: string) =>
  assert(message(() => sent(quality)) === text, `"${message(() => sent(quality))}" is not "${text}"`);
expect({ mode: "raster" }, 'Scene3D: quality mode must be "path", not "raster"');
expect({ mode: "path", samples: 0 }, "Scene3D: quality samples must be from 1 to 4096, not 0");
expect({ mode: "path", samples: 1.5 }, "Scene3D: quality samples must be from 1 to 4096, not 1.5");
expect({ mode: "path", bounces: 17 }, "Scene3D: quality bounces must be from 1 to 16, not 17");
expect({ mode: "path", seed: -1 }, "Scene3D: quality seed must be from 0 to 4294967295, not -1");
expect({ mode: "path", sample: 8 }, 'Scene3D: quality takes mode, samples, bounces, seed, denoise and caustics, not "sample"');
expect({ mode: "path", denoise: 1 }, "Scene3D: quality denoise must be true or false");
expect({ mode: "path", caustics: "on" }, "Scene3D: quality caustics must be true or false");
assert(!("quality" in sceneDesc({ camera })), "no quality, no field");
assert(!("quality" in sceneDesc({ camera, quality: null })), "quality={null} is off");

const shot = (quality: Quality3D | undefined, blur: boolean) => () => {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={64}
      height={48}
      camera={camera}
      antialias={1}
      background="#101820"
      environment="studio"
      quality={quality}
      motionBlur={blur ? { samples: 3, shutterAngle: 180 } : null}
    >
      <Mesh geometry="box" rotation={[20, frame() * 30, 0]} material={{ color: "#d04030", roughness: 0.6 }} />
    </Scene3D>
  );
};

const ramp = shaderMaterial("fn shade_custom(input: CustomInput) -> vec4f { return vec4f(input.uv.x, 0.0, 1.0, 1.0); }");
const face: Camera3D = { position: [0, 0, 2], target: [0, 0, 0], fov: 45 };
const inner = sceneTexture({ camera: face, toneMapping: "linear", objects: [{ kind: "mesh", geometry: "plane", args: [3, 3], material: ramp }] }, 32, 32);
const nested = () => {
  const frame = useCurrentFrame();
  return (
    <Scene3D width={64} height={48} camera={face} environment="none" toneMapping="linear" quality={traced}>
      <Mesh geometry="plane" args={[3, 3]} position={() => [frame() * 0.1, 0, 0]} material={{ map: inner, unlit: true }} />
    </Scene3D>
  );
};

const undrawn = (props: { name: string }) => (
  <Scene3D width={64} height={48} camera={camera} quality={traced}>
    {props.name === "Edges3D" ? <Edges3D geometry="box" /> : null}
    {props.name === "Emitter3D" ? <Emitter3D /> : null}
    {props.name === "GridHelper3D" ? <GridHelper3D /> : null}
    {props.name === "AxesHelper3D" ? <AxesHelper3D /> : null}
    {props.name === "LensFlare3D" ? <LensFlare3D light={[0, 0, 0]} camera={camera} width={64} height={48} /> : null}
    {props.name === "Line3D" ? <Line3D points={[[0, 0, 0], [1, 1, 0]]} /> : null}
    {props.name === "LineSegments3D" ? <LineSegments3D segments={[[[0, 0, 0], [1, 1, 0]]]} /> : null}
    {props.name === "Points3D" ? <Points3D positions={[[0, 0, 0]]} /> : null}
    {props.name === "Sprite3D" ? <Sprite3D /> : null}
  </Scene3D>
);

mount(() => (
  <>
    <Composition id="path" width={64} height={48} fps={30} durationInFrames={3} component={shot(traced, false)} />
    <Composition id="blurred" width={64} height={48} fps={30} durationInFrames={3} component={shot(traced, true)} />
    <Composition id="denoised" width={64} height={48} fps={30} durationInFrames={3} component={shot({ ...traced, denoise: true }, false)} />
    <Composition id="seeded" width={64} height={48} fps={30} durationInFrames={3} component={shot({ ...traced, seed: 1 }, false)} />
    <Composition id="raster" width={64} height={48} fps={30} durationInFrames={3} component={shot(undefined, false)} />
    <Composition id="nested" width={64} height={48} fps={30} durationInFrames={3} component={nested} />
    <Composition id="undrawn" width={64} height={48} fps={30} durationInFrames={1} component={undrawn} defaultProps={{ name: "Edges3D" }} />
  </>
));
