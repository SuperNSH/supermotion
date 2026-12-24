import { mount } from "nsh";
import { Composition, Light, Mesh, Scene3D, surfaceMaterial, useCurrentFrame } from "supermotion";

const DISSOLVE = `
fn surface(input: CustomInput, s: Surface) -> Surface {
  var out = s;
  let cell = floor(input.uv * 12.0);
  let noise = fract(sin(dot(cell, vec2f(12.9898, 78.233))) * 43758.547);
  if noise < params.u.gone { out.alpha = 0.0; }
  out.emissive = vec3f(0.0, 0.4 * input.time, 0.0);
  return out;
}
`;

function Dissolve() {
  const frame = useCurrentFrame();
  return (
    <Scene3D width={96} height={96} camera={{ position: [0, 0, 4], target: [0, 0, 0], fov: 45 }} antialias={1}>
      <Light type="directional" intensity={2} position={[1, 2, 3]} />
      <Mesh geometry="sphere" material={() => surfaceMaterial(DISSOLVE, { time: frame() / 3, uniforms: { gone: frame() / 6 } })} />
    </Scene3D>
  );
}

mount(() => (
  <>
    <Composition id="dissolve" width={96} height={96} fps={30} durationInFrames={3} component={Dissolve} />
  </>
));
