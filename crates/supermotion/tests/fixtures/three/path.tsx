import { mount } from "nsh";
import { useCurrentFrame, Composition, Mesh, Scene3D, sceneDesc, sceneTexture, type Quality3D, type Camera3D } from "supermotion";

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
const traced: Quality3D = { mode: "path", samples: 4, bounces: 2 };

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

mount(() => (
  <>
    <Composition id="path" width={64} height={48} fps={30} durationInFrames={3} component={shot(traced, false)} />
    <Composition id="blurred" width={64} height={48} fps={30} durationInFrames={3} component={shot(traced, true)} />
    <Composition id="denoised" width={64} height={48} fps={30} durationInFrames={3} component={shot({ ...traced, denoise: true }, false)} />
    <Composition id="seeded" width={64} height={48} fps={30} durationInFrames={3} component={shot({ ...traced, seed: 1 }, false)} />
    <Composition id="raster" width={64} height={48} fps={30} durationInFrames={3} component={shot(undefined, false)} />
  </>
));
