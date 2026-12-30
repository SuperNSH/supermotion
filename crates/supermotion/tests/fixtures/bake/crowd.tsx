import { AbsoluteFill, Composition, Crowd3D, crowd, Light, Mesh, Scene3D, useCurrentFrame, type PosedInstance3D } from "supermotion";
import { mount, type JSX } from "nsh";

const MODEL = "slider.gltf";

function Picture(props: { children: JSX.Element }) {
  return (
    <AbsoluteFill style={{ backgroundColor: "#101018" }}>
      <Scene3D width={128} height={96} camera={{ position: [0, 5, 9], target: [0, 0, 0] }} antialias={2} environment="none">
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        {props.children}
      </Scene3D>
    </AbsoluteFill>
  );
}

function Street() {
  return (
    <Picture>
      <Crowd3D baked="street" cast={[MODEL]} scale={0.6} clips={{ walk: { clip: "Slide", stride: 1.5 }, scare: "Spin" }} />
    </Picture>
  );
}

const posed = (item: number, frame: number): PosedInstance3D => ({
  position: [(item % 4) * 1.6 - 2.4, item < 4 ? 0.8 : -0.8, item * 0.05],
  rotation: [0, item * 10, 0],
  scale: 0.8,
  animations: [{ clip: item % 2 === 0 ? "Slide" : "Spin", time: (frame + item) / 30 }],
  materialOverrides: item === 5 ? { "0": { color: "#38bdf8" } } : undefined,
  lookAt: item === 6 ? { Slider: [0, 2, 6] } : undefined,
});

function Copies() {
  const frame = useCurrentFrame();
  return (
    <Picture>
      <Mesh src={MODEL} instances={() => [0, 1, 2, 3, 4, 5, 6, 7].map((item) => posed(item, frame()))} />
    </Picture>
  );
}

function Singles() {
  const frame = useCurrentFrame();
  return (
    <Picture>
      {[0, 1, 2, 3, 4, 5, 6, 7].map((item) => {
        const { position, rotation, scale, materialOverrides } = posed(item, 0);
        return (
          <Mesh
            src={MODEL}
            position={position}
            rotation={rotation}
            scale={scale}
            materialOverrides={materialOverrides}
            animations={() => posed(item, frame()).animations ?? []}
            lookAt={item === 6 ? [{ node: "Slider", target: [0, 2, 6] }] : undefined}
          />
        );
      })}
    </Picture>
  );
}

const size = { width: 128, height: 96, fps: 30, durationInFrames: 60 };

mount(() => (
  <>
    <Composition
      id="street"
      {...size}
      component={Street}
      bakes={() => ({
        street: crowd({
          people: 12,
          area: [[-4, -3], [4, 3]],
          speed: 1.4,
          seed: 5,
          events: [{ frame: 10, at: [0, 0], react: "scare", seconds: 0.6, then: "away" }],
        }),
      })}
    />
    <Composition id="copies" {...size} component={Copies} />
    <Composition id="singles" {...size} component={Singles} />
  </>
));
