import { mount } from "nsh";
import { Composition, Mesh, Scene3D, sceneDesc, sceneTexture, type ObjectDesc3D, type Scene3DDesc, type Vec2, type Vec3 } from "supermotion";

const SIZE = 48;
const RED = { color: "#ff0000", unlit: true, doubleSided: true };
const SQUARE: Vec2[] = [[-0.8, -0.8], [0.8, -0.8], [0.8, 0.8], [-0.8, 0.8]];
const CORNERS: Vec3[] = [[-0.8, -0.8, 0], [0.8, -0.8, 0], [-0.8, 0.8, 0], [0.8, 0.8, 0]];

const OBJECTS: { [K in ObjectDesc3D["kind"]]: ObjectDesc3D } = {
  mesh: { kind: "mesh", geometry: "box", args: [1, 1, 1], material: RED },
  model: { kind: "model", src: "slider.gltf", material: RED },
  custom: { kind: "custom", positions: CORNERS, indices: [0, 1, 3, 0, 3, 2], material: RED },
  lathe: { kind: "lathe", points: [[0.2, -0.6], [0.7, 0], [0.3, 0.6]], material: RED },
  ring: { kind: "ring", innerRadius: 0, outerRadius: 1, material: RED },
  polygon: { kind: "polygon", points: SQUARE, material: RED },
  tube: { kind: "tube", path: [[-0.9, 0, 0], [0.9, 0, 0]], radius: 0.4, material: RED },
  extrude: { kind: "extrude", contours: [SQUARE], depth: 0.4, material: RED },
  surface: { kind: "surface", columns: 2, rows: 2, points: CORNERS, material: RED },
  water: { kind: "water", size: 1.8, rotation: [90, 0, 0], segments: 16, height: 0.05, wavelength: 0.8, seed: 2, time: 0.3, material: RED },
  volume: { kind: "volume", type: "fire", size: 3, density: 0.6 },
  line: { kind: "line", points: [[-0.9, 0, 0], [0.9, 0, 0]], width: 0.5, color: "#ff0000" },
  lineSegments: { kind: "lineSegments", segments: [[[-0.9, 0, 0], [0.9, 0, 0]]], width: 0.5, color: "#ff0000" },
  points: { kind: "points", positions: [[0, 0, 0]], size: 1.5, color: "#ff0000" },
  sprite: { kind: "sprite", size: [3, 0.6], rotation: 90, color: "#ff0000" },
  reflector: { kind: "reflector", width: 2, depth: 2, rotation: [90, 0, 0], reflectivity: 1, fresnel: 0 },
  edges: { kind: "edges", geometry: "plane", args: [0.4, 0.4], width: 0.5, color: "#ff0000" },
  text: { kind: "text", text: "M", size: 2, depth: 0.2, material: RED },
};

function Kind(props: { kind?: ObjectDesc3D["kind"]; normalized?: boolean }) {
  const object = OBJECTS[props.kind ?? "mesh"];
  const lamp: ObjectDesc3D = { kind: "mesh", geometry: "plane", args: [9, 9], position: [0, 0, 6], rotation: [0, 180, 0], material: RED };
  const desc: Scene3DDesc = {
    camera: { position: [0, 0, 4], target: [0, 0, 0], fov: 40 },
    background: "#000000",
    environment: "none",
    toneMapping: "linear",
    objects: object.kind === "reflector" ? [object, lamp] : [object],
  };
  const map = sceneTexture(props.normalized ? sceneDesc(desc) : desc, SIZE, SIZE);
  return (
    <Scene3D width={SIZE} height={SIZE} camera={{ position: [0, 0, 4], target: [0, 0, 0], orthoHeight: 2 }} background="#000000" environment="none" toneMapping="linear" antialias={1}>
      <Mesh geometry="plane" args={[2, 2]} material={{ unlit: true, map }} />
    </Scene3D>
  );
}

mount(() => <Composition id="kinds" width={SIZE} height={SIZE} fps={30} durationInFrames={1} component={Kind} />);
