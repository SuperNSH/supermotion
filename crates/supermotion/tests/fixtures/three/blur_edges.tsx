import { mount, View } from "nsh";
import {
  Composition,
  GridHelper3D,
  Img,
  Light,
  Mesh,
  Ring3D,
  Scene3D,
  Sequence,
  Surface3D,
  Text3D,
  interpolate,
  useCurrentFrame,
  type Material3D,
  type PostFx3D,
  type Quality3D,
} from "supermotion";

const FRAMES = 6;
type Props = { blur?: boolean; seed?: number; floor?: boolean; path?: boolean; strength?: number };

function Shot(props: Props & { x?: (frame: number) => number; material?: (frame: number) => Material3D }) {
  const frame = useCurrentFrame();
  const seed = () => props.seed ?? (props.floor ? Math.floor(frame()) : frame());
  const post = (): PostFx3D => ({ grain: 0.3, grainSeed: seed() });
  const quality = (): Quality3D | null => (props.path ? { mode: "path", samples: 2, bounces: 1, seed: seed() } : null);
  return (
    <Scene3D
      width={64}
      height={48}
      camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 40 }}
      antialias={1}
      background="#101820"
      motionBlur={props.blur ? { samples: 4, shutterAngle: 360 } : null}
      post={post}
      quality={quality}
    >
      <Mesh
        geometry="box"
        position={[props.x?.(frame()) ?? 0, 0, 0]}
        rotation={[20, props.x === undefined ? frame() * 30 : 30, 0]}
        material={props.material?.(frame()) ?? { color: "#d04030", unlit: true }}
      />
    </Scene3D>
  );
}

const fade = (last: number, strength = 1) => (frame: number): Material3D => ({
  color: "#d04030",
  unlit: true,
  opacity: interpolate(frame, [0, last], [0, strength]),
});

function Counts(props: Props) {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={64}
      height={48}
      camera={{ position: [0, 1, 4], target: [0, 0, 0], fov: 40 }}
      antialias={1}
      shadows
      motionBlur={props.blur ? { samples: 4, shutterAngle: 360 } : null}
    >
      <Light type="spot" position={[1, 3, 2]} intensity={20} shadowRadius={0.2} shadowSamples={1 + frame()} />
      <GridHelper3D size={2} divisions={1 + frame()} />
      <Surface3D fn={(u, v) => [u - 0.5, 0.2, v - 0.5]} steps={1 + frame()} />
      <Ring3D segments={3 + frame()} position={[-1, 0, 0]} />
      <Text3D size={0.6} fontWeight={400 + frame() * 20}>A</Text3D>
    </Scene3D>
  );
}

const PLACES = [-0.5, -0.3, -0.1, 0.1, 0.3, 0.5].map((x) => ({ x }));
const DOT =
  "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

function Pictures() {
  const frame = useCurrentFrame();
  const missing = () => `data:image/png;base64,${btoa(String(frame()))}`;
  return (
    <View style={{ width: 64, height: 48, backgroundColor: "#101820" }}>
      <Img src={Number.isInteger(frame()) ? DOT : missing()} style={{ width: 8 + frame() * 8, height: 16 }} />
    </View>
  );
}

const stage = { width: 64, height: 48, fps: 30 };

mount(() => (
  <>
    <Composition id="counts" {...stage} durationInFrames={FRAMES} component={Counts} />
    <Composition id="seeds" {...stage} durationInFrames={FRAMES} component={Shot} />
    <Composition
      id="edges"
      {...stage}
      durationInFrames={FRAMES}
      component={(props: Props) => <Shot {...props} seed={1} x={(frame) => (frame < 0 || frame > FRAMES - 1 ? 1 : 0)} />}
    />
    <Composition
      id="fade"
      {...stage}
      durationInFrames={FRAMES}
      component={(props: Props) => <Shot {...props} seed={1} material={fade(FRAMES - 1)} />}
    />
    <Composition id="one" {...stage} durationInFrames={1} component={(props: Props) => <Shot {...props} seed={1} x={(frame) => frame} />} />
    <Composition
      id="clip"
      {...stage}
      durationInFrames={FRAMES}
      component={(props: Props) => (
        <Sequence from={2} durationInFrames={2}>
          <Shot {...props} seed={1} material={fade(1, props.strength)} />
        </Sequence>
      )}
    />
    <Composition
      id="clip-seeds"
      {...stage}
      durationInFrames={FRAMES}
      component={(props: Props) => (
        <Sequence from={2} durationInFrames={2}>
          <Shot {...props} floor />
        </Sequence>
      )}
    />
    <Composition
      id="lookup"
      {...stage}
      durationInFrames={FRAMES}
      component={(props: Props) => <Shot {...props} seed={1} x={(frame) => PLACES[frame].x} />}
    />
    <Composition id="pictures" {...stage} durationInFrames={FRAMES} component={Pictures} />
  </>
));
