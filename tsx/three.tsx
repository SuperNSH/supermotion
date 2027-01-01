import { Canvas, cleanup, computed, context, effect, Image, signal, Text, untracked, View, type CanvasRenderingContext2D, type JSX, type ViewStyle } from "nsh";

import { parseColor, type Rgba } from "./color-parse";
import { bakeFinder, type LiveBaker, useBake } from "./bake";
import type { Cut3D } from "./cut";
import type { Deform3D } from "./deform";
import { type BakedData, ConfigContext, FrameContext, isAudioPass, isLive, isPreview, rootFrame, send, wholeNumber, withSubframe } from "./host";
import { type LiveKit, useKit, useKitLive } from "./kit";
import { hashSeed, shownNumber } from "./math";
import { cageReader, cutJson, deformJson, noCage } from "./shape-json";

export type Vec2 = [number, number];
export type Vec3 = [number, number, number];
type Value<T> = T | (() => T);
export type Vec3Input = Value<Vec3>;
export type Scale3D = Value<number | Vec3>;
export type ColorInput3D = string | [number, number, number] | [number, number, number, number];
export type Blending3D = "normal" | "additive" | "multiply";

export type Geometry =
  | "box"
  | "sphere"
  | "torus"
  | "plane"
  | "cylinder"
  | "cone"
  | "frustum"
  | "circle"
  | "capsule"
  | "icosahedron"
  | "tetrahedron"
  | "octahedron"
  | "dodecahedron"
  | "torusKnot"
  | "roundedBox"
  | "chamferBox"
  | "ring"
  | "convex";

export type SvgEmbed3D = string | { scene: Scene3DDesc | string; width: number; height: number };

export type TextureWrap3D = "repeat" | "clamp" | "mirror";
export type TextureFilter3D = "linear" | "nearest";
export type AlphaMode3D = "auto" | "opaque" | "mask" | "blend";
export type ProceduralKind3D = "wood" | "marble" | "brick" | "concrete";
export type ProceduralOptions3D = {
  seed?: number;
  size?: number;
  colors?: [ColorInput3D, ColorInput3D];
  repeat?: Vec2;
  offset?: Vec2;
  rotation?: number;
  wrap?: TextureWrap3D;
  filter?: TextureFilter3D;
  color?: boolean;
  flipY?: boolean;
  anisotropy?: number;
  mipmaps?: boolean;
  maxAnisotropy?: number;
};

export type TextureSource3D =
  | string
  | {
      src: string;
      repeat?: Vec2;
      offset?: Vec2;
      rotation?: number;
      wrap?: TextureWrap3D;
      filter?: TextureFilter3D;
      color?: boolean;
      flipY?: boolean;
      anisotropy?: number;
      mipmaps?: boolean;
      maxAnisotropy?: number;
    }
  | {
      svg: string;
      width: number;
      height: number;
      embeds?: Record<string, SvgEmbed3D>;
      repeat?: Vec2;
      offset?: Vec2;
      rotation?: number;
      wrap?: TextureWrap3D;
      filter?: TextureFilter3D;
      color?: boolean;
      flipY?: boolean;
      anisotropy?: number;
      mipmaps?: boolean;
      maxAnisotropy?: number;
    }
  | {
      scene: Scene3DDesc | string;
      width: number;
      height: number;
      repeat?: Vec2;
      offset?: Vec2;
      rotation?: number;
      wrap?: TextureWrap3D;
      filter?: TextureFilter3D;
      color?: boolean;
      flipY?: boolean;
      anisotropy?: number;
      mipmaps?: boolean;
      maxAnisotropy?: number;
    }
  | {
      canvas: string;
      width: number;
      height: number;
      repeat?: Vec2;
      offset?: Vec2;
      rotation?: number;
      wrap?: TextureWrap3D;
      filter?: TextureFilter3D;
      color?: boolean;
      flipY?: boolean;
      anisotropy?: number;
      mipmaps?: boolean;
      maxAnisotropy?: number;
    }
  | ({ procedural: ProceduralKind3D } & ProceduralOptions3D);

export type ShaderUniformValue3D = number | Vec2 | Vec3 | [number, number, number, number] | string;

export type StencilFunc3D =
  | "never"
  | "less"
  | "equal"
  | "lessEqual"
  | "greater"
  | "notEqual"
  | "greaterEqual"
  | "always";

export type StencilOp3D =
  | "keep"
  | "zero"
  | "replace"
  | "incrementClamp"
  | "decrementClamp"
  | "invert"
  | "incrementWrap"
  | "decrementWrap";

export type StencilState3D = {
  func?: StencilFunc3D;
  ref?: number;
  readMask?: number;
  writeMask?: number;
  failOp?: StencilOp3D;
  zFailOp?: StencilOp3D;
  passOp?: StencilOp3D;
};

export type ShaderMaterial3D = {
  wgsl: string;
  vertexWgsl?: string;
  time?: number;
  uniforms?: Record<string, ShaderUniformValue3D> | ShaderUniformValue3D[];
  maps?: Record<string, TextureSource3D>;
  transparent?: boolean;
  surface?: boolean;
  defines?: Record<string, string | number | boolean>;
  includes?: Record<string, string>;
};

export type SurfaceMaterialOptions3D = {
  time?: number;
  uniforms?: Record<string, ShaderUniformValue3D> | ShaderUniformValue3D[];
  map?: TextureSource3D;
  maps?: Record<string, TextureSource3D>;
  defines?: Record<string, string | number | boolean>;
  includes?: Record<string, string>;
};

export type ShaderMaterialOptions3D = {
  vertexWgsl?: string;
  time?: number;
  uniforms?: Record<string, ShaderUniformValue3D> | ShaderUniformValue3D[];
  transparent?: boolean;
  blending?: Blending3D;
  doubleSided?: boolean;
  map?: TextureSource3D;
  maps?: Record<string, TextureSource3D>;
  clipPlane?: [number, number, number, number] | null;
  wireframe?: boolean;
  flatShading?: boolean;
  color?: string;
  opacity?: number;
  renderOrder?: number;
  depthWrite?: boolean;
  defines?: Record<string, string | number | boolean>;
  includes?: Record<string, string>;
};

export type Material3D = {
  color?: ColorInput3D;
  metalness?: number;
  roughness?: number;
  clearcoat?: number;
  clearcoatRoughness?: number;
  sheen?: number;
  sheenColor?: ColorInput3D;
  sheenRoughness?: number;
  toonSteps?: number;
  transmission?: number;
  ior?: number;
  thickness?: number;
  attenuationColor?: ColorInput3D;
  attenuationDistance?: number | "infinity";
  anisotropy?: number;
  anisotropyRotation?: number;
  iridescence?: number;
  iridescenceIor?: number;
  iridescenceThickness?: number;
  iridescenceThicknessMin?: number;
  specular?: number;
  specularColor?: ColorInput3D;
  dispersion?: number;
  emissive?: ColorInput3D;
  opacity?: number;
  alphaMode?: AlphaMode3D;
  alphaCutoff?: number;
  alphaTest?: number;
  wireframe?: boolean;
  flatShading?: boolean;
  doubleSided?: boolean;
  unlit?: boolean;
  blending?: Blending3D;
  soft?: number;
  depthWrite?: boolean;
  colorWrite?: boolean;
  polygonOffset?: boolean;
  polygonOffsetFactor?: number;
  polygonOffsetUnits?: number;
  dithering?: boolean;
  renderOrder?: number;
  stencil?: StencilState3D;
  map?: TextureSource3D;
  alphaMap?: TextureSource3D;
  lightMap?: TextureSource3D;
  lightMapIntensity?: number;
  gradientMap?: TextureSource3D;
  projection?: "triplanar";
  projectionScale?: number;
  matcap?: TextureSource3D;
  subsurface?: number;
  subsurfaceColor?: ColorInput3D;
  emissiveMap?: TextureSource3D;
  normalMap?: TextureSource3D;
  bumpMap?: TextureSource3D;
  bumpScale?: number;
  roughnessMap?: TextureSource3D;
  metalRoughMap?: TextureSource3D;
  aoMap?: TextureSource3D;
  clearcoatMap?: TextureSource3D;
  clearcoatRoughnessMap?: TextureSource3D;
  clearcoatNormalMap?: TextureSource3D;
  sheenColorMap?: TextureSource3D;
  sheenRoughnessMap?: TextureSource3D;
  iridescenceMap?: TextureSource3D;
  iridescenceThicknessMap?: TextureSource3D;
  anisotropyMap?: TextureSource3D;
  transmissionMap?: TextureSource3D;
  thicknessMap?: TextureSource3D;
  specularMap?: TextureSource3D;
  specularColorMap?: TextureSource3D;
  emissiveIntensity?: number;
  emissiveFromColor?: number;
  shadowCatcher?: number;
  clipPlane?: [number, number, number, number] | null;
  clipPlanes?: [number, number, number, number][];
  shader?: ShaderMaterial3D | null;
};

export type Instances3D = {
  matrices: number[][];
  colors?: ColorInput3D[];
  attributes?: Record<string, number[]>;
};

export type BakedInstances3D = {
  baked: { key: string; track: string; at: number };
  colors?: ColorInput3D[];
};

export type PosedInstance3D = {
  position?: Vec3;
  rotation?: Vec3;
  scale?: number | Vec3;
  animations?: AnimationLayer3D[];
  variant?: string | number;
  reach?: Reach3D[];
  lookAt?: LookAt3D[] | Record<string, Vec3>;
  hide?: string[];
  materialOverrides?: Record<string, Material3D>;
  objectId?: number;
};

type InstanceSource3D = Instances3D | BakedInstances3D | PosedInstance3D[];

export type Baked3D = { key: string; track: string; item: number; at: number; from?: Vec3 };

export type BakedPoints3D = { baked: { key: string; track: string; at: number } };

export type BakedIndices3D = { baked: { key: string; track: string } };

export type AnimationLayer3D = {
  clip: string | number;
  time: number;
  loop?: boolean;
  weight?: number;
  additive?: boolean;
  timeScale?: number;
};

type ModelPose3D = {
  animation?: string | number;
  animationTime?: number;
  animationLoop?: boolean;
  animations?: AnimationLayer3D[];
  nodeOverrides?: Record<string, number[]>;
};

export type ModelCamera3D = ModelPose3D & {
  src: string;
  camera?: string | number;
  near?: number;
  far?: number;
  position?: Vec3;
  rotation?: Vec3;
  scale?: number | Vec3;
};

export type LightDesc3D = {
  type: "directional" | "point" | "spot" | "ambient" | "hemisphere" | "rectArea";
  color?: ColorInput3D;
  groundColor?: ColorInput3D;
  intensity?: number;
  position?: Vec3;
  target?: Vec3;
  angle?: number;
  cone?: number;
  width?: number;
  height?: number;
  shadowMapSize?: number;
  shadowSoftness?: number;
  shadowStrength?: number;
  shadowRadius?: number;
  shadowSamples?: number;
  shadowBias?: number;
  shadowNormalBias?: number;
  shadowBlurSamples?: number;
  shadowBounds?: number;
  penumbra?: number;
  distance?: number;
  castShadow?: boolean;
  map?: TextureSource3D | "caustics";
  mapTime?: number;
  only?: string | string[];
  except?: string | string[];
};

export type SdfColorStop3D = [number, ColorInput3D];

export type SdfColorZone3D = {
  position: Vec3;
  radius: number;
  color: ColorInput3D;
  sharpness?: number;
};

export type SdfColor3D =
  | ColorInput3D
  | { type: "solid"; color: ColorInput3D }
  | { type: "linear"; from: Vec3; to: Vec3; stops: SdfColorStop3D[] }
  | { type: "radial"; center: Vec3; radius: number; stops: SdfColorStop3D[] }
  | { type: "polar"; center?: Vec2; angleOffset?: number; stops: SdfColorStop3D[] }
  | { type: "zones"; base: ColorInput3D; zones: SdfColorZone3D[] };

export type SdfNode3D =
  | { op: "sphere"; radius: number; color?: SdfColor3D }
  | { op: "box"; size: Vec3 | number; radius?: number; color?: SdfColor3D }
  | { op: "capsule"; from: Vec3; to: Vec3; radius: number; color?: SdfColor3D }
  | { op: "torus"; major: number; minor: number; color?: SdfColor3D }
  | { op: "cylinder"; radius: number; height: number; bevel?: number; color?: SdfColor3D }
  | { op: "ellipsoid"; radii: Vec3; color?: SdfColor3D }
  | {
      op: "extrudeSvg";
      path: string;
      depth: number;
      bevel?: number;
      dome?: number;
      scale?: number;
      normalize?: boolean;
      color?: SdfColor3D;
    }
  | {
      op: "extrudePolygon";
      points: Vec2[];
      holes?: Vec2[][];
      depth: number;
      bevel?: number;
      dome?: number;
      color?: SdfColor3D;
    }
  | {
      op: "transform";
      translate?: Vec3;
      rotate?: Vec3;
      scale?: number | Vec3;
      child: SdfNode3D;
      color?: SdfColor3D;
    }
  | { op: "twist"; axis: "x" | "y" | "z"; angle: number; child: SdfNode3D; color?: SdfColor3D }
  | { op: "round"; radius: number; child: SdfNode3D; color?: SdfColor3D }
  | { op: "union"; children: SdfNode3D[]; smooth?: number; colorBlend?: number; color?: SdfColor3D }
  | { op: "subtract"; base: SdfNode3D; cut: SdfNode3D; smooth?: number; color?: SdfColor3D }
  | { op: "intersect"; a: SdfNode3D; b: SdfNode3D; smooth?: number; colorBlend?: number; color?: SdfColor3D }
  | { op: "morph"; from: SdfNode3D; to: SdfNode3D; t: number; bulge?: number; colorBlend?: number; color?: SdfColor3D };

export type ObjectDesc3D = ShadowFlags3D & ModelPose3D & Shaped3D & {
  objectId?: number;
  lightGroup?: string | string[];
  kind:
    | "mesh"
    | "model"
    | "custom"
    | "lathe"
    | "ring"
    | "polygon"
    | "tube"
    | "extrude"
    | "sdf"
    | "surface"
    | "water"
    | "volume"
    | "line"
    | "lineSegments"
    | "points"
    | "sprite"
    | "reflector"
    | "edges"
    | "text"
    | "lightProbe";
  node?: SdfNode3D;
  resolution?: number;
  bounds?: [Vec3, Vec3];
  component?: string;
  geometry?: Geometry;
  args?: number[];
  src?: string;
  variant?: string | number;
  lights?: boolean | number;
  materialOverrides?: Record<string, Material3D>;
  morphWeights?: Record<string, number>;
  subdivide?: number;
  decals?: Decal3D[];
  fur?: Fur3D;
  points?: Vec2[] | Vec3[];
  path?: Vec3[];
  contours?: Vec2[][];
  positions?: Vec3[];
  indices?: number[];
  normals?: Vec3[];
  uvs?: Vec2[];
  colors?: ColorInput3D[];
  sizes?: number[];
  columns?: number;
  rows?: number;
  colorBy?: "height" | "none";
  segments?: number | [Vec3, Vec3][];
  phiStart?: number;
  phiLength?: number;
  innerRadius?: number;
  outerRadius?: number;
  radius?: number | number[];
  draw?: Draw3D;
  caps?: boolean;
  tubularSegments?: number;
  radialSegments?: number;
  closed?: boolean;
  dashSize?: number;
  gapSize?: number;
  dashScale?: number;
  dashOffset?: number;
  axisLock?: "none" | "y";
  sh?: readonly [number, number, number][];
  intensity?: number;
  depth?: number;
  bevelSize?: number;
  bevelSegments?: number;
  width?: number;
  color?: ColorInput3D;
  opacity?: number;
  sizeAttenuation?: boolean;
  blending?: Blending3D;
  soft?: number;
  depthTest?: boolean;
  center?: Vec2;
  map?: TextureSource3D;
  text?: string;
  size?: number | Vec2 | Vec3;
  type?: VolumeKind3D;
  glow?: number;
  light?: VolumeLight3D;
  density?: number;
  steps?: number;
  waves?: number;
  height?: number;
  wavelength?: number;
  direction?: number;
  foam?: number;
  seed?: number;
  time?: number;
  reflectivity?: number;
  fresnel?: number;
  roughness?: number;
  threshold?: number;
  lineHeight?: number;
  align?: TextAlign3D;
  fontData?: string;
  position?: Vec3;
  rotation?: Vec3 | number;
  scale?: number | Vec3;
  matrix?: number[];
  instances?: InstanceSource3D;
  material?: Material3D;
  shader?: ShaderMaterial3D | null;
  attributes?: Record<string, number[]>;
};

export type Quality3D = { mode: "path"; samples?: number; bounces?: number; seed?: number; denoise?: boolean; caustics?: boolean };

export type Scene3DDesc = {
  camera: Camera3D | ModelCamera3D;
  background?: ColorInput3D | "environment" | null;
  environment?: Environment3D;
  envIntensity?: number;
  envRotation?: number;
  backgroundRotation?: number;
  backgroundBlurriness?: number;
  shadows?: boolean;
  antialias?: 1 | 2 | 4;
  toneMapping?: ToneMapping3D;
  outputColorSpace?: OutputColorSpace3D;
  shadowMapType?: ShadowMapType3D;
  clipPlanes?: [number, number, number, number][];
  output?: Output3D;
  quality?: Quality3D | null;
  exposure?: number;
  fog?: Fog3D | null;
  bloom?: Bloom3D | null;
  ssao?: Ssao3D | boolean | null;
  dof?: Dof3D | null;
  godRays?: GodRays3D | null;
  lens?: Lens3D | null;
  post?: PostFx3D | null;
  motionBlur?: MotionBlur3D | null;
  lights?: LightDesc3D[];
  objects?: ObjectDesc3D[];
};

export type Camera3D = {
  position: Vec3;
  target: Vec3;
  up?: Vec3;
  fov?: number;
  focalLength?: number;
  sensorWidth?: number;
  fStop?: number;
  orthoHeight?: number;
  near?: number;
  far?: number;
  projection?: "equirect";
  lensShift?: Vec2;
  projectionMatrix?: number[];
};

export type Sky3D = { sunElevation: number; sunAzimuth: number; turbidity?: number };

export type Panel3D = { direction: Vec3; width: number; height: number; color?: ColorInput3D; intensity?: number };

type BaseEnvironment3D = "studio" | "sunset" | "night" | "none" | { src: string } | { sky: Sky3D };

export type Environment3D = BaseEnvironment3D | { base?: BaseEnvironment3D; panels: Panel3D[] };

export type ToneMapping3D = "aces" | "neutral" | "agx" | "linear" | "reinhard" | "cineon";
export type OutputColorSpace3D = "srgb" | "display-p3" | "rec2020";
export type ShadowMapType3D = "basic" | "pcf" | "pcfSoft" | "vsm" | "pcss";

export type Output3D =
  | "color"
  | "normal"
  | "objectId"
  | { kind: "depth"; near: number; far: number }
  | { kind: "matte"; ids: number[] };

export type Fog3D =
  | { type: "linear"; near: number; far: number; color?: ColorInput3D }
  | { type: "exp2"; density: number; color?: ColorInput3D }
  | { type: "height"; density: number; baseY?: number; falloff?: number; color?: ColorInput3D };

export type Bloom3D = { threshold?: number; intensity?: number; radius?: number };

export type Ssao3D = { radius?: number; intensity?: number; bias?: number };
export type Dof3D = {
  focusDistance?: number;
  aperture?: number;
  maxBlur?: number;
  blades?: number;
  bladeRotation?: number;
  squeeze?: number;
  samples?: number;
};
export type Lens3D = { type: "radial"; k1?: number; k2?: number } | { type: "panini"; amount: number };
export type GodRays3D = { position: Vec3; intensity?: number; decay?: number; samples?: number };
export type MotionBlur3D = { samples?: number; shutterAngle?: number };
export type PostFx3D = {
  vignette?: number;
  chromaticAberration?: number;
  saturation?: number;
  contrast?: number;
  grain?: number;
  grainSeed?: number;
  lut?: string | null;
  lutIntensity?: number;
  halation?: number;
  halationThreshold?: number;
  aa?: "none" | "fxaa" | "smaa";
  sharpen?: number;
  outline?: { thickness?: number; color?: ColorInput3D; threshold?: number };
  halftone?: { scale?: number; angle?: number; dotSize?: number };
  glitch?: { amount?: number; seed?: number };
  tiltShift?: { focus?: number; range?: number; blur?: number };
  anamorphicFlare?: { threshold?: number; intensity?: number; length?: number; color?: ColorInput3D };
  ssr?: { strength?: number; maxDistance?: number };
  gtao?: boolean;
};

export type Post3D = PostFx3D;

export type ShadowFlags3D = { castShadow?: boolean; receiveShadow?: boolean };

export type Reactive3D<T> = { [K in keyof T]: Value<T[K]> };

type Transform3D = {
  position?: Vec3;
  rotation?: Vec3;
  scale?: number | Vec3;
  objectId?: number;
  lightGroup?: string | string[];
};
type Bent3D = { deform?: Deform3D | null };
type Shaped3D = Bent3D & { cut?: Cut3D | null };
type Solid3D = ShadowFlags3D & Transform3D & { instances?: InstanceSource3D; material?: Material3D };

type SceneValues = {
  width: number;
  height: number;
  camera: Camera3D | ModelCamera3D;
  background?: ColorInput3D | "environment" | null;
  environment?: Environment3D;
  envIntensity?: number;
  envRotation?: number;
  backgroundRotation?: number;
  backgroundBlurriness?: number;
  shadows?: boolean;
  antialias?: 1 | 2 | 4;
  toneMapping?: ToneMapping3D;
  outputColorSpace?: OutputColorSpace3D;
  shadowMapType?: ShadowMapType3D;
  clipPlanes?: [number, number, number, number][];
  output?: Output3D;
  outputs?: Record<string, Output3D>;
  quality?: Quality3D | null;
  exposure?: number;
  fog?: Fog3D | null;
  bloom?: Bloom3D | null;
  ssao?: Ssao3D | boolean | null;
  dof?: Dof3D | null;
  godRays?: GodRays3D | null;
  lens?: Lens3D | null;
  post?: PostFx3D | null;
  motionBlur?: MotionBlur3D | null;
};

export type Scene3DProps = Reactive3D<SceneValues> & { children?: JSX.Element };

export type SceneOutputProps = { of: Value<string>; style?: Value<ViewStyle> };

export type Decal3D = { map: TextureSource3D; position?: Vec3; rotation?: Vec3; size: Vec3 };

export type Fur3D = { length: number; density?: number; shells?: number; seed?: number };

export type Watch3D = {
  name: string;
  node?: string;
  visible?: number;
  inside?: number;
  size?: number;
  light?: number;
  frames?: [number, number] | [number, number][];
};

type Watched3D = { watch?: string | Watch3D };

type MeshValues = Solid3D &
  Shaped3D &
  ModelPose3D &
  Watched3D & {
    decals?: Decal3D[];
    fur?: Fur3D;
    geometry?: Geometry;
    args?: number[];
    src?: string;
    variant?: string | number;
    lights?: boolean | number;
    materialOverrides?: Record<string, Material3D>;
    colors?: ColorInput3D[];
    morphWeights?: Record<string, number>;
    subdivide?: number;
    baked?: Baked3D | null;
    nodes?: BakedNodes3D;
    reach?: Reach3D[];
    lookAt?: LookAt3D[];
    floor?: number;
    hide?: string[];
    only?: string[];
    poseStep?: number;
  };

export type MeshProps = Reactive3D<MeshValues> & { children?: JSX.Element };

export type BakedNodes3D = { baked: string; at?: number; rig?: string };

export type Reach3D = { end: string; target: Vec3; pole?: Vec3; weight?: number; chain?: number };

export type LookAt3D = { node: string; target: Vec3; weight?: number };

export type Lathe3DProps = Reactive3D<
  Solid3D & Shaped3D & { points: Vec2[]; segments?: number; phiStart?: number; phiLength?: number; colors?: ColorInput3D[] }
>;

export type Ring3DProps = Reactive3D<Solid3D & { innerRadius?: number; outerRadius?: number; segments?: number }>;

export type Polygon3DProps = Reactive3D<Solid3D & { points: Vec2[] }>;

export type Draw3D = number | [number, number];

export type Tube3DProps = Reactive3D<
  Solid3D & {
    path: Vec3[];
    radius: number | number[];
    draw?: Draw3D;
    caps?: boolean;
    tubularSegments?: number;
    radialSegments?: number;
    closed?: boolean;
  }
>;

export type Extrude3DProps = Reactive3D<
  Solid3D & Shaped3D & { contours: Vec2[][]; depth: number; bevelSize?: number; bevelSegments?: number }
>;

export type Sdf3DProps = Reactive3D<
  Solid3D & { node: SdfNode3D; resolution?: number; bounds?: [Vec3, Vec3] }
>;

export type CustomMesh3DProps = Reactive3D<
  Solid3D & Shaped3D & {
    positions: Vec3[] | BakedPoints3D | null;
    indices?: number[] | BakedIndices3D | null;
    normals?: Vec3[];
    uvs?: Vec2[];
    colors?: ColorInput3D[];
  }
>;

type NodeGroup3D = { node?: string; nodeScale?: "keep" | "ignore" };

type GroupValues = Transform3D & Bent3D & Watched3D & NodeGroup3D;

export type GroupProps = Reactive3D<GroupValues> & { children?: JSX.Element };

export type LightProps = Reactive3D<{
  type: "directional" | "point" | "spot" | "ambient" | "hemisphere" | "rectArea";
  color?: ColorInput3D;
  groundColor?: ColorInput3D;
  intensity?: number;
  position?: Vec3;
  target?: Vec3;
  angle?: number;
  cone?: number;
  width?: number;
  height?: number;
  shadowMapSize?: number;
  shadowSoftness?: number;
  shadowStrength?: number;
  shadowRadius?: number;
  shadowSamples?: number;
  shadowBias?: number;
  shadowNormalBias?: number;
  shadowBlurSamples?: number;
  shadowBounds?: number;
  penumbra?: number;
  distance?: number;
  castShadow?: boolean;
  map?: TextureSource3D | "caustics";
  mapTime?: number;
  only?: string | string[];
  except?: string | string[];
}>;

type SurfaceValues = ShadowFlags3D &
  Transform3D & {
    u?: [number, number];
    v?: [number, number];
    steps?: number;
    colorBy?: "height" | "none";
    material?: Material3D;
  };

export type Surface3DProps = Reactive3D<SurfaceValues> & { fn: (u: number, v: number) => Vec3 };

type WaterValues = {
  size?: number | Vec2;
  segments?: number;
  waves?: number;
  height?: number;
  wavelength?: number;
  direction?: number;
  foam?: number;
  seed?: number;
  time?: number;
};

export type Fluid3DProps = Reactive3D<Solid3D & { of: string; at?: number }> & { baked: string };

export type Water3DProps = Reactive3D<Solid3D & WaterValues>;

export type VolumeKind3D = "cloud" | "smoke" | "fire";

export type VolumeLight3D =
  | boolean
  | number
  | { intensity?: number; castShadow?: boolean; only?: string | string[]; except?: string | string[] };

type VolumeValues = {
  size?: number | Vec3;
  density?: number;
  seed?: number;
  time?: number;
  steps?: number;
  color?: ColorInput3D;
  colors?: ColorInput3D[];
  glow?: number;
  light?: VolumeLight3D;
};

export type Volume3DProps = Reactive3D<VolumeValues & { kind: VolumeKind3D; position?: Vec3; rotation?: Vec3; scale?: number | Vec3 }>;

export type Line3DProps = Reactive3D<
  Transform3D & {
    points: Vec3[];
    width?: number;
    color?: ColorInput3D;
    draw?: Draw3D;
    closed?: boolean;
    dashSize?: number;
    gapSize?: number;
    dashScale?: number;
    dashOffset?: number;
    colors?: ColorInput3D[];
  }
>;

export type LineSegments3DProps = Reactive3D<
  Transform3D & {
    segments: [Vec3, Vec3][];
    width?: number;
    color?: ColorInput3D;
    dashSize?: number;
    gapSize?: number;
    dashScale?: number;
    dashOffset?: number;
    colors?: ColorInput3D[];
  }
>;

export type LightProbe3DProps = Reactive3D<{
  sh: readonly [number, number, number][];
  intensity?: number;
  objectId?: number;
}>;

export type ContactShadows3DProps = Reactive3D<{
  position?: Vec3;
  size?: number | Vec2;
  height?: number;
  blur?: number;
  opacity?: number;
  color?: ColorInput3D;
}>;

export type GridHelper3DProps = Reactive3D<
  Transform3D & { size?: number; divisions?: number; colorCenter?: ColorInput3D; colorGrid?: ColorInput3D; lineWidth?: number }
>;

export type AxesHelper3DProps = Reactive3D<Transform3D & { size?: number; lineWidth?: number }>;

export type Points3DProps = Reactive3D<
  Transform3D & {
    positions: Vec3[] | BakedPoints3D | null;
    colors?: ColorInput3D[];
    sizes?: number[];
    size?: number;
    color?: ColorInput3D;
    opacity?: number;
    sizeAttenuation?: boolean;
    blending?: Blending3D;
    soft?: number;
    map?: TextureSource3D;
    shader?: string | ShaderMaterial3D;
    attributes?: Record<string, number[]>;
    uniforms?: Record<string, ShaderUniformValue3D> | ShaderUniformValue3D[];
    time?: number;
    maps?: Record<string, TextureSource3D>;
  }
>;

type EmitterValues = Transform3D & {
  rate?: number;
  burst?: number;
  duration?: number;
  life?: number;
  time?: number;
  direction?: Vec3;
  spread?: number;
  speed?: number | Vec2;
  gravity?: number | Vec3;
  drag?: number;
  turbulence?: { scale: number; strength: number };
  toward?: { position: Vec3; strength: number };
  floor?: { y?: number; bounce?: number; friction?: number };
  size?: number | Vec2;
  opacity?: number | Vec2;
  colors?: ColorInput3D[];
  colorOverLife?: ColorInput3D[];
  shape?: "disc" | "streak";
  map?: TextureSource3D;
  blending?: Blending3D;
  soft?: number;
  seed?: number;
};

export type Emitter3DProps = Reactive3D<EmitterValues> & { origin?: Vec3 | ((frame: number) => Vec3) };

export type Sprite3DProps = Reactive3D<{
  position?: Vec3;
  size?: number | Vec2;
  center?: Vec2;
  rotation?: number;
  color?: ColorInput3D;
  opacity?: number;
  sizeAttenuation?: boolean;
  blending?: Blending3D;
  soft?: number;
  depthTest?: boolean;
  axisLock?: "none" | "y";
  map?: TextureSource3D;
  scale?: number | Vec3;
  objectId?: number;
  lightGroup?: string | string[];
}>;

export type Reflector3DProps = Reactive3D<
  Transform3D & {
    width?: number;
    depth?: number;
    color?: ColorInput3D;
    reflectivity?: number;
    fresnel?: number;
    roughness?: number;
  }
>;

export type Edges3DProps = Reactive3D<
  Transform3D & {
    geometry?: Geometry;
    args?: number[];
    src?: string;
    threshold?: number;
    color?: ColorInput3D;
    width?: number;
    opacity?: number;
  }
>;

export type TextAlign3D = "left" | "center" | "right";

export type Letter3D = { index: number; count: number; line: number; char: string };

export type LetterPose3D = { position?: Vec3; rotation?: Vec3; scale?: number | Vec3 };

type TextValues = ShadowFlags3D &
  Shaped3D &
  Transform3D & {
    children?: string;
    size?: number;
    depth?: number;
    bevelSize?: number;
    bevelSegments?: number;
    lineHeight?: number;
    font?: string;
    fontFamily?: string;
    fontWeight?: number;
    fontPath?: string;
    fontSrc?: string;
    fontData?: string;
    align?: TextAlign3D;
    material?: Material3D;
    path?: Vec3[];
    pathOffset?: number;
  };

export type Text3DProps = Reactive3D<TextValues> & { letter?: (letter: Letter3D) => LetterPose3D };

export type ScreenPoint = { x: number; y: number; depth: number };

type Matrix = number[];
type Inherited = { objectId: number; lightGroup: string | null };
type Emit = (parent: Matrix, lights: string[], objects: string[], inherited: Inherited, watching?: string) => void;
type Collector = { add: (emit: Emit) => () => void; bump: () => void };
type TextOutline = { outline: string; count: number };
type TextGlyphs = { glyphs: { index: number; x: number; y: number; outline: string }[] };
type Piece = { fields: string; matrix: Matrix };
type Pose = Required<Omit<LetterPose3D, "scale">> & { scale: Vec3 };

type SceneSize = { width: number; height: number };
type SceneOutputs = {
  known: () => string[];
  picture: (of: () => string, style: () => ViewStyle) => JSX.Element;
  size: () => SceneSize;
};

const Scene3DContext = context<Collector | null>(null);
const SceneOutputsContext = context<SceneOutputs | null>(null);
let nextSceneSlot = 0;

const IDENTITY: Matrix = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const UNGROUPED: Inherited = { objectId: 0, lightGroup: null };
const GEOMETRIES: readonly Geometry[] = [
  "box",
  "sphere",
  "torus",
  "plane",
  "cylinder",
  "cone",
  "frustum",
  "circle",
  "capsule",
  "icosahedron",
  "tetrahedron",
  "octahedron",
  "dodecahedron",
  "torusKnot",
  "roundedBox",
  "chamferBox",
  "ring",
  "convex",
];
const ENVIRONMENTS: readonly Environment3D[] = ["studio", "sunset", "night", "none"];
const ALIGNS: readonly TextAlign3D[] = ["left", "center", "right"];
const LIGHT_TYPES: readonly LightProps["type"][] = ["directional", "point", "spot", "ambient", "hemisphere", "rectArea"];

function read<T>(value: Value<T>): T {
  return typeof value === "function" ? (value as () => T)() : value;
}

function unwrapChild(child: unknown): unknown {
  return typeof child === "function" ? (child as () => unknown)() : child;
}

let sampledFrame: number | null = null;

function recordCanvasEntry(map: Map<string, CanvasTextureEntry>, entry: CanvasTextureEntry): void {
  const existing = map.get(entry.name);
  if (
    existing !== undefined &&
    (existing.draw !== entry.draw || existing.width !== entry.width || existing.height !== entry.height)
  ) {
    throw new Error(`canvasTexture: duplicate canvasTexture name "${entry.name}" with different draw or size`);
  }
  map.set(entry.name, entry);
}

function reactive<T>(build: () => T): () => T {
  let builtAt = Number.NaN;
  const result = computed(() => {
    builtAt = untracked(rootFrame.frame);
    const prev = activeCanvasCollector;
    const local = new Map<string, CanvasTextureEntry>();
    activeCanvasCollector = local;
    try {
      return { value: build(), canvases: local };
    } catch (error) {
      return { error, canvases: local };
    } finally {
      activeCanvasCollector = prev;
    }
  });
  return () => {
    // why: an nsh memo that follows the clock holds the whole frame's value, and a shutter sub-frame needs its own.
    if (builtAt === sampledFrame) return build();
    const held = result();
    if (activeCanvasCollector !== null) {
      for (const entry of held.canvases.values()) recordCanvasEntry(activeCanvasCollector, entry);
    }
    if ("error" in held) throw held.error;
    return held.value;
  };
}

function current<T extends object>(props: Reactive3D<T>): T {
  // why: conditional spreads add and remove keys reactively, so a snapshot of Object.keys drops later props.
  return new Proxy({} as T, { get: (_, key) => read(props[key as keyof T]) });
}

function finite(component: string, prop: string, value: number): number {
  if (!Number.isFinite(value)) throw new Error(`${component}: ${prop} must be a finite number, got ${shownNumber(value)}`);
  return value;
}

function integer(component: string, prop: string, value: number): number {
  const whole = wholeNumber(value);
  if (!Number.isInteger(whole)) throw new Error(`${component}: ${prop} must be a whole number of pixels, got ${value}`);
  return whole;
}

function furJson(component: string, fur: Fur3D): Fur3D {
  for (const [name, value] of Object.entries(fur ?? {})) {
    if (typeof value === "number") finite(component, `fur ${name}`, value);
  }
  return fur;
}

function shadowSampleCount(component: string, samples: number): number {
  const value = wholeNumber(samples);
  if (!(Number.isInteger(value) && value >= 0 && value <= 16)) {
    throw new Error(`${component}: shadowSamples must be a whole number from 0 to 16, got ${value}`);
  }
  return value;
}

function boolean(component: string, prop: string, value: unknown): boolean {
  if (typeof value !== "boolean") throw new Error(`${component}: ${prop} must be true or false, got ${String(value)}`);
  return value;
}

function positive(component: string, prop: string, value: number): number {
  if (!(Number.isFinite(value) && value > 0)) {
    throw new Error(`${component}: ${prop} must be a finite number above 0, got ${value}`);
  }
  return value;
}

function softDistance(component: string, prop: string, value: number): number {
  if (!(Number.isFinite(value) && value >= 0)) {
    throw new Error(`${component}: ${prop} must be a finite number 0 or above, not ${value}`);
  }
  return value;
}

function unit(component: string, prop: string, value: number): number {
  if (!(Number.isFinite(value) && value >= 0 && value <= 1)) {
    throw new Error(`${component}: ${prop} must be from 0 to 1, got ${value}`);
  }
  return value;
}

function vec2(component: string, prop: string, value: unknown): Vec2 {
  if (!Array.isArray(value) || value.length !== 2) {
    throw new Error(`${component}: ${prop} must be [x, y], got ${JSON.stringify(value)}`);
  }
  return [finite(component, prop, value[0]), finite(component, prop, value[1])];
}

function vec3(component: string, prop: string, value: unknown): Vec3 {
  if (!Array.isArray(value) || value.length !== 3) {
    throw new Error(`${component}: ${prop} must be [x, y, z], got ${JSON.stringify(value)}`);
  }
  return [finite(component, prop, value[0]), finite(component, prop, value[1]), finite(component, prop, value[2])];
}

function scale3(component: string, value: number | Vec3 | undefined): Vec3 {
  if (value === undefined) return [1, 1, 1];
  if (typeof value === "number") {
    const uniform = finite(component, "scale", value);
    return [uniform, uniform, uniform];
  }
  return vec3(component, "scale", value);
}

function multiply(a: Matrix, b: Matrix): Matrix {
  if (a === IDENTITY) return b;
  if (b === IDENTITY) return a;
  const a0 = a[0], a1 = a[1], a2 = a[2], a3 = a[3];
  const a4 = a[4], a5 = a[5], a6 = a[6], a7 = a[7];
  const a8 = a[8], a9 = a[9], a10 = a[10], a11 = a[11];
  const a12 = a[12], a13 = a[13], a14 = a[14], a15 = a[15];
  const b0 = b[0], b1 = b[1], b2 = b[2], b3 = b[3];
  const b4 = b[4], b5 = b[5], b6 = b[6], b7 = b[7];
  const b8 = b[8], b9 = b[9], b10 = b[10], b11 = b[11];
  const b12 = b[12], b13 = b[13], b14 = b[14], b15 = b[15];
  return [
    a0 * b0 + a4 * b1 + a8 * b2 + a12 * b3,
    a1 * b0 + a5 * b1 + a9 * b2 + a13 * b3,
    a2 * b0 + a6 * b1 + a10 * b2 + a14 * b3,
    a3 * b0 + a7 * b1 + a11 * b2 + a15 * b3,
    a0 * b4 + a4 * b5 + a8 * b6 + a12 * b7,
    a1 * b4 + a5 * b5 + a9 * b6 + a13 * b7,
    a2 * b4 + a6 * b5 + a10 * b6 + a14 * b7,
    a3 * b4 + a7 * b5 + a11 * b6 + a15 * b7,
    a0 * b8 + a4 * b9 + a8 * b10 + a12 * b11,
    a1 * b8 + a5 * b9 + a9 * b10 + a13 * b11,
    a2 * b8 + a6 * b9 + a10 * b10 + a14 * b11,
    a3 * b8 + a7 * b9 + a11 * b10 + a15 * b11,
    a0 * b12 + a4 * b13 + a8 * b14 + a12 * b15,
    a1 * b12 + a5 * b13 + a9 * b14 + a13 * b15,
    a2 * b12 + a6 * b13 + a10 * b14 + a14 * b15,
    a3 * b12 + a7 * b13 + a11 * b14 + a15 * b15,
  ];
}

function transform(position: Vec3, rotation: Vec3, scale: Vec3): Matrix {
  const rxDeg = rotation[0];
  const ryDeg = rotation[1];
  const rzDeg = rotation[2];
  const sx0 = scale[0];
  const sy0 = scale[1];
  const sz0 = scale[2];
  if (rxDeg === 0 && ryDeg === 0 && rzDeg === 0) {
    if (sx0 === 1 && sy0 === 1 && sz0 === 1 && position[0] === 0 && position[1] === 0 && position[2] === 0) {
      return IDENTITY;
    }
    return [sx0, 0, 0, 0, 0, sy0, 0, 0, 0, 0, sz0, 0, position[0], position[1], position[2], 1];
  }
  const rx = (rxDeg * Math.PI) / 180;
  const ry = (ryDeg * Math.PI) / 180;
  const rz = (rzDeg * Math.PI) / 180;
  const cx = Math.cos(rx);
  const sx = Math.sin(rx);
  const cy = Math.cos(ry);
  const sy = Math.sin(ry);
  const cz = Math.cos(rz);
  const sz = Math.sin(rz);
  return [
    (cy * cz + sy * sx * sz) * sx0,
    cx * sz * sx0,
    (-sy * cz + cy * sx * sz) * sx0,
    0,
    (-cy * sz + sy * sx * cz) * sy0,
    cx * cz * sy0,
    (sy * sz + cy * sx * cz) * sy0,
    0,
    sy * cx * sz0,
    -sx * sz0,
    cy * cx * sz0,
    0,
    position[0],
    position[1],
    position[2],
    1,
  ];
}

function jsonNum(n: number): string {
  return Number.isFinite(n) ? String(n) : "null";
}

function formatMatrix(m: Matrix): string {
  return `[${jsonNum(m[0])},${jsonNum(m[1])},${jsonNum(m[2])},${jsonNum(m[3])},${jsonNum(m[4])},${jsonNum(m[5])},${jsonNum(m[6])},${jsonNum(m[7])},${jsonNum(m[8])},${jsonNum(m[9])},${jsonNum(m[10])},${jsonNum(m[11])},${jsonNum(m[12])},${jsonNum(m[13])},${jsonNum(m[14])},${jsonNum(m[15])}]`;
}

function formatVec3(v: Vec3): string {
  return `[${jsonNum(v[0])},${jsonNum(v[1])},${jsonNum(v[2])}]`;
}

function localMatrix(component: string, values: Transform3D): Matrix {
  const position: Vec3 = values.position === undefined ? [0, 0, 0] : vec3(component, "position", values.position);
  const rotation: Vec3 = values.rotation === undefined ? [0, 0, 0] : vec3(component, "rotation", values.rotation);
  return transform(position, rotation, scale3(component, values.scale));
}

function transformPoint(matrix: Matrix, point: Vec3): Vec3 {
  return [
    matrix[0] * point[0] + matrix[4] * point[1] + matrix[8] * point[2] + matrix[12],
    matrix[1] * point[0] + matrix[5] * point[1] + matrix[9] * point[2] + matrix[13],
    matrix[2] * point[0] + matrix[6] * point[1] + matrix[10] * point[2] + matrix[14],
  ];
}

function colorJson(component: string, text: string): number[] {
  const [r, g, b, a]: Rgba = parseColor(text, component);
  return [r / 255, g / 255, b / 255, a];
}

function colorInputJson(component: string, value: ColorInput3D): number[] {
  if (typeof value === "string") return colorJson(component, value);
  if (Array.isArray(value) && (value.length === 3 || value.length === 4)) {
    const r = finite(component, "color", value[0]);
    const g = finite(component, "color", value[1]);
    const b = finite(component, "color", value[2]);
    const a = value.length === 4 ? finite(component, "color", value[3]) : 1;
    return [r, g, b, a];
  }
  throw new Error(`${component}: color must be a CSS string or [r, g, b, a?], got ${JSON.stringify(value)}`);
}

function colorListJson(component: string, prop: string, list: ColorInput3D[] | null | undefined): number[][] | null {
  if (list === undefined || list === null) return null;
  if (!Array.isArray(list)) throw new Error(`${component}: ${prop} must be an array of colors`);
  return list.map((item) => colorInputJson(component, item));
}

function modelName(component: string, prop: string, kind: string, value: string | number): string | number {
  if (typeof value === "string" || (typeof value === "number" && Number.isInteger(value) && value >= 0)) return value;
  throw new Error(`${component}: ${prop} must be a ${kind} name or index, got ${JSON.stringify(value)}`);
}

function animationLayers(component: string, layers: AnimationLayer3D[]): Record<string, unknown>[] {
  if (!Array.isArray(layers)) throw new Error(`${component}: animations must be a list of { clip, time } layers`);
  return layers.map((layer) => {
    const weight = finite(component, "animations weight", layer.weight ?? 1);
    if (weight < 0) throw new Error(`${component}: animations weight must be 0 or above, got ${weight}`);
    const out: Record<string, unknown> = {
      clip: modelName(component, "animations clip", "clip", layer.clip),
      time: finite(component, "animations time", layer.time),
      loop: boolean(component, "animations loop", layer.loop ?? true),
      weight,
      additive: boolean(component, "animations additive", layer.additive ?? false),
    };
    if (layer.timeScale !== undefined) out.timeScale = finite(component, "animations timeScale", layer.timeScale);
    return out;
  });
}

function modelPose(component: string, pose: ModelPose3D): Record<string, unknown> {
  const { animation, animationTime, animationLoop, animations } = pose;
  const out: Record<string, unknown> = {};
  if (pose.nodeOverrides !== undefined) out.nodeOverrides = nodeOverridesJson(component, pose.nodeOverrides);
  if (animations !== undefined) {
    if (animation !== undefined) throw new Error(`${component}: give animation or animations, not both`);
    out.animations = animationLayers(component, animations);
  }
  if (animationTime === undefined) {
    if (animation !== undefined) throw new Error(`${component}: animation needs animationTime`);
    return out;
  }
  if (animation !== undefined) out.animation = modelName(component, "animation", "clip", animation);
  out.animationTime = finite(component, "animationTime", animationTime);
  if (animationLoop !== undefined) out.animationLoop = boolean(component, "animationLoop", animationLoop);
  return out;
}

function morphWeightsJson(component: string, weights: Record<string, number>): Record<string, number> {
  for (const [target, weight] of Object.entries(weights)) finite(component, `morphWeights.${target}`, weight);
  return weights;
}

function solveWeight(component: string, name: string, weight: number | undefined): number {
  const value = finite(component, `${name} weight`, weight ?? 1);
  if (value < 0 || value > 1) throw new Error(`${component}: ${name} weight must be within 0..1, got ${value}`);
  return value;
}

function solveJson(component: string, values: { reach?: Reach3D[]; lookAt?: LookAt3D[]; floor?: number }): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  if (values.reach !== undefined) {
    out.reach = values.reach.map(({ end, target, pole, weight, chain }) => ({
      end: modelName(component, "reach end", "node", end),
      target: vec3(component, "reach target", target),
      pole: pole === undefined ? null : vec3(component, "reach pole", pole),
      weight: solveWeight(component, "reach", weight),
      chain: chain === undefined ? null : finite(component, "reach chain", chain),
    }));
  }
  if (values.lookAt !== undefined) {
    out.lookAt = values.lookAt.map(({ node, target, weight }) => ({
      node: modelName(component, "lookAt node", "node", node),
      target: vec3(component, "lookAt target", target),
      weight: solveWeight(component, "lookAt", weight),
    }));
  }
  if (values.floor !== undefined) out.floor = finite(component, "floor", values.floor);
  return out;
}

function poseStepJson(component: string, step: number): number {
  const value = finite(component, "poseStep", step);
  if (value < 0) throw new Error(`${component}: poseStep must be 0 or above, got ${value}`);
  return value;
}

function modelLights(component: string, lights: boolean | number | undefined): boolean | number {
  if (lights === undefined || typeof lights === "boolean") return lights ?? false;
  const scale = finite(component, "lights", lights);
  if (scale < 0) throw new Error(`${component}: lights must be true, false or a scale of 0 or above, got ${scale}`);
  return scale;
}

type PictureSize = { width: number; height: number };

const DEFAULT_SENSOR_MM = 36;
const DEFAULT_MAX_BLUR = 0.02;

function sensorHeightMm(component: string, camera: Camera3D, size: PictureSize): number {
  const sensorWidth = positive(component, "camera sensorWidth", camera.sensorWidth ?? DEFAULT_SENSOR_MM);
  return (sensorWidth * size.height) / size.width;
}

function checkProjection(camera: Camera3D, size: PictureSize | undefined): void {
  if (camera.projection === undefined) return;
  if (camera.projection !== "equirect") {
    throw new Error(`camera: projection must be "equirect", got ${JSON.stringify(camera.projection)}`);
  }
  if (camera.fov !== undefined || camera.focalLength !== undefined || camera.orthoHeight !== undefined) {
    throw new Error("camera: projection equirect takes no fov, focalLength or orthoHeight");
  }
  if (size !== undefined && size.width !== 2 * size.height) {
    throw new Error(`camera: projection equirect needs width = 2 x height, not ${size.width}x${size.height}`);
  }
}

function cameraFov(component: string, camera: Camera3D, size: PictureSize | undefined): number {
  if (camera.focalLength === undefined) {
    if (camera.sensorWidth !== undefined) throw new Error("camera: sensorWidth needs focalLength");
    if (camera.fStop !== undefined) throw new Error("camera: fStop needs focalLength");
    return finite(component, "camera fov", camera.fov ?? 45);
  }
  if (camera.fov !== undefined) throw new Error("camera: give fov or focalLength, not both");
  if (camera.orthoHeight !== undefined) throw new Error("camera: give orthoHeight or focalLength, not both");
  if (size === undefined) throw new Error("camera: focalLength needs the picture size; use sceneTexture, or give fov");
  const focalLength = positive(component, "camera focalLength", camera.focalLength);
  return (2 * Math.atan(sensorHeightMm(component, camera, size) / (2 * focalLength)) * 180) / Math.PI;
}

function cameraJson(component: string, camera: Camera3D | ModelCamera3D, size: PictureSize | undefined): Record<string, unknown> {
  if ("src" in camera) {
    if ((camera as { projection?: unknown }).projection !== undefined) {
      throw new Error("camera: projection does not work with a camera from a model file; give position and target instead of src");
    }
    const out: Record<string, unknown> = { src: camera.src, ...modelPose(component, camera) };
    if (camera.camera !== undefined) out.camera = modelName(component, "camera camera", "camera", camera.camera);
    if (camera.near !== undefined) out.near = positive(component, "camera near", camera.near);
    if (camera.far !== undefined) out.far = positive(component, "camera far", camera.far);
    out.matrix = localMatrix(component, camera);
    return out;
  }
  checkProjection(camera, size);
  const out: Record<string, unknown> = {
    position: vec3(component, "camera position", camera.position),
    target: vec3(component, "camera target", camera.target),
    up: camera.up === undefined ? [0, 1, 0] : vec3(component, "camera up", camera.up),
    fov: cameraFov(component, camera, size),
  };
  if (camera.orthoHeight !== undefined) {
    out.orthoHeight = positive(component, "camera orthoHeight", camera.orthoHeight);
  }
  out.near = finite(component, "camera near", camera.near ?? 0.1);
  out.far = finite(component, "camera far", camera.far ?? 100);
  if (camera.projection !== undefined) out.projection = camera.projection;
  if (camera.lensShift !== undefined) out.lensShift = vec2(component, "camera lensShift", camera.lensShift);
  if (camera.projectionMatrix !== undefined) {
    if (!Array.isArray(camera.projectionMatrix) || camera.projectionMatrix.length !== 16) {
      throw new Error(`${component}: camera projectionMatrix must have 16 finite numbers`);
    }
    out.projectionMatrix = camera.projectionMatrix.map((v) => finite(component, "camera projectionMatrix", v));
  }
  return out;
}

const TEXTURE_WRAPS: readonly TextureWrap3D[] = ["repeat", "clamp", "mirror"];
const TEXTURE_FILTERS: readonly TextureFilter3D[] = ["linear", "nearest"];
const ALPHA_MODES: readonly AlphaMode3D[] = ["auto", "opaque", "mask", "blend"];
const SHADER_IDENT = /^[A-Za-z_][A-Za-z0-9_]*$/;

type CanvasTextureEntry = {
  name: string;
  width: number;
  height: number;
  draw: (cx: CanvasRenderingContext2D) => void;
};

const canvasTextures = new WeakMap<object, CanvasTextureEntry>();
let activeCanvasCollector: Map<string, CanvasTextureEntry> | null = null;

function canvasDimension(component: string, prop: string, value: number): number {
  const whole = wholeNumber(value);
  if (!Number.isInteger(whole) || whole < 1 || whole > 8192) {
    throw new Error(`${component}: ${prop} must be a whole number from 1 to 8192, got ${value}`);
  }
  return whole;
}

function sameCanvasList(a: CanvasTextureEntry[], b: CanvasTextureEntry[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i].name !== b[i].name || a[i].width !== b[i].width || a[i].height !== b[i].height || a[i].draw !== b[i].draw) {
      return false;
    }
  }
  return true;
}

function bakedInstancesJson(component: string, instances: BakedInstances3D): Record<string, unknown> {
  const { key, track, at } = instances.baked;
  const baked = { key, track, at: finite(component, "instances.baked.at", at) };
  const colors = colorListJson(component, "instances.colors", instances.colors);
  return colors === null ? { baked } : { baked, colors };
}

function bakedPointsJson(component: string, points: BakedPoints3D): string {
  const { key, track, at } = points.baked;
  return JSON.stringify({ baked: { key, track, at: finite(component, "positions.baked.at", at) } });
}

function posedInstancesJson(component: string, copies: PosedInstance3D[]): Record<string, unknown> {
  const entries = copies.map((copy) => {
    const out: Record<string, unknown> = { matrix: localMatrix(component, copy) };
    if (copy.animations !== undefined) out.animations = animationLayers(component, copy.animations);
    if (copy.variant !== undefined) out.variant = modelName(component, "variant", "variant", copy.variant);
    const { lookAt } = copy;
    const looks =
      lookAt === undefined || Array.isArray(lookAt)
        ? lookAt
        : Object.entries(lookAt).map(([node, target]) => ({ node, target }));
    Object.assign(out, solveJson(component, { reach: copy.reach, lookAt: looks }));
    if (copy.hide !== undefined) out.hide = copy.hide;
    if (copy.materialOverrides !== undefined) {
      out.materialOverrides = materialOverridesJson(component, copy.materialOverrides);
    }
    if (copy.objectId !== undefined) out.objectId = objectIdOf(component, copy.objectId);
    return out;
  });
  const placedOnly = entries.every((entry) => Object.keys(entry).length === 1);
  return placedOnly ? { matrices: entries.map((entry) => entry.matrix) } : { copies: entries };
}

function instancesJsonString(component: string, instances: InstanceSource3D | null | undefined): string {
  if (instances === undefined || instances === null) return "null";
  if (Array.isArray(instances)) return JSON.stringify(posedInstancesJson(component, instances));
  if ("baked" in instances) return JSON.stringify(bakedInstancesJson(component, instances));
  if (!Array.isArray(instances.matrices)) {
    throw new Error(`${component}: instances.matrices must be an array of 16-number matrices`);
  }
  const mats: string[] = new Array(instances.matrices.length);
  for (let i = 0; i < instances.matrices.length; i++) {
    const m = instances.matrices[i];
    if (!Array.isArray(m) || m.length !== 16) {
      throw new Error(`${component}: each instance matrix must have 16 numbers`);
    }
    for (let j = 0; j < 16; j++) finite(component, "instances.matrices", m[j]);
    mats[i] = formatMatrix(m);
  }
  const colors = colorListJson(component, "instances.colors", instances.colors);
  const attrs =
    instances.attributes === undefined || instances.attributes === null
      ? null
      : pointAttributesJson(component, instances.attributes, instances.matrices.length, "matrices");
  const extra =
    (colors === null ? "" : `,"colors":${JSON.stringify(colors)}`) +
    (attrs === null ? "" : `,"attributes":${JSON.stringify(attrs)}`);
  return `{"matrices":[${mats.join(",")}]${extra}}`;
}

function instancesJson(
  component: string,
  instances: InstanceSource3D | null | undefined,
): Record<string, unknown> | null {
  if (instances === undefined || instances === null) return null;
  if (Array.isArray(instances)) return posedInstancesJson(component, instances);
  if ("baked" in instances) return bakedInstancesJson(component, instances);
  if (!Array.isArray(instances.matrices)) {
    throw new Error(`${component}: instances.matrices must be an array of 16-number matrices`);
  }
  const matrices = instances.matrices.map((m) => {
    if (!Array.isArray(m) || m.length !== 16) {
      throw new Error(`${component}: each instance matrix must have 16 numbers`);
    }
    return m.map((v) => finite(component, "instances.matrices", v));
  });
  const colors = colorListJson(component, "instances.colors", instances.colors);
  const out: Record<string, unknown> = { matrices };
  if (colors !== null) out.colors = colors;
  if (instances.attributes !== undefined && instances.attributes !== null) {
    out.attributes = pointAttributesJson(component, instances.attributes, instances.matrices.length, "matrices");
  }
  return out;
}

function textureSamplerProps(
  component: string,
  prop: string,
  source: {
    wrap?: TextureWrap3D;
    filter?: TextureFilter3D;
    color?: boolean;
    flipY?: boolean;
    anisotropy?: number;
    mipmaps?: boolean;
    maxAnisotropy?: number;
  },
  out: Record<string, unknown>,
): void {
  if (source.wrap !== undefined && source.wrap !== null) {
    if (!TEXTURE_WRAPS.includes(source.wrap)) {
      throw new Error(`${component}: ${prop} wrap must be one of ${TEXTURE_WRAPS.join(", ")}, got ${String(source.wrap)}`);
    }
    out.wrap = source.wrap;
  }
  if (source.filter !== undefined && source.filter !== null) {
    if (!TEXTURE_FILTERS.includes(source.filter)) {
      throw new Error(`${component}: ${prop} filter must be one of ${TEXTURE_FILTERS.join(", ")}, got ${String(source.filter)}`);
    }
    out.filter = source.filter;
  }
  if (source.color !== undefined && source.color !== null) {
    out.color = boolean(component, `${prop} color`, source.color);
  }
  if (source.flipY !== undefined && source.flipY !== null) {
    out.flipY = boolean(component, `${prop} flipY`, source.flipY);
  }
  if (source.anisotropy !== undefined && source.anisotropy !== null) {
    const value = wholeNumber(finite(component, `${prop} anisotropy`, source.anisotropy));
    if (!Number.isInteger(value) || value < 1 || value > 16) {
      throw new Error(`${component}: ${prop} anisotropy must be a whole number from 1 to 16, got ${value}`);
    }
    out.anisotropy = value;
  }
  if (source.mipmaps !== undefined) {
    if (typeof source.mipmaps !== "boolean") {
      throw new Error(`${component}: texture mipmaps must be a boolean`);
    }
    out.mipmaps = source.mipmaps;
  }
  if (source.maxAnisotropy !== undefined) {
    const raw: unknown = source.maxAnisotropy;
    const value = typeof raw === "number" && Number.isFinite(raw) ? wholeNumber(raw) : raw;
    if (typeof value !== "number" || !Number.isInteger(value) || value < 1 || value > 16) {
      throw new Error(`${component}: texture maxAnisotropy must be an integer from 1 to 16, got ${String(raw)}`);
    }
    out.maxAnisotropy = value;
  }
}

function textureSourceJson(component: string, prop: string, source: TextureSource3D | null | undefined): unknown {
  if (source === undefined || source === null) return null;
  if (typeof source === "string") return source;
  const repeat = source.repeat === undefined || source.repeat === null ? undefined : vec2(component, `${prop} repeat`, source.repeat);
  const offset = source.offset === undefined || source.offset === null ? undefined : vec2(component, `${prop} offset`, source.offset);
  const rotation =
    source.rotation === undefined || source.rotation === null
      ? undefined
      : finite(component, `${prop} rotation`, source.rotation);
  if ("src" in source) {
    const out: Record<string, unknown> = { src: source.src };
    if (repeat !== undefined) out.repeat = repeat;
    if (offset !== undefined) out.offset = offset;
    if (rotation !== undefined) out.rotation = rotation;
    textureSamplerProps(component, prop, source, out);
    return out;
  }
  if ("svg" in source) {
    const width = integer(component, `${prop} width`, source.width);
    const height = integer(component, `${prop} height`, source.height);
    const out: Record<string, unknown> = { svg: source.svg, width, height };
    if (source.embeds !== undefined && source.embeds !== null) {
      const embeds: Record<string, unknown> = {};
      for (const [key, entry] of Object.entries(source.embeds)) {
        if (typeof entry === "string") {
          embeds[key] = entry;
        } else {
          embeds[key] = {
            scene: typeof entry.scene === "string" ? entry.scene : normalizeSceneDesc(entry.scene, entry),
            width: integer(component, `${prop} embeds.${key} width`, entry.width),
            height: integer(component, `${prop} embeds.${key} height`, entry.height),
          };
        }
      }
      out.embeds = embeds;
    }
    if (repeat !== undefined) out.repeat = repeat;
    if (offset !== undefined) out.offset = offset;
    if (rotation !== undefined) out.rotation = rotation;
    textureSamplerProps(component, prop, source, out);
    return out;
  }
  if ("scene" in source) {
    const width = integer(component, `${prop} width`, source.width);
    const height = integer(component, `${prop} height`, source.height);
    const out: Record<string, unknown> = {
      scene: typeof source.scene === "string" ? source.scene : normalizeSceneDesc(source.scene, { width, height }),
      width,
      height,
    };
    if (repeat !== undefined) out.repeat = repeat;
    if (offset !== undefined) out.offset = offset;
    if (rotation !== undefined) out.rotation = rotation;
    textureSamplerProps(component, prop, source, out);
    return out;
  }
  if ("canvas" in source) {
    if (typeof source.canvas !== "string" || source.canvas.length === 0) {
      throw new Error(`${component}: ${prop} canvas name must be a non-empty string`);
    }
    const width = canvasDimension(component, `${prop} width`, source.width);
    const height = canvasDimension(component, `${prop} height`, source.height);
    const entry = canvasTextures.get(source);
    if (activeCanvasCollector !== null && entry !== undefined) {
      recordCanvasEntry(activeCanvasCollector, { name: source.canvas, width, height, draw: entry.draw });
    }
    const out: Record<string, unknown> = { canvas: source.canvas, width, height };
    if (repeat !== undefined) out.repeat = repeat;
    if (offset !== undefined) out.offset = offset;
    if (rotation !== undefined) out.rotation = rotation;
    textureSamplerProps(component, prop, source, out);
    return out;
  }
  if ("procedural" in source) {
    const out: Record<string, unknown> = { procedural: source.procedural };
    if (source.seed !== undefined) out.seed = finite(component, `${prop} seed`, source.seed);
    if (source.size !== undefined) out.size = integer(component, `${prop} size`, source.size);
    if (source.colors !== undefined) out.colors = colorListJson(component, `${prop} colors`, source.colors);
    if (repeat !== undefined) out.repeat = repeat;
    if (offset !== undefined) out.offset = offset;
    if (rotation !== undefined) out.rotation = rotation;
    textureSamplerProps(component, prop, source, out);
    return out;
  }
  throw new Error(`${component}: ${prop} must be a string or { src | svg | scene | canvas | procedural } object`);
}

export function sunDirection(elevation: number, azimuth: number): Vec3 {
  const up = (finite("sunDirection", "elevation", elevation) * Math.PI) / 180;
  const around = (finite("sunDirection", "azimuth", azimuth) * Math.PI) / 180;
  return [Math.cos(up) * Math.sin(around), Math.sin(up), Math.cos(up) * Math.cos(around)];
}

function panelsValue(component: string, environment: { base?: BaseEnvironment3D; panels: Panel3D[] }): Environment3D {
  if ("src" in environment || "sky" in environment) {
    throw new Error(`${component}: environment with panels takes { src } or { sky } inside base`);
  }
  if (!Array.isArray(environment.panels)) {
    throw new Error(`${component}: environment panels must be a list, got ${JSON.stringify(environment.panels)}`);
  }
  const panels = environment.panels.map((panel) =>
    panel.color === undefined ? panel : { ...panel, color: colorInputJson(component, panel.color) as Vec3 },
  );
  return { base: environmentValue(component, environment.base) as BaseEnvironment3D, panels };
}

function environmentValue(component: string, environment: Environment3D | undefined): Environment3D {
  if (environment === undefined) return "studio";
  if (typeof environment === "string") {
    if (!ENVIRONMENTS.includes(environment)) {
      throw new Error(`${component}: environment must be one of ${ENVIRONMENTS.join(", ")} , { src } or { sky }, got ${environment}`);
    }
    return environment;
  }
  if (typeof environment === "object" && environment !== null && "panels" in environment) {
    return panelsValue(component, environment);
  }
  if (typeof environment === "object" && environment !== null && "sky" in environment) {
    if ("src" in environment) throw new Error(`${component}: environment takes { src } or { sky }, not both`);
    return { sky: environment.sky };
  }
  if (typeof environment !== "object" || environment === null || typeof environment.src !== "string" || environment.src === "") {
    throw new Error(`${component}: environment must be a preset, { src } or { sky }, got ${JSON.stringify(environment)}`);
  }
  return { src: environment.src };
}

function backgroundValue(component: string, background: ColorInput3D | "environment" | null | undefined): string | number[] | null {
  if (background === undefined || background === null) return null;
  if (background === "environment") return "environment";
  return colorInputJson(component, background);
}

const normalized = new WeakSet<object>();

const OUTPUT_COLOR_SPACES: readonly OutputColorSpace3D[] = ["srgb", "display-p3", "rec2020"];
const SHADOW_MAP_TYPES: readonly ShadowMapType3D[] = ["basic", "pcf", "pcfSoft", "vsm", "pcss"];

const KIND_COMPONENTS: Record<ObjectDesc3D["kind"], string> = {
  mesh: "Mesh",
  model: "Mesh",
  custom: "CustomMesh3D",
  lathe: "Lathe3D",
  ring: "Ring3D",
  polygon: "Polygon3D",
  tube: "Tube3D",
  extrude: "Extrude3D",
  sdf: "Sdf3D",
  surface: "Surface3D",
  water: "Water3D",
  volume: "Volume3D",
  line: "Line3D",
  lineSegments: "LineSegments3D",
  points: "Points3D",
  sprite: "Sprite3D",
  reflector: "Reflector3D",
  edges: "Edges3D",
  text: "Text3D",
  lightProbe: "LightProbe3D",
};

function outputColorSpaceValue(component: string, value: OutputColorSpace3D | undefined): OutputColorSpace3D | undefined {
  if (value === undefined) return undefined;
  if (!OUTPUT_COLOR_SPACES.includes(value)) {
    throw new Error(`${component}: outputColorSpace must be one of ${OUTPUT_COLOR_SPACES.join(", ")}, got ${String(value)}`);
  }
  return value;
}

function shadowMapTypeValue(component: string, value: ShadowMapType3D | undefined): ShadowMapType3D | undefined {
  if (value === undefined) return undefined;
  if (!SHADOW_MAP_TYPES.includes(value)) {
    throw new Error(`${component}: shadowMapType must be one of ${SHADOW_MAP_TYPES.join(", ")}, got ${String(value)}`);
  }
  return value;
}

function lightProbeShJson(component: string, sh: unknown): [number, number, number][] {
  if (!Array.isArray(sh) || sh.length !== 9) {
    throw new Error(`${component}: sh must contain exactly 9 RGB triples`);
  }
  return sh.map((coeff, i) => vec3(component, `sh[${i}]`, coeff));
}

function shadowExtraJson(
  component: string,
  l: { shadowNormalBias?: number; shadowBlurSamples?: number },
): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  if (l.shadowNormalBias !== undefined) {
    const bias = finite(component, "shadowNormalBias", l.shadowNormalBias);
    if (bias < 0) throw new Error(`${component}: shadowNormalBias must be 0 or above, got ${bias}`);
    out.shadowNormalBias = bias;
  }
  if (l.shadowBlurSamples !== undefined) {
    const samples = wholeNumber(finite(component, "shadowBlurSamples", l.shadowBlurSamples));
    if (!Number.isInteger(samples) || samples < 1) {
      throw new Error(`${component}: shadowBlurSamples must be a whole number of at least 1, got ${samples}`);
    }
    out.shadowBlurSamples = samples;
  }
  const shadowCascades = (l as { shadowCascades?: unknown }).shadowCascades;
  if (shadowCascades !== undefined && shadowCascades !== null) {
    if (shadowCascades !== 1) {
      throw new Error(`${component}: shadowCascades is not drawn yet; use shadowBounds and shadowMapSize`);
    }
    out.shadowCascades = 1;
  }
  return out;
}

function normalizeSceneDesc(desc: Scene3DDesc, size?: PictureSize): Record<string, unknown> {
  if (normalized.has(desc)) return desc as unknown as Record<string, unknown>;
  const component = "Scene3D";
  const environment = environmentValue(component, desc.environment);
  const antialias = desc.antialias ?? 2;
  if (antialias !== 1 && antialias !== 2 && antialias !== 4) {
    throw new Error(`${component}: antialias must be 1, 2 or 4, got ${antialias}`);
  }
  const camera = cameraJson(component, desc.camera, size);
  const lights = (desc.lights ?? []).map((l) => {
    if (!LIGHT_TYPES.includes(l.type)) throw new Error(`Light: unknown type "${l.type}"`);
    const out: Record<string, unknown> = {
      type: l.type,
      color: l.color === undefined ? [1, 1, 1] : colorInputJson("Light", l.color).slice(0, 3),
      intensity: finite("Light", "intensity", l.intensity ?? 1),
      position: l.position === undefined ? (l.type === "hemisphere" ? [0, 1, 0] : [0, 5, 0]) : vec3("Light", "position", l.position),
      target: l.target === undefined ? [0, 0, 0] : vec3("Light", "target", l.target),
      cone: finite("Light", "angle", l.cone ?? l.angle ?? 30),
    };
    if (l.groundColor !== undefined) out.groundColor = colorInputJson("Light", l.groundColor).slice(0, 3);
    if (l.type === "rectArea") {
      out.width = positive("Light", "width", l.width ?? 1);
      out.height = positive("Light", "height", l.height ?? 1);
      const pos = out.position as Vec3;
      const tgt = out.target as Vec3;
      if (Math.hypot(tgt[0] - pos[0], tgt[1] - pos[1], tgt[2] - pos[2]) < 1e-6) {
        throw new Error("Light: rectArea position and target must not coincide");
      }
    }
    if (l.shadowMapSize !== undefined) out.shadowMapSize = integer("Light", "shadowMapSize", l.shadowMapSize);
    if (l.shadowSoftness !== undefined) out.shadowSoftness = finite("Light", "shadowSoftness", l.shadowSoftness);
    if (l.shadowStrength !== undefined) out.shadowStrength = finite("Light", "shadowStrength", l.shadowStrength);
    if (l.shadowRadius !== undefined) {
      const radius = finite("Light", "shadowRadius", l.shadowRadius);
      if (radius < 0) throw new Error(`Light: shadowRadius must be 0 or above, got ${radius}`);
      out.shadowRadius = radius;
    }
    if (l.shadowSamples !== undefined) out.shadowSamples = shadowSampleCount("Light", l.shadowSamples);
    if (l.shadowBias !== undefined) {
      const bias = finite("Light", "shadowBias", l.shadowBias);
      if (bias < 0) throw new Error(`Light: shadowBias must be 0 or above, got ${bias}`);
      out.shadowBias = bias;
    }
    if (l.shadowBounds !== undefined) out.shadowBounds = finite("Light", "shadowBounds", l.shadowBounds);
    Object.assign(out, shadowExtraJson("Light", l));
    if (l.penumbra !== undefined) out.penumbra = unit("Light", "penumbra", l.penumbra);
    if (l.map !== undefined) out.map = textureSourceJson("Light", "map", l.map);
    if (l.mapTime !== undefined) out.mapTime = finite("Light", "mapTime", l.mapTime);
    if (l.distance !== undefined) out.distance = positive("Light", "distance", l.distance);
    if (l.castShadow !== undefined) out.castShadow = boolean("Light", "castShadow", l.castShadow);
    return Object.assign(out, audienceJson("Light", l));
  });
  const objects = (desc.objects ?? []).map((obj) => {
    const label = obj.component ?? KIND_COMPONENTS[obj.kind] ?? "Mesh";
    const spriteRotation = obj.kind === "sprite" && typeof obj.rotation === "number";
    const mat =
      obj.matrix !== undefined
        ? obj.matrix.map((v) => finite(label, "matrix", v))
        : transform(
            obj.position === undefined ? [0, 0, 0] : vec3(label, "position", obj.position),
            spriteRotation || obj.rotation === undefined ? [0, 0, 0] : vec3(label, "rotation", obj.rotation as Vec3),
            scale3(label, obj.scale),
          );
    const out: Record<string, unknown> = {
      kind: obj.kind,
      component: label,
      matrix: mat,
      ...shadowFlags(label, obj),
    };
    if (obj.objectId !== undefined) out.objectId = objectIdOf(label, obj.objectId);
    if (obj.lightGroup !== undefined) out.lightGroup = groupNames(label, "lightGroup", obj.lightGroup);
    if (obj.cut) out.cut = cutValue(label, obj.cut);
    const steps = deformJson(obj.deform, noCage(label));
    if (steps !== null) out.deform = [{ matrix: IDENTITY, steps }];
    if (obj.geometry !== undefined) out.geometry = obj.geometry;
    if (obj.args !== undefined) out.args = obj.args.map((v) => finite(label, "args", v));
    if (obj.src !== undefined) out.src = obj.src;
    else if (obj.kind === "mesh") refuseModelProps(label, obj);
    if (obj.variant !== undefined) out.variant = modelName(label, "variant", "variant", obj.variant);
    if (obj.lights !== undefined) out.lights = modelLights(label, obj.lights);
    Object.assign(out, modelPose(label, obj));
    if (obj.morphWeights !== undefined) out.morphWeights = morphWeightsJson(label, obj.morphWeights);
    if (obj.decals !== undefined) out.decals = decalsJson(label, obj.decals);
    if (obj.subdivide !== undefined) out.subdivide = finite(label, "subdivide", obj.subdivide);
    if (obj.fur !== undefined) out.fur = furJson(label, obj.fur);
    if (obj.materialOverrides !== undefined) {
      const overrides = materialOverridesJson(label, obj.materialOverrides);
      if (overrides !== null) out.materialOverrides = overrides;
    }
    if (obj.points !== undefined) {
      out.points =
        (obj.kind === "line" || obj.kind === "surface") && Array.isArray(obj.points) && Array.isArray(obj.points[0])
          ? (obj.points as Vec3[]).flatMap((p) => vec3(label, "points", p))
          : obj.points;
    }
    if (obj.kind === "surface") {
      out.columns = integer(label, "columns", obj.columns as number);
      out.rows = integer(label, "rows", obj.rows as number);
      out.colorBy = obj.colorBy ?? "none";
    }
    if (obj.path !== undefined) out.path = obj.path;
    if (obj.contours !== undefined) {
      out.contours = obj.contours.map((ring) =>
        Array.isArray(ring) && Array.isArray(ring[0]) ? (ring as Vec2[]).flatMap((p) => vec2(label, "contours", p)) : ring,
      );
    }
    if (obj.node !== undefined) out.node = sdfNodeJson(label, obj.node);
    if (obj.resolution !== undefined) out.resolution = integer(label, "resolution", obj.resolution);
    if (obj.bounds !== undefined) out.bounds = [vec3(label, "bounds min", obj.bounds[0]), vec3(label, "bounds max", obj.bounds[1])];
    if (obj.positions !== undefined) out.positions = obj.positions;
    if (obj.indices !== undefined) out.indices = obj.indices;
    if (obj.normals !== undefined) out.normals = obj.normals;
    if (obj.uvs !== undefined) out.uvs = obj.uvs;
    if (obj.colors !== undefined) {
      const colors = colorListJson(label, "colors", obj.colors);
      if (colors !== null && obj.kind === "line" && Array.isArray(out.points)) {
        const expected = out.points.length / 3;
        if (colors.length !== expected) {
          throw new Error(`${label}: colors must have ${expected} entries to match points, got ${colors.length}`);
        }
      }
      if (colors !== null && obj.kind === "lineSegments" && Array.isArray(out.segments)) {
        const expected = out.segments.length / 3;
        if (colors.length !== expected) {
          throw new Error(`${label}: colors must have ${expected} entries to match points, got ${colors.length}`);
        }
      }
      out.colors = colors;
    }
    if (obj.sizes !== undefined) {
      if (!Array.isArray(obj.sizes)) throw new Error(`${label}: sizes must be an array of numbers`);
      out.sizes = obj.sizes.map((s) => {
        const value = finite(label, "sizes", s);
        if (value < 0) throw new Error(`${label}: sizes must be 0 or above, got ${value}`);
        return value;
      });
    }
    if (obj.segments !== undefined) {
      out.segments =
        obj.kind === "lineSegments" && Array.isArray(obj.segments)
          ? flattenSegments(label, obj.segments)
          : integer(label, "segments", obj.segments as number);
    }
    if (obj.phiStart !== undefined) out.phiStart = finite(label, "phiStart", obj.phiStart);
    if (obj.phiLength !== undefined) out.phiLength = positive(label, "phiLength", obj.phiLength);
    if (obj.innerRadius !== undefined) out.innerRadius = finite(label, "innerRadius", obj.innerRadius);
    if (obj.outerRadius !== undefined) out.outerRadius = positive(label, "outerRadius", obj.outerRadius);
    if (obj.radius !== undefined) out.radius = radiusJson(label, obj.radius);
    if (obj.draw !== undefined) out.draw = drawJson(label, obj.draw);
    if (obj.caps !== undefined) out.caps = Boolean(obj.caps);
    if (obj.tubularSegments !== undefined) out.tubularSegments = integer(label, "tubularSegments", obj.tubularSegments);
    if (obj.radialSegments !== undefined) out.radialSegments = integer(label, "radialSegments", obj.radialSegments);
    if (obj.closed !== undefined) out.closed = Boolean(obj.closed);
    if (obj.dashSize !== undefined) out.dashSize = finite(label, "dashSize", obj.dashSize);
    if (obj.gapSize !== undefined) out.gapSize = finite(label, "gapSize", obj.gapSize);
    if (obj.dashScale !== undefined) out.dashScale = finite(label, "dashScale", obj.dashScale);
    if (obj.dashOffset !== undefined) out.dashOffset = finite(label, "dashOffset", obj.dashOffset);
    if (obj.axisLock !== undefined) {
      if (obj.axisLock !== "none" && obj.axisLock !== "y") {
        throw new Error(`${label}: axisLock must be "none" or "y", got ${String(obj.axisLock)}`);
      }
      out.axisLock = obj.axisLock;
    }
    if (obj.kind === "lightProbe") {
      out.sh = lightProbeShJson(label, obj.sh);
      out.intensity = finite(label, "intensity", obj.intensity ?? 1);
    }
    if (obj.depth !== undefined) out.depth = positive(label, "depth", obj.depth);
    if (obj.bevelSize !== undefined) out.bevelSize = finite(label, "bevelSize", obj.bevelSize);
    if (obj.bevelSegments !== undefined) out.bevelSegments = integer(label, "bevelSegments", obj.bevelSegments);
    if (obj.width !== undefined) out.width = positive(label, "width", obj.width);
    if (obj.color !== undefined) out.color = colorInputJson(label, obj.color);
    if (obj.opacity !== undefined) out.opacity = finite(label, "opacity", obj.opacity);
    if (obj.sizeAttenuation !== undefined) out.sizeAttenuation = Boolean(obj.sizeAttenuation);
    if (obj.blending !== undefined) out.blending = obj.blending;
    if (obj.soft !== undefined) out.soft = softDistance(label, "soft", obj.soft);
    if (obj.depthTest !== undefined) out.depthTest = Boolean(obj.depthTest);
    if (obj.center !== undefined) out.center = vec2(label, "center", obj.center);
    if (spriteRotation) out.rotation = (finite(label, "rotation", obj.rotation as number) * Math.PI) / 180;
    if (obj.map !== undefined) out.map = textureSourceJson(label, "map", obj.map);
    if (obj.text !== undefined) out.text = obj.text;
    if (obj.kind === "water") Object.assign(out, waterFields(label, obj as WaterValues));
    else if (obj.kind === "volume") Object.assign(out, volumeFields(label, obj.type, obj as VolumeValues));
    else if (obj.size !== undefined) {
      out.size =
        obj.kind === "sprite" && typeof obj.size !== "number"
          ? spriteSize(label, obj.size as number | Vec2)
          : positive(label, "size", obj.size as number);
    }
    if (obj.threshold !== undefined) out.threshold = finite(label, "threshold", obj.threshold);
    if (obj.reflectivity !== undefined) out.reflectivity = finite(label, "reflectivity", obj.reflectivity);
    if (obj.fresnel !== undefined) out.fresnel = finite(label, "fresnel", obj.fresnel);
    if (obj.roughness !== undefined) out.roughness = finite(label, "roughness", obj.roughness);
    if (obj.lineHeight !== undefined) out.lineHeight = positive(label, "lineHeight", obj.lineHeight);
    if (obj.align !== undefined) out.align = obj.align;
    if (obj.fontData !== undefined) out.fontData = obj.fontData;
    if (obj.instances !== undefined) out.instances = instancesJson(label, obj.instances);
    if (obj.material !== undefined) out.material = materialJson(label, obj.material);
    if (obj.shader !== undefined) out.shader = shaderJson(label, obj.shader);
    if (obj.attributes !== undefined) {
      const count = Array.isArray(obj.positions) ? obj.positions.length : null;
      out.attributes = pointAttributesJson(label, obj.attributes, count);
    }
    return out;
  });
  const out: Record<string, unknown> = {
    camera,
    background: backgroundValue(component, desc.background),
    environment,
    envIntensity: finite(component, "envIntensity", desc.envIntensity ?? 1),
    shadows: Boolean(desc.shadows ?? false),
    antialias,
    toneMapping: desc.toneMapping ?? "aces",
    exposure: finite(component, "exposure", desc.exposure ?? 1),
    fog: desc.fog === null ? null : fogJson(component, desc.fog),
    bloom: desc.bloom === null ? null : bloomJson(component, desc.bloom),
    ssao: ssaoJson(component, desc.ssao),
    dof: dofJson(component, desc.dof, desc.camera, size),
    godRays: godRaysJson(component, desc.godRays),
    lens: lensJson(component, desc.lens),
    post: desc.post === null ? null : postJson(component, desc.post),
    lights,
    objects,
  };
  const picture = outputJson(component, desc.output);
  if (picture !== null) out.output = picture;
  const quality = qualityJson(component, desc.quality);
  if (quality !== null) out.quality = quality;
  if (desc.envRotation !== undefined) {
    out.envRotation = finite(component, "envRotation", desc.envRotation);
  }
  if (desc.motionBlur !== undefined) {
    out.motionBlur = motionBlurConfig(component, desc.motionBlur);
  }
  if (desc.backgroundRotation !== undefined) {
    out.backgroundRotation = finite(component, "backgroundRotation", desc.backgroundRotation);
  }
  if (desc.backgroundBlurriness !== undefined) {
    out.backgroundBlurriness = unit(component, "backgroundBlurriness", desc.backgroundBlurriness);
  }
  const colorSpace = outputColorSpaceValue(component, desc.outputColorSpace);
  if (colorSpace !== undefined) out.outputColorSpace = colorSpace;
  const shadowType = shadowMapTypeValue(component, desc.shadowMapType);
  if (shadowType !== undefined) out.shadowMapType = shadowType;
  if (desc.clipPlanes !== undefined) out.clipPlanes = clipPlanesJson(component, "clipPlanes", desc.clipPlanes);
  normalized.add(out);
  return out;
}

function optionalFinite(component: string, prop: string, value: number | null | undefined): number | null {
  return value === undefined || value === null ? null : finite(component, prop, value);
}

function clipPlaneJson(component: string, value: unknown): [number, number, number, number] | null {
  if (value === undefined || value === null) return null;
  if (!Array.isArray(value) || value.length !== 4) {
    throw new Error(`${component}: material clipPlane must be [nx, ny, nz, d], got ${JSON.stringify(value)}`);
  }
  const nx = finite(component, "material clipPlane", value[0]);
  const ny = finite(component, "material clipPlane", value[1]);
  const nz = finite(component, "material clipPlane", value[2]);
  const d = finite(component, "material clipPlane", value[3]);
  if (Math.hypot(nx, ny, nz) < 1e-6) {
    throw new Error(`${component}: material clipPlane normal length must be at least 1e-6`);
  }
  return [nx, ny, nz, d];
}

function clipPlanesJson(
  component: string,
  prop: string,
  value: unknown,
): [number, number, number, number][] | null {
  if (value === undefined || value === null) return null;
  if (!Array.isArray(value)) throw new Error(`${component}: ${prop} must be an array of up to 4 planes`);
  if (value.length > 4) throw new Error(`${component}: ${prop} accepts at most 4 planes, got ${value.length}`);
  return value.map((plane) => clipPlaneJson(component, plane) as [number, number, number, number]);
}

const STENCIL_FUNCS: readonly StencilFunc3D[] = [
  "never",
  "less",
  "equal",
  "lessEqual",
  "greater",
  "notEqual",
  "greaterEqual",
  "always",
];

const STENCIL_OPS: readonly StencilOp3D[] = [
  "keep",
  "zero",
  "replace",
  "incrementClamp",
  "decrementClamp",
  "invert",
  "incrementWrap",
  "decrementWrap",
];

function stencilJson(component: string, stencil: StencilState3D | null | undefined): Record<string, unknown> | null {
  if (stencil === undefined || stencil === null) return null;
  if (typeof stencil !== "object" || Array.isArray(stencil)) {
    throw new Error(`${component}: material stencil must be an object`);
  }
  const out: Record<string, unknown> = {};
  if (stencil.func !== undefined) {
    if (!STENCIL_FUNCS.includes(stencil.func)) {
      throw new Error(`${component}: material stencil.func must be one of ${STENCIL_FUNCS.join(", ")}, got ${String(stencil.func)}`);
    }
    out.func = stencil.func;
  }
  if (stencil.ref !== undefined) out.ref = integer(component, "material stencil.ref", stencil.ref);
  if (stencil.readMask !== undefined) out.readMask = integer(component, "material stencil.readMask", stencil.readMask);
  if (stencil.writeMask !== undefined) out.writeMask = integer(component, "material stencil.writeMask", stencil.writeMask);
  for (const opKey of ["failOp", "zFailOp", "passOp"] as const) {
    const op = stencil[opKey];
    if (op !== undefined) {
      if (!STENCIL_OPS.includes(op)) {
        throw new Error(`${component}: material stencil.${opKey} must be one of ${STENCIL_OPS.join(", ")}, got ${String(op)}`);
      }
      out[opKey] = op;
    }
  }
  return out;
}

function shaderUniformJson(component: string, name: string, value: ShaderUniformValue3D): unknown {
  if (typeof value === "number") return finite(component, `material shader uniform "${name}"`, value);
  if (typeof value === "string") return { color: colorJson(component, value) };
  if (Array.isArray(value) && value.length >= 2 && value.length <= 4) {
    return value.map((item) => finite(component, `material shader uniform "${name}"`, item));
  }
  throw new Error(
    `${component}: material shader uniform "${name}" must be a finite number, color string, or 2-4 element array`,
  );
}

function validateShaderMaps(component: string, maps: unknown): string[] {
  if (typeof maps !== "object" || maps === null || Array.isArray(maps)) {
    throw new Error(`${component}: maps must be a plain object with 1 to 4 entries`);
  }
  const keys = Object.keys(maps).sort();
  if (keys.length < 1 || keys.length > 4) {
    throw new Error(`${component}: maps must have 1 to 4 entries, got ${keys.length}`);
  }
  for (const key of keys) {
    if (!SHADER_IDENT.test(key)) {
      throw new Error(`${component}: maps key "${key}" must be a valid identifier`);
    }
    if (key === "map" || key === "content") {
      throw new Error(`${component}: maps key "${key}" is reserved`);
    }
  }
  return keys;
}

function shaderMapsJson(component: string, maps: Record<string, TextureSource3D>): Record<string, unknown> {
  const keys = validateShaderMaps(component, maps);
  const out: Record<string, unknown> = {};
  for (const key of keys) {
    out[key] = textureSourceJson(component, `maps.${key}`, maps[key]);
  }
  return out;
}

function shaderJson(component: string, shader: ShaderMaterial3D | null | undefined): Record<string, unknown> | null {
  if (shader === undefined || shader === null) return null;
  if (typeof shader !== "object" || Array.isArray(shader)) {
    throw new Error(`${component}: material shader must be an object`);
  }
  if (typeof shader.wgsl !== "string" || shader.wgsl.trim().length === 0) {
    throw new Error(`${component}: material shader wgsl must be a non-empty string`);
  }
  const time = shader.time === undefined ? 0 : finite(component, "material shader time", shader.time);
  const transparent = shader.transparent === undefined ? false : boolean(component, "material shader transparent", shader.transparent);
  let uniforms: Record<string, unknown> | unknown[] | null = null;
  if (shader.uniforms !== undefined && shader.uniforms !== null) {
    if (Array.isArray(shader.uniforms)) {
      if (shader.uniforms.length > 16) {
        throw new Error(`${component}: material shader accepts at most 16 uniforms, got ${shader.uniforms.length}`);
      }
      uniforms = shader.uniforms.map((item, i) => shaderUniformJson(component, String(i), item));
    } else if (typeof shader.uniforms === "object") {
      const keys = Object.keys(shader.uniforms).sort();
      if (keys.length > 16) {
        throw new Error(`${component}: material shader accepts at most 16 uniforms, got ${keys.length}`);
      }
      const out: Record<string, unknown> = {};
      for (const key of keys) {
        out[key] = shaderUniformJson(component, key, shader.uniforms[key]);
      }
      uniforms = out;
    } else {
      throw new Error(`${component}: material shader uniforms must be an object or array`);
    }
  }
  const wgsl =
    shader.defines !== undefined || shader.includes !== undefined
      ? compileShaderDefines(shader.wgsl, shader.defines, shader.includes)
      : shader.wgsl;
  const out: Record<string, unknown> = { wgsl, time, transparent, uniforms };
  if (shader.maps !== undefined && shader.maps !== null) out.maps = shaderMapsJson(component, shader.maps);
  if (shader.surface !== undefined) out.surface = boolean(component, "material shader surface", shader.surface);
  if (shader.vertexWgsl !== undefined) {
    if (typeof shader.vertexWgsl !== "string" || shader.vertexWgsl.trim().length === 0) {
      throw new Error(`${component}: material shader vertexWgsl must be a non-empty string`);
    }
    out.vertexWgsl =
      shader.defines !== undefined || shader.includes !== undefined
        ? compileShaderDefines(shader.vertexWgsl, shader.defines, shader.includes)
        : shader.vertexWgsl;
  }
  return out;
}

function flattenSegments(component: string, segments: [Vec3, Vec3][]): number[] {
  if (!Array.isArray(segments)) {
    throw new Error(`${component}: segments must be an array of [start, end] pairs`);
  }
  const out: number[] = [];
  for (let i = 0; i < segments.length; i++) {
    const pair = segments[i];
    if (!Array.isArray(pair) || pair.length !== 2) {
      throw new Error(`${component}: each segment must be [start, end]`);
    }
    const a = vec3(component, "segment start", pair[0]);
    const b = vec3(component, "segment end", pair[1]);
    out.push(a[0], a[1], a[2], b[0], b[1], b[2]);
  }
  return out;
}

function materialOverridesJson(
  component: string,
  overrides: Record<string, Material3D> | null | undefined,
): Record<string, unknown> | null {
  if (overrides === undefined || overrides === null) return null;
  if (typeof overrides !== "object" || Array.isArray(overrides)) {
    throw new Error(`${component}: materialOverrides must be an object mapping part names to materials`);
  }
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(overrides).sort()) {
    const mat = materialJson(component, overrides[key]);
    if (mat !== null) out[key] = mat;
  }
  return out;
}

function nodeOverridesJson(
  component: string,
  overrides: Record<string, number[]> | null | undefined,
): Record<string, number[]> | null {
  if (overrides === undefined || overrides === null) return null;
  if (typeof overrides !== "object" || Array.isArray(overrides)) {
    throw new Error(`${component}: nodeOverrides must be an object mapping node names to 16-number matrices`);
  }
  const out: Record<string, number[]> = {};
  for (const key of Object.keys(overrides).sort()) {
    const m = overrides[key];
    if (!Array.isArray(m) || m.length !== 16) {
      throw new Error(`${component}: nodeOverrides["${key}"] must be a 16-number matrix`);
    }
    out[key] = m.map((v) => finite(component, `nodeOverrides["${key}"]`, v));
  }
  return out;
}

const SURFACE_MAPS = [
  "clearcoatMap",
  "clearcoatRoughnessMap",
  "clearcoatNormalMap",
  "sheenColorMap",
  "sheenRoughnessMap",
  "iridescenceMap",
  "iridescenceThicknessMap",
  "anisotropyMap",
  "transmissionMap",
  "thicknessMap",
  "specularMap",
  "specularColorMap",
] as const;

function surfaceMapsJson(component: string, material: Material3D): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const prop of SURFACE_MAPS) {
    const source = material[prop];
    if (source !== undefined && source !== null) out[prop] = textureSourceJson(component, `material ${prop}`, source);
  }
  return out;
}

function decalsJson(component: string, decals: Decal3D[]): Record<string, unknown>[] {
  if (!Array.isArray(decals)) throw new Error(`${component}: decals must be a list`);
  return decals.map((decal) => ({
    map: textureSourceJson(component, "decal map", decal.map),
    matrix: transform(
      decal.position === undefined ? [0, 0, 0] : vec3(component, "decal position", decal.position),
      decal.rotation === undefined ? [0, 0, 0] : vec3(component, "decal rotation", decal.rotation),
      [1, 1, 1],
    ),
    size: vec3(component, "decal size", decal.size),
  }));
}

function materialJson(component: string, material: Material3D | null | undefined): Record<string, unknown> | null {
  if (material === undefined || material === null) return null;
  const color = material.color === undefined || material.color === null ? null : colorInputJson(component, material.color as ColorInput3D);
  const sheenColor = material.sheenColor === undefined || material.sheenColor === null ? null : colorInputJson(component, material.sheenColor);
  const emissive = material.emissive === undefined || material.emissive === null ? null : colorInputJson(component, material.emissive as ColorInput3D);
  const attenuationColor =
    material.attenuationColor === undefined || material.attenuationColor === null
      ? null
      : colorInputJson(component, material.attenuationColor as ColorInput3D).slice(0, 3);
  const alphaTest =
    material.alphaTest === undefined || material.alphaTest === null
      ? null
      : unit(component, "material alphaTest", material.alphaTest);
  const alphaMode: unknown =
    material.alphaMode === undefined || material.alphaMode === null
      ? null
      : (() => {
          if (!ALPHA_MODES.includes(material.alphaMode)) {
            throw new Error(`${component}: material alphaMode must be one of ${ALPHA_MODES.join(", ")}, got ${String(material.alphaMode)}`);
          }
          return material.alphaMode;
        })();
  const alphaCutoff =
    material.alphaCutoff === undefined || material.alphaCutoff === null
      ? null
      : unit(component, "material alphaCutoff", material.alphaCutoff);
  const blending =
    material.blending === undefined || material.blending === null
      ? null
      : (() => {
          if (material.blending !== "normal" && material.blending !== "additive" && material.blending !== "multiply") {
            throw new Error(
              `${component}: material blending must be normal, additive, or multiply, got ${String(material.blending)}`,
            );
          }
          return material.blending;
        })();
  const raw: Record<string, unknown> = {
    color,
    metalness: optionalFinite(component, "material metalness", material.metalness),
    roughness: optionalFinite(component, "material roughness", material.roughness),
    clearcoat: optionalFinite(component, "material clearcoat", material.clearcoat),
    clearcoatRoughness: optionalFinite(component, "material clearcoatRoughness", material.clearcoatRoughness),
    sheen: optionalFinite(component, "material sheen", material.sheen),
    sheenColor: sheenColor === null ? null : sheenColor.slice(0, 3),
    sheenRoughness: optionalFinite(component, "material sheenRoughness", material.sheenRoughness),
    toonSteps: optionalFinite(component, "material toonSteps", material.toonSteps),
    transmission: optionalFinite(component, "material transmission", material.transmission),
    ior: optionalFinite(component, "material ior", material.ior),
    thickness: optionalFinite(component, "material thickness", material.thickness),
    attenuationColor,
    attenuationDistance:
      material.attenuationDistance === "infinity" ? "infinity" : optionalFinite(component, "material attenuationDistance", material.attenuationDistance),
    anisotropy: optionalFinite(component, "material anisotropy", material.anisotropy),
    anisotropyRotation: optionalFinite(component, "material anisotropyRotation", material.anisotropyRotation),
    iridescence: optionalFinite(component, "material iridescence", material.iridescence),
    iridescenceIor: optionalFinite(component, "material iridescenceIor", material.iridescenceIor),
    iridescenceThickness: optionalFinite(component, "material iridescenceThickness", material.iridescenceThickness),
    iridescenceThicknessMin: optionalFinite(component, "material iridescenceThicknessMin", material.iridescenceThicknessMin),
    specular: optionalFinite(component, "material specular", material.specular),
    specularColor: material.specularColor === undefined || material.specularColor === null ? null : colorInputJson(component, material.specularColor).slice(0, 3),
    dispersion: optionalFinite(component, "material dispersion", material.dispersion),
    emissive: emissive === null ? null : emissive.slice(0, 3),
    opacity: optionalFinite(component, "material opacity", material.opacity),
    alphaMode,
    alphaTest,
    alphaCutoff,
    wireframe: material.wireframe ?? null,
    flatShading: material.flatShading ?? null,
    doubleSided: material.doubleSided ?? null,
    unlit: material.unlit ?? null,
    blending,
    soft: material.soft === undefined || material.soft === null ? null : softDistance(component, "material soft", material.soft),
    depthWrite: material.depthWrite === undefined ? null : boolean(component, "material depthWrite", material.depthWrite),
    colorWrite: material.colorWrite === undefined ? null : boolean(component, "material colorWrite", material.colorWrite),
    polygonOffset:
      material.polygonOffset === undefined ? null : boolean(component, "material polygonOffset", material.polygonOffset),
    polygonOffsetFactor: optionalFinite(component, "material polygonOffsetFactor", material.polygonOffsetFactor),
    polygonOffsetUnits: optionalFinite(component, "material polygonOffsetUnits", material.polygonOffsetUnits),
    dithering: material.dithering === undefined ? null : boolean(component, "material dithering", material.dithering),
    renderOrder:
      material.renderOrder === undefined ? null : integer(component, "material renderOrder", material.renderOrder),
    stencil: stencilJson(component, material.stencil),
    map: textureSourceJson(component, "material map", material.map),
    alphaMap: textureSourceJson(component, "material alphaMap", material.alphaMap),
    lightMap: textureSourceJson(component, "material lightMap", material.lightMap),
    lightMapIntensity: optionalFinite(component, "material lightMapIntensity", material.lightMapIntensity),
    gradientMap: textureSourceJson(component, "material gradientMap", material.gradientMap),
    projection: material.projection ?? null,
    projectionScale: optionalFinite(component, "material projectionScale", material.projectionScale),
    matcap: textureSourceJson(component, "material matcap", material.matcap),
    subsurface: optionalFinite(component, "material subsurface", material.subsurface),
    subsurfaceColor: material.subsurfaceColor === undefined || material.subsurfaceColor === null ? null : colorInputJson(component, material.subsurfaceColor).slice(0, 3),
    emissiveMap: textureSourceJson(component, "material emissiveMap", material.emissiveMap),
    normalMap: textureSourceJson(component, "material normalMap", material.normalMap),
    bumpMap: textureSourceJson(component, "material bumpMap", material.bumpMap),
    bumpScale: optionalFinite(component, "material bumpScale", material.bumpScale),
    roughnessMap: textureSourceJson(component, "material roughnessMap", material.roughnessMap),
    metalRoughMap: textureSourceJson(component, "material metalRoughMap", material.metalRoughMap),
    aoMap: textureSourceJson(component, "material aoMap", material.aoMap),
    ...surfaceMapsJson(component, material),
    emissiveIntensity: optionalFinite(component, "material emissiveIntensity", material.emissiveIntensity),
    emissiveFromColor: optionalFinite(component, "material emissiveFromColor", material.emissiveFromColor),
    shadowCatcher: optionalFinite(component, "material shadowCatcher", material.shadowCatcher),
    clipPlane: clipPlaneJson(component, material.clipPlane),
    clipPlanes: clipPlanesJson(component, "material clipPlanes", material.clipPlanes),
    shader: shaderJson(component, material.shader),
  };
  const compact: Record<string, unknown> = {};
  for (const key in raw) {
    const value = raw[key];
    if (value !== null && value !== undefined) compact[key] = value;
  }
  return compact;
}

function shadowFlags(component: string, props: ShadowFlags3D): { castShadow: boolean; receiveShadow: boolean } {
  const flags = { castShadow: true, receiveShadow: true };
  for (const key of ["castShadow", "receiveShadow"] as const) {
    if (props[key] !== undefined) flags[key] = boolean(component, key, props[key]);
  }
  return flags;
}

function fogJson(component: string, fog: Fog3D | null | undefined): Record<string, unknown> | null {
  if (fog === undefined || fog === null) return null;
  if (typeof fog !== "object" || Array.isArray(fog)) {
    throw new Error(`${component}: fog must be an object`);
  }
  const color = colorInputJson(component, fog.color ?? "#ffffff").slice(0, 3);
  if (fog.type === "linear") {
    return { type: "linear", near: finite(component, "fog near", fog.near), far: finite(component, "fog far", fog.far), color };
  }
  if (fog.type === "exp2") return { type: "exp2", density: finite(component, "fog density", fog.density), color };
  if (fog.type === "height") {
    const density = finite(component, "fog density", fog.density);
    if (density < 0) throw new Error(`${component}: fog density must be 0 or more, got ${density}`);
    const baseY = optionalFinite(component, "fog baseY", fog.baseY) ?? 0;
    const falloff = optionalFinite(component, "fog falloff", fog.falloff) ?? 1;
    if (falloff <= 0) throw new Error(`${component}: fog falloff must be above 0, got ${falloff}`);
    return { type: "height", density, baseY, falloff, color };
  }
  throw new Error(`${component}: fog type must be "linear", "exp2" or "height", got ${String((fog as { type?: unknown }).type)}`);
}

function bloomJson(component: string, bloom: Bloom3D | null | undefined): Record<string, unknown> | null {
  if (bloom === undefined || bloom === null) return null;
  return {
    threshold: optionalFinite(component, "bloom threshold", bloom.threshold),
    intensity: optionalFinite(component, "bloom intensity", bloom.intensity),
    radius: optionalFinite(component, "bloom radius", bloom.radius),
  };
}

function ssaoJson(
  component: string,
  ssao: Ssao3D | boolean | null | undefined,
): Record<string, unknown> | boolean | null {
  if (ssao === undefined || ssao === null || ssao === false) return null;
  if (ssao === true) return true;
  if (typeof ssao !== "object" || Array.isArray(ssao)) {
    throw new Error(`${component}: ssao must be a boolean or an object`);
  }
  const radius = optionalFinite(component, "ssao radius", ssao.radius);
  if (radius !== null && radius <= 0) {
    throw new Error(`${component}: ssao radius must be above 0, got ${radius}`);
  }
  const intensity = optionalFinite(component, "ssao intensity", ssao.intensity);
  if (intensity !== null && intensity < 0) {
    throw new Error(`${component}: ssao intensity must be 0 or more, got ${intensity}`);
  }
  const bias = optionalFinite(component, "ssao bias", ssao.bias);
  if (bias !== null && bias < 0) {
    throw new Error(`${component}: ssao bias must be 0 or more, got ${bias}`);
  }
  return { radius, intensity, bias };
}

function dofJson(
  component: string,
  dof: Dof3D | null | undefined,
  camera: Camera3D | ModelCamera3D,
  size: PictureSize | undefined,
): Record<string, unknown> | null {
  const lens = !("src" in camera) && camera.fStop !== undefined ? camera : undefined;
  if (dof === null) return null;
  if (lens !== undefined && dof?.focusDistance === undefined) {
    throw new Error("dof: camera.fStop needs dof.focusDistance");
  }
  if (dof === undefined) return null;
  const out = {
    focusDistance: optionalFinite(component, "dof focusDistance", dof.focusDistance),
    aperture: optionalFinite(component, "dof aperture", dof.aperture),
    maxBlur: optionalFinite(component, "dof maxBlur", dof.maxBlur),
    blades: optionalFinite(component, "dof blades", dof.blades),
    bladeRotation: optionalFinite(component, "dof bladeRotation", dof.bladeRotation),
    squeeze: optionalFinite(component, "dof squeeze", dof.squeeze),
    samples: optionalFinite(component, "dof samples", dof.samples),
  };
  if (lens === undefined || size === undefined) return out;
  if (out.aperture !== null) throw new Error("dof: give aperture or camera.fStop, not both");
  const focal = positive(component, "camera focalLength", lens.focalLength as number) / 1000;
  const fStop = positive(component, "camera fStop", lens.fStop as number);
  const focus = out.focusDistance as number;
  if (!(focus > focal)) throw new Error("dof: focusDistance must be farther than the focal length");
  const sensorHeight = sensorHeightMm(component, lens, size) / 1000;
  const maxBlur = out.maxBlur ?? DEFAULT_MAX_BLUR;
  out.aperture = maxBlur > 0 ? focal ** 2 / (2 * fStop * (focus - focal) * sensorHeight * maxBlur) : 0;
  return out;
}

function lensJson(component: string, lens: Lens3D | null | undefined): Record<string, unknown> | null {
  if (lens === undefined || lens === null) return null;
  if (lens.type === "panini") return { type: lens.type, amount: finite(component, "lens amount", lens.amount) };
  return {
    type: lens.type,
    k1: optionalFinite(component, "lens k1", lens.type === "radial" ? lens.k1 : undefined),
    k2: optionalFinite(component, "lens k2", lens.type === "radial" ? lens.k2 : undefined),
  };
}

function godRaysJson(component: string, rays: GodRays3D | null | undefined): Record<string, unknown> | null {
  if (rays === undefined || rays === null) return null;
  return {
    position: vec3(component, "godRays position", rays.position),
    intensity: optionalFinite(component, "godRays intensity", rays.intensity),
    decay: optionalFinite(component, "godRays decay", rays.decay),
    samples: optionalFinite(component, "godRays samples", rays.samples),
  };
}

function postJson(component: string, post: PostFx3D | null | undefined): Record<string, unknown> | null {
  if (post === undefined || post === null) return null;
  if (typeof post !== "object" || Array.isArray(post)) {
    throw new Error(`${component}: post must be an object`);
  }
  const grainSeed =
    post.grainSeed === undefined || post.grainSeed === null
      ? null
      : (() => {
          const seed = wholeNumber(finite(component, "post grainSeed", post.grainSeed));
          if (!Number.isInteger(seed) || seed < 0 || seed > 4294967295) {
            throw new Error(`${component}: post grainSeed must be a whole number from 0 to 4294967295, got ${seed}`);
          }
          return seed;
        })();
  const lut =
    post.lut === undefined || post.lut === null
      ? null
      : (() => {
          if (typeof post.lut !== "string" || post.lut === "") {
            throw new Error(`${component}: post lut must be a non-empty string`);
          }
          return post.lut;
        })();
  const lutIntensity =
    post.lutIntensity === undefined || post.lutIntensity === null
      ? null
      : (() => {
          const intensity = finite(component, "post lutIntensity", post.lutIntensity);
          if (intensity < 0 || intensity > 1) {
            throw new Error(`${component}: post lutIntensity must be from 0 to 1, got ${intensity}`);
          }
          return intensity;
        })();
  const halation =
    post.halation === undefined || post.halation === null ? undefined : unit(component, "post halation", post.halation);
  const halationThreshold =
    post.halationThreshold === undefined || post.halationThreshold === null
      ? undefined
      : unit(component, "post halationThreshold", post.halationThreshold);
  const out: Record<string, unknown> = {
    vignette: optionalFinite(component, "post vignette", post.vignette),
    chromaticAberration: optionalFinite(component, "post chromaticAberration", post.chromaticAberration),
    saturation: optionalFinite(component, "post saturation", post.saturation),
    contrast: optionalFinite(component, "post contrast", post.contrast),
    grain: optionalFinite(component, "post grain", post.grain),
    grainSeed,
    lut,
    lutIntensity,
  };
  if (halation !== undefined) out.halation = halation;
  if (halationThreshold !== undefined) out.halationThreshold = halationThreshold;
  if (post.aa !== undefined) {
    if (post.aa !== "none" && post.aa !== "fxaa" && post.aa !== "smaa") {
      throw new Error(`${component}: post aa must be "none", "fxaa", or "smaa", got ${String(post.aa)}`);
    }
    out.aa = post.aa;
  }
  if (post.sharpen !== undefined) out.sharpen = finite(component, "post sharpen", post.sharpen);
  for (const name of ["outline", "halftone", "glitch", "tiltShift", "anamorphicFlare", "ssr"] as const) {
    const value: unknown = post[name];
    if (value !== undefined && (typeof value !== "object" || value === null || Array.isArray(value))) {
      throw new Error(`${component}: post ${name} must be an object of settings, got ${JSON.stringify(value)}`);
    }
  }
  if (post.outline !== undefined) {
    const o: Record<string, unknown> = {};
    if (post.outline.thickness !== undefined) o.thickness = finite(component, "post outline.thickness", post.outline.thickness);
    if (post.outline.color !== undefined) o.color = colorInputJson(component, post.outline.color).slice(0, 3);
    if (post.outline.threshold !== undefined) o.threshold = finite(component, "post outline.threshold", post.outline.threshold);
    out.outline = o;
  }
  if (post.halftone !== undefined) {
    const h: Record<string, unknown> = {};
    if (post.halftone.scale !== undefined) h.scale = finite(component, "post halftone.scale", post.halftone.scale);
    if (post.halftone.angle !== undefined) h.angle = finite(component, "post halftone.angle", post.halftone.angle);
    if (post.halftone.dotSize !== undefined) h.dotSize = finite(component, "post halftone.dotSize", post.halftone.dotSize);
    out.halftone = h;
  }
  if (post.glitch !== undefined) {
    const g: Record<string, unknown> = {};
    if (post.glitch.amount !== undefined) g.amount = finite(component, "post glitch.amount", post.glitch.amount);
    if (post.glitch.seed !== undefined) g.seed = finite(component, "post glitch.seed", post.glitch.seed);
    out.glitch = g;
  }
  if (post.tiltShift !== undefined) {
    const t: Record<string, unknown> = {};
    if (post.tiltShift.focus !== undefined) t.focus = finite(component, "post tiltShift.focus", post.tiltShift.focus);
    if (post.tiltShift.range !== undefined) t.range = finite(component, "post tiltShift.range", post.tiltShift.range);
    if (post.tiltShift.blur !== undefined) t.blur = finite(component, "post tiltShift.blur", post.tiltShift.blur);
    out.tiltShift = t;
  }
  if (post.anamorphicFlare !== undefined) {
    const f: Record<string, unknown> = {};
    if (post.anamorphicFlare.threshold !== undefined) {
      f.threshold = finite(component, "post anamorphicFlare.threshold", post.anamorphicFlare.threshold);
    }
    if (post.anamorphicFlare.intensity !== undefined) {
      f.intensity = finite(component, "post anamorphicFlare.intensity", post.anamorphicFlare.intensity);
    }
    if (post.anamorphicFlare.length !== undefined) {
      f.length = finite(component, "post anamorphicFlare.length", post.anamorphicFlare.length);
    }
    if (post.anamorphicFlare.color !== undefined) {
      f.color = colorInputJson(component, post.anamorphicFlare.color).slice(0, 3);
    }
    out.anamorphicFlare = f;
  }
  if (post.ssr !== undefined) {
    const s: Record<string, unknown> = {};
    if (post.ssr.strength !== undefined) s.strength = finite(component, "post ssr.strength", post.ssr.strength);
    if (post.ssr.maxDistance !== undefined) s.maxDistance = finite(component, "post ssr.maxDistance", post.ssr.maxDistance);
    out.ssr = s;
  }
  if (post.gtao !== undefined) out.gtao = boolean(component, "post gtao", post.gtao);
  return out;
}

function outputJson(component: string, output: Output3D | undefined): Output3D | null {
  if (output === undefined || output === "color") return null;
  if (output === "normal" || output === "objectId") return output;
  if (output?.kind === "depth") {
    const near = finite(component, "output near", output.near);
    const far = finite(component, "output far", output.far);
    if (near < 0 || far <= near) throw new Error(`${component}: output depth needs 0 <= near < far`);
    return { kind: "depth", near, far };
  }
  if (output?.kind === "matte") {
    if (!Array.isArray(output.ids) || output.ids.length === 0) {
      throw new Error(`${component}: output matte needs ids from 1 to 255`);
    }
    return { kind: "matte", ids: output.ids.map((id) => objectIdOf(component, id)) };
  }
  throw new Error(`${component}: output must be color, normal, objectId, depth or matte`);
}

function outputsJson(
  component: string,
  outputs: Record<string, Output3D> | undefined,
): Record<string, Output3D> | null {
  if (outputs === undefined) return null;
  if (typeof outputs !== "object" || outputs === null || Array.isArray(outputs)) {
    throw new Error(`${component}: outputs must be an object of names, like { ink: "normal" }`);
  }
  const named: Record<string, Output3D> = {};
  for (const [name, output] of Object.entries(outputs)) {
    if (name === "color" || !/^[A-Za-z][\w-]*$/.test(name)) {
      throw new Error(
        `${component}: outputs name "${name}" must start with a letter, hold letters, digits, _ and -, and not be color`,
      );
    }
    named[name] = outputJson(`${component} outputs ${name}`, output) ?? "color";
  }
  return named;
}

function qualityJson(component: string, quality: Quality3D | null | undefined): Quality3D | null {
  if (quality === undefined || quality === null) return null;
  if (quality.mode !== "path") throw new Error(`${component}: quality mode must be "path", not "${quality.mode}"`);
  for (const key of Object.keys(quality)) {
    if (!["mode", "samples", "bounces", "seed", "denoise", "caustics"].includes(key)) {
      throw new Error(`${component}: quality takes mode, samples, bounces, seed, denoise and caustics, not "${key}"`);
    }
  }
  const whole = (name: "samples" | "bounces" | "seed", min: number, max: number): number | undefined => {
    const given = quality[name];
    const value = given === undefined ? undefined : wholeNumber(given);
    if (value !== undefined && !(Number.isInteger(value) && value >= min && value <= max)) {
      throw new Error(`${component}: quality ${name} must be from ${min} to ${max}, not ${value}`);
    }
    return value;
  };
  const flag = (name: "denoise" | "caustics"): boolean | undefined => {
    const value: unknown = quality[name];
    if (value !== undefined && typeof value !== "boolean") {
      throw new Error(`${component}: quality ${name} must be true or false`);
    }
    return value;
  };
  return {
    mode: "path",
    samples: whole("samples", 1, 4096),
    bounces: whole("bounces", 1, 16),
    seed: whole("seed", 0, 4294967295),
    denoise: flag("denoise"),
    caustics: flag("caustics"),
  };
}

function motionBlurConfig(
  component: string,
  raw: MotionBlur3D | null | undefined,
): { samples: number; shutterAngle: number } | null {
  if (raw === undefined || raw === null) return null;
  if (typeof raw !== "object" || Array.isArray(raw)) {
    throw new Error(`${component}: motionBlur must be an object`);
  }
  const samples = raw.samples === undefined ? 4 : finite(component, "motionBlur samples", raw.samples);
  if (!Number.isInteger(samples) || samples < 1 || samples > 16) {
    throw new Error(`${component}: motionBlur samples must be a whole number from 1 to 16, got ${samples}`);
  }
  const shutterAngle =
    raw.shutterAngle === undefined ? 180 : finite(component, "motionBlur shutterAngle", raw.shutterAngle);
  if (shutterAngle < 0 || shutterAngle > 360) {
    throw new Error(`${component}: motionBlur shutterAngle must be from 0 to 360, got ${shutterAngle}`);
  }
  return { samples, shutterAngle };
}

function collector(bump: () => void): { collector: Collector; emitters: Emit[] } {
  const emitters: Emit[] = [];
  return {
    collector: {
      add: (emit) => {
        emitters.push(emit);
        bump();
        return () => {
          const index = emitters.indexOf(emit);
          if (index === -1) return;
          emitters.splice(index, 1);
          bump();
        };
      },
      bump,
    },
    emitters,
  };
}

function requireParent(component: string, parent: Collector | null): Collector {
  if (parent === null) throw new Error(`${component} must be placed inside a Scene3D`);
  return parent;
}

const PREVIEW_MAX_SIDE = 960;
const PREVIEW_INLINE_LIMIT = 512 * 1024;
const PREVIEW_CACHE_LIMIT = 48;

export type Preview3dPaths = { entry: string; appDir: string; outDir: string };

type PreviewChild = {
  on: {
    (event: "stdout" | "stderr", handler: (text: string) => void): unknown;
    (event: "exit", handler: (result: { code: number | null; signal?: string | null; error?: string }) => void): unknown;
  };
  write: (text: string) => void;
  kill: () => void;
};

export type Preview3dTransport = {
  spawn: (paths: Preview3dPaths) => Promise<PreviewChild>;
  writeSceneFile: (path: string, content: string) => Promise<void>;
};

type PreviewRequest = {
  id: number;
  slotId: string;
  op: "render" | "bake" | "fracture";
  fields: { width: number; height: number } | { fps: number; frames: number } | null;
  field: "scene" | "specs" | "options";
  json: string;
  paths: Preview3dPaths;
  cancelled: boolean;
  accept: (reply: Record<string, unknown>) => (() => void) | null;
  onError: (message: string) => void;
};

export type Preview3dClient = {
  request: (
    slotId: string,
    json: string,
    width: number,
    height: number,
    paths: Preview3dPaths,
    onDone: (url: string) => void,
    onError: (message: string) => void,
  ) => void;
  bake: (
    slotId: string,
    request: Parameters<LiveBaker>[0],
    paths: Preview3dPaths,
    onDone: Parameters<LiveBaker>[1],
    onError: (message: string) => void,
  ) => void;
  fracture: (options: string, paths: Preview3dPaths, onDone: (pieces: unknown) => void, onError: (message: string) => void) => void;
  cancel: (slotId: string) => void;
  dispose: () => void;
};

function stripLastSegment(path: string): string {
  const trimmed = path.replace(/[\\/]+$/, "");
  const cut = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  if (cut < 0) return "";
  if (cut === 0) return "/";
  return trimmed.slice(0, cut);
}

export function previewPathsFrom(raw: unknown): Preview3dPaths | null {
  if (typeof raw !== "object" || raw === null) return null;
  const record = raw as Record<string, unknown>;
  const entry = typeof record.entry === "string" && record.entry.length > 0 ? record.entry : null;
  if (entry === null) return null;
  const fontsDir = typeof record.fontsDir === "string" && record.fontsDir.length > 0 ? record.fontsDir : null;
  if (fontsDir !== null) {
    const stateDir = stripLastSegment(fontsDir);
    const appDir = stripLastSegment(stateDir);
    if (stateDir.length > 0 && appDir.length > 0) {
      return { entry, appDir, outDir: `${stateDir}/preview-3d` };
    }
  }
  const appDir = stripLastSegment(entry);
  if (appDir.length === 0) return null;
  const base = appDir === "/" ? "" : appDir;
  return { entry, appDir, outDir: `${base}/.supermotion/preview-3d` };
}

function utf8ByteLength(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && i + 1 < text.length) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        i += 1;
      } else bytes += 3;
    } else bytes += 3;
  }
  return bytes;
}

function previewErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function isUnavailableError(error: unknown): boolean {
  const code = (error as { code?: unknown } | null)?.code;
  return code === "ERR_FEATURE_UNAVAILABLE_ON_PLATFORM";
}

function defaultPreviewTransport(): Preview3dTransport {
  return {
    spawn: async (paths) => {
      const process = await import("process");
      return process.spawn(
        "supermotion",
        [
          "preview-3d",
          "--entry",
          paths.entry,
          "--out-dir",
          paths.outDir,
          "--max-side",
          String(PREVIEW_MAX_SIDE),
          "--renderer",
          "auto",
        ],
        { cwd: paths.appDir, stdin: "pipe", lines: true },
      ) as unknown as PreviewChild;
    },
    writeSceneFile: async (path, content) => {
      const fs = await import("fs/promises");
      const dir = stripLastSegment(path);
      if (dir.length > 0) await fs.mkdir(dir, { recursive: true });
      await fs.writeFile(path, content);
    },
  };
}

function previewCacheKey(width: number, height: number, json: string): string {
  let h1 = 0x811c9dc5;
  let h2 = 0x01000193;
  for (let i = 0; i < json.length; i++) {
    const c = json.charCodeAt(i);
    h1 = Math.imul(h1 ^ c, 0x01000193);
    h2 = Math.imul(h2 ^ c, 0x85ebca6b);
  }
  return `${width}x${height}:${json.length}:${(h1 >>> 0).toString(16)}:${(h2 >>> 0).toString(16)}`;
}

export function createPreview3dClient(transport: Preview3dTransport = defaultPreviewTransport()): Preview3dClient {
  const cache = new Map<string, string>();
  const pending = new Map<string, PreviewRequest>();
  let child: PreviewChild | null = null;
  let childPathsKey = "";
  let starting = false;
  let inFlight: PreviewRequest | null = null;
  let nextId = 1;
  let stderrTail = "";
  let permanentError: string | null = null;

  const cacheGet = (key: string): string | undefined => {
    const hit = cache.get(key);
    if (hit === undefined) return undefined;
    cache.delete(key);
    cache.set(key, hit);
    return hit;
  };

  const cacheSet = (key: string, url: string): void => {
    cache.delete(key);
    cache.set(key, url);
    while (cache.size > PREVIEW_CACHE_LIMIT) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      cache.delete(oldest);
    }
  };

  const failAll = (message: string): void => {
    const active = inFlight;
    inFlight = null;
    if (active !== null && !active.cancelled) active.onError(message);
    const queued = [...pending.values()];
    pending.clear();
    for (const item of queued) {
      if (!item.cancelled) item.onError(message);
    }
  };

  const resetChild = (): void => {
    if (child !== null) {
      try {
        child.kill();
      } catch {}
      child = null;
    }
    childPathsKey = "";
    stderrTail = "";
  };

  const handleStdout = (line: string): void => {
    if (inFlight === null) return;
    let reply: Record<string, unknown>;
    try {
      const parsed = JSON.parse(line);
      if (typeof parsed !== "object" || parsed === null) return;
      reply = parsed as Record<string, unknown>;
    } catch {
      return;
    }
    if (reply.id !== inFlight.id) return;
    const req = inFlight;
    inFlight = null;
    const deliver = reply.ok === true ? req.accept(reply) : null;
    if (deliver !== null) {
      if (!req.cancelled) deliver();
    } else if (!req.cancelled) {
      const message = typeof reply.error === "string" ? reply.error : "Scene3D preview failed";
      req.onError(message);
    }
    pump();
  };

  const ensureChild = (paths: Preview3dPaths): void => {
    const key = `${paths.entry}\0${paths.appDir}\0${paths.outDir}`;
    if (child !== null && childPathsKey === key) return;
    if (starting) return;
    if (child !== null) resetChild();
    starting = true;
    stderrTail = "";
    void transport.spawn(paths).then(
      (spawned) => {
        starting = false;
        child = spawned;
        childPathsKey = key;
        spawned.on("stderr", (text) => {
          stderrTail = `${stderrTail}${text}\n`.slice(-1024);
        });
        spawned.on("stdout", handleStdout);
        spawned.on("exit", (result) => {
          if (child !== spawned) return;
          const tail = stderrTail.trim();
          child = null;
          childPathsKey = "";
          stderrTail = "";
          if (inFlight !== null || pending.size > 0) {
            const detail =
              tail || result.error || `supermotion preview-3d exited with code ${String(result.code)}`;
            failAll(`Scene3D preview unavailable: ${detail}`);
          }
        });
        pump();
      },
      (error: unknown) => {
        starting = false;
        const message = `Scene3D preview unavailable: ${previewErrorMessage(error)}`;
        if (isUnavailableError(error)) permanentError = message;
        failAll(message);
      },
    );
  };

  const dispatchRequest = (req: PreviewRequest, proc: PreviewChild): void => {
    const head = { op: req.op, id: req.id, ...req.fields };
    const inline = JSON.stringify({ ...head, [req.field]: req.json });
    if (utf8ByteLength(inline) <= PREVIEW_INLINE_LIMIT) {
      try {
        proc.write(`${inline}\n`);
      } catch (error) {
        inFlight = null;
        if (!req.cancelled) req.onError(`Scene3D preview unavailable: ${previewErrorMessage(error)}`);
        resetChild();
        pump();
      }
      return;
    }
    const file = `${req.paths.outDir}/req-${req.id}.json`;
    void transport.writeSceneFile(file, req.json).then(
      () => {
        if (inFlight !== req || child !== proc) return;
        try {
          proc.write(`${JSON.stringify({ ...head, [`${req.field}File`]: file })}\n`);
        } catch (error) {
          inFlight = null;
          if (!req.cancelled) req.onError(`Scene3D preview unavailable: ${previewErrorMessage(error)}`);
          resetChild();
          pump();
        }
      },
      (error: unknown) => {
        if (inFlight !== req) return;
        inFlight = null;
        if (!req.cancelled) req.onError(`Scene3D preview failed: ${previewErrorMessage(error)}`);
        pump();
      },
    );
  };

  const pump = (): void => {
    if (inFlight !== null || pending.size === 0) return;
    const nextEntry = pending.entries().next().value;
    if (nextEntry === undefined) return;
    const [slotId, req] = nextEntry;
    pending.delete(slotId);
    if (permanentError !== null) {
      if (!req.cancelled) req.onError(permanentError);
      pump();
      return;
    }
    const reqKey = `${req.paths.entry}\0${req.paths.appDir}\0${req.paths.outDir}`;
    if (child === null || childPathsKey !== reqKey) {
      pending.set(slotId, req);
      ensureChild(req.paths);
      return;
    }
    inFlight = req;
    dispatchRequest(req, child);
  };

  const enqueue = (request: Omit<PreviewRequest, "id" | "cancelled">): void => {
    if (permanentError !== null) {
      request.onError(permanentError);
      return;
    }
    pending.delete(request.slotId);
    pending.set(request.slotId, { ...request, id: nextId++, cancelled: false });
    pump();
  };

  return {
    request: (slotId, json, width, height, paths, onDone, onError) => {
      const key = previewCacheKey(width, height, json);
      const hit = cacheGet(key);
      if (hit !== undefined) {
        pending.delete(slotId);
        onDone(hit);
        return;
      }
      enqueue({
        slotId,
        op: "render",
        fields: { width, height },
        field: "scene",
        json,
        paths,
        accept: ({ url }) => {
          if (typeof url !== "string") return null;
          cacheSet(key, url);
          return () => onDone(url);
        },
        onError,
      });
    },
    bake: (slotId, { specs, fps, frames }, paths, onDone, onError) => {
      enqueue({
        slotId,
        op: "bake",
        fields: { fps, frames },
        field: "specs",
        json: specs,
        paths,
        accept: ({ bakes }) =>
          typeof bakes === "object" && bakes !== null ? () => onDone(bakes as Record<string, BakedData>) : null,
        onError,
      });
    },
    fracture: (options, paths, onDone, onError) => {
      enqueue({
        slotId: `f${++nextSceneSlot}`,
        op: "fracture",
        fields: null,
        field: "options",
        json: options,
        paths,
        accept: ({ pieces }) => (Array.isArray(pieces) ? () => onDone(pieces) : null),
        onError,
      });
    },
    cancel: (slotId) => {
      pending.delete(slotId);
      if (inFlight !== null && inFlight.slotId === slotId) inFlight.cancelled = true;
    },
    dispose: () => {
      pending.clear();
      inFlight = null;
      resetChild();
    },
  };
}

let sharedPreviewClient: Preview3dClient | null = null;

function getPreviewClient(): Preview3dClient {
  if (sharedPreviewClient === null) sharedPreviewClient = createPreview3dClient();
  return sharedPreviewClient;
}

function publishedPaths(): Preview3dPaths | null {
  return previewPathsFrom((globalThis as { __superMotionStudioPaths?: unknown }).__superMotionStudioPaths);
}

export function previewBaker(client: () => Preview3dClient = getPreviewClient): LiveBaker {
  return (request, done, failed) => {
    const slotId = `b${++nextSceneSlot}`;
    let cancelled = false;
    const start = (late: boolean): void => {
      if (cancelled) return;
      const paths = publishedPaths();
      if (paths !== null) client().bake(slotId, request, paths, done, failed);
      // why: the dev host renders the window before the entry wrapper publishes __superMotionStudioPaths.
      else if (!late) queueMicrotask(() => start(true));
      else failed("useBake preview needs supermotion preview (no entry path)");
    };
    start(false);
    return () => {
      cancelled = true;
      client().cancel(slotId);
    };
  };
}

export function previewKit(client: () => Preview3dClient = getPreviewClient): LiveKit {
  return (name, args) =>
    new Promise((done, failed) => {
      const refuse = (message: string): void => failed(new Error(message));
      const paths = publishedPaths();
      if (name !== "fracture") refuse(`${name} has no preview`);
      else if (paths === null) refuse("fracture preview needs supermotion preview (no entry path)");
      else client().fracture(JSON.stringify(args), paths, done, refuse);
    });
}

function createSceneDescriptor(
  values: SceneValues,
  emitters: Emit[],
  revision: () => number,
  collectedCanvases?: { current: CanvasTextureEntry[] },
): () => string | string[] {
  const component = "Scene3D";
  const last = ConfigContext().durationInFrames - 1;
  const buildScene = (motionBlur: string): { json: string; canvases: CanvasTextureEntry[] } => {
    const antialias = values.antialias ?? 2;
    if (antialias !== 1 && antialias !== 2 && antialias !== 4) {
      throw new Error(`${component}: antialias must be 1, 2 or 4, got ${antialias}`);
    }
    const environment = environmentValue(component, values.environment);
    const layoutHeight = integer(component, "height", values.height);
    const settings = `"layoutHeight":${layoutHeight},"environment":${JSON.stringify(environment)},"shadows":${Boolean(values.shadows ?? false)},"antialias":${antialias},"toneMapping":${JSON.stringify(values.toneMapping ?? "aces")}`;
    const background = backgroundValue(component, values.background);
    const envIntensity = finite(component, "envIntensity", values.envIntensity ?? 1);
    const exposure = finite(component, "exposure", values.exposure ?? 1);
    const fog = fogJson(component, values.fog);
    const bloom = bloomJson(component, values.bloom);
    const fields = `"background":${JSON.stringify(background)},"envIntensity":${envIntensity},"exposure":${exposure},"fog":${JSON.stringify(fog)},"bloom":${JSON.stringify(bloom)},`;
    const camera = JSON.stringify(cameraJson(component, values.camera, values));
    const envRotation =
      values.envRotation === undefined ? "" : `"envRotation":${finite(component, "envRotation", values.envRotation)},`;
    const backgroundRotation =
      values.backgroundRotation === undefined
        ? ""
        : `"backgroundRotation":${finite(component, "backgroundRotation", values.backgroundRotation)},`;
    const backgroundBlurriness =
      values.backgroundBlurriness === undefined
        ? ""
        : `"backgroundBlurriness":${unit(component, "backgroundBlurriness", values.backgroundBlurriness)},`;
    const colorSpace = outputColorSpaceValue(component, values.outputColorSpace);
    const outputColorSpace = colorSpace === undefined ? "" : `"outputColorSpace":${JSON.stringify(colorSpace)},`;
    const shadowType = shadowMapTypeValue(component, values.shadowMapType);
    const shadowMapType = shadowType === undefined ? "" : `"shadowMapType":${JSON.stringify(shadowType)},`;
    const clipPlanesList =
      values.clipPlanes === undefined ? null : clipPlanesJson(component, "clipPlanes", values.clipPlanes);
    const clipPlanes = clipPlanesList === null ? "" : `"clipPlanes":${JSON.stringify(clipPlanesList)},`;
    const ssao = `"ssao":${JSON.stringify(ssaoJson(component, values.ssao))},`;
    const lensDof = dofJson(component, values.dof, values.camera, values);
    const dof = values.dof === undefined ? "" : `"dof":${JSON.stringify(lensDof)},`;
    const godRays =
      values.godRays === undefined ? "" : `"godRays":${JSON.stringify(godRaysJson(component, values.godRays))},`;
    const lens = values.lens === undefined ? "" : `"lens":${JSON.stringify(lensJson(component, values.lens))},`;
    const post = values.post === undefined ? "" : `"post":${JSON.stringify(postJson(component, values.post))},`;
    const picture = outputJson(component, values.output);
    const output = picture === null ? "" : `"output":${JSON.stringify(picture)},`;
    const named = outputsJson(component, values.outputs);
    const outputs = named === null ? "" : `"outputs":${JSON.stringify(named)},`;
    const traced = qualityJson(component, values.quality);
    const quality = traced === null ? "" : `"quality":${JSON.stringify(traced)},`;
    const lights: string[] = [];
    const objects: string[] = [];
    const previousCollector = activeCanvasCollector;
    const canvasMap = new Map<string, CanvasTextureEntry>();
    activeCanvasCollector = canvasMap;
    try {
      for (let i = 0; i < emitters.length; i++) emitters[i](IDENTITY, lights, objects, UNGROUPED);
    } finally {
      activeCanvasCollector = previousCollector;
    }
    const canvases = [...canvasMap.values()].sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
    return {
      json: `{"camera":${camera},${envRotation}${backgroundRotation}${backgroundBlurriness}${outputColorSpace}${shadowMapType}${clipPlanes}${ssao}${dof}${godRays}${lens}${post}${output}${outputs}${quality}${motionBlur}${fields}${settings},"lights":[${lights.join(",")}],"objects":[${objects.join(",")}]}` ,
      canvases,
    };
  };
  return (): string | string[] => {
    void revision();
    const mb = motionBlurConfig(component, values.motionBlur);
    if (mb === null || mb.samples === 1 || mb.shutterAngle === 0) {
      const built = buildScene("");
      if (collectedCanvases !== undefined) collectedCanvases.current = built.canvases;
      return built.json;
    }
    const mbField = `"motionBlur":${JSON.stringify(mb)},`;
    const blurred = (): { json: string; canvases: CanvasTextureEntry[] } => buildScene(mbField);
    const frame = rootFrame.frame();
    // why: an nsh memo first read inside a sub-frame would keep no dependency on the frame and never run again.
    const wholeBuilt = blurred();
    const whole = wholeBuilt.json;
    if (collectedCanvases !== undefined) collectedCanvases.current = wholeBuilt.canvases;
    const wholeOnError = (): string => {
      try {
        return blurred().json;
      } catch {
        return whole;
      }
    };
    const shutter = mb.shutterAngle / 360;
    const subframes: string[] = [];
    let prevOffset: number | null = null;
    let prevJson = "";
    sampledFrame = frame;
    try {
      for (let i = 0; i < mb.samples; i++) {
        const offset = ((i + 0.5) / mb.samples - 0.5) * shutter;
        const clamped = last > 0 ? Math.min(Math.max(offset, -frame), last - frame) : offset;
        let json: string;
        if (clamped === 0) {
          json = whole;
        } else if (clamped === prevOffset) {
          json = prevJson;
        } else {
          json = withSubframe(clamped, wholeOnError);
          prevOffset = clamped;
          prevJson = json;
        }
        subframes.push(json);
      }
    } finally {
      sampledFrame = null;
    }
    return subframes.every((json) => json === whole) ? whole : [whole, ...subframes];
  };
}

function previewScene3D(props: Scene3DProps, size: () => SceneSize): JSX.Element {
  const values = current<SceneValues>(props);
  const revision = signal(0);
  let generation = 0;
  const bump = (): void => {
    generation += 1;
    revision.set(generation);
  };
  const { collector: root, emitters } = collector(bump);
  const described = computed(createSceneDescriptor(values, emitters, revision));
  const description = (): string => {
    const raw = described();
    return typeof raw === "string" ? raw : raw[0];
  };
  const main = previewPicture(description, size, size);
  const outputs: SceneOutputs = {
    known: () => outputNames(values.outputs),
    size,
    picture: (of, style) =>
      previewPicture(
        () => {
          const { outputs: named, ...scene } = JSON.parse(description());
          return JSON.stringify({ ...scene, output: named[of()] });
        },
        size,
        style,
      ),
  };
  return (
    <SceneFrame root={root} outputs={outputs} layered={values.outputs !== undefined} picture={() => main}>
      {props.children}
    </SceneFrame>
  );
}

function SceneFrame(props: {
  root: Collector;
  outputs: SceneOutputs;
  layered: boolean;
  picture: () => JSX.Element;
  children?: JSX.Element;
}): JSX.Element {
  if (untracked(() => props.layered)) {
    return (
      <Scene3DContext.Provider value={props.root}>
        <SceneOutputsContext.Provider value={props.outputs}>
          <View style={props.outputs.size()}>
            {props.picture()}
            {props.children}
          </View>
        </SceneOutputsContext.Provider>
      </Scene3DContext.Provider>
    );
  }
  return (
    <Scene3DContext.Provider value={props.root}>
      <SceneOutputsContext.Provider value={props.outputs}>
        {props.children}
        {props.picture()}
      </SceneOutputsContext.Provider>
    </Scene3DContext.Provider>
  );
}

function previewPicture(description: () => string, size: () => SceneSize, style: () => ViewStyle): JSX.Element {
  const imageUrl = signal("");
  const error = signal<string | null>(null);
  const pathsReady = signal(0);
  const slotId = `s${++nextSceneSlot}`;
  let disposed = false;
  let checkedLatePaths = false;
  const client = getPreviewClient();
  cleanup(() => {
    disposed = true;
    client.cancel(slotId);
  });
  effect(() => {
    void pathsReady();
    let json: string;
    try {
      json = description();
    } catch (caught) {
      error.set(previewErrorMessage(caught));
      imageUrl.set("");
      return;
    }
    const paths = publishedPaths();
    if (paths === null) {
      if (!checkedLatePaths) {
        checkedLatePaths = true;
        // why: the dev host renders the window before the entry wrapper publishes __superMotionStudioPaths.
        queueMicrotask(() => {
          if (disposed) return;
          pathsReady.set(1);
        });
        return;
      }
      error.set("Scene3D preview needs supermotion preview (no entry path)");
      imageUrl.set("");
      return;
    }
    const { width, height } = size();
    client.request(
      slotId,
      json,
      width,
      height,
      paths,
      (url) => {
        if (disposed) return;
        error.set(null);
        imageUrl.set(url);
      },
      (message) => {
        if (disposed) return;
        imageUrl.set("");
        error.set(message);
      },
    );
  });
  const side = (): number => Math.min(size().width, size().height);
  const fontSize = (): number => Math.max(12, Math.round(side() * 0.045));
  const pad = (): number => Math.max(8, Math.round(side() * 0.05));
  return (
    <View style={{ ...style(), overflow: "hidden" }}>
      {() => {
        const message = error();
        if (message !== null) {
          return (
            <View
              testID="scene3d-preview-error"
              style={{
                flex: 1,
                backgroundColor: "#141016",
                justifyContent: "center",
                alignItems: "center",
                padding: pad(),
              }}
            >
              <Text style={{ color: "#fb7185", fontSize: fontSize(), textAlign: "center" }}>{message}</Text>
            </View>
          );
        }
        const url = imageUrl();
        if (url === "") {
          return (
            <View
              testID="scene3d-preview-loading"
              style={{ flex: 1, backgroundColor: "#0f141c", justifyContent: "center", alignItems: "center", padding: pad() }}
            >
              <Text style={{ color: "#94a3b8", fontSize: fontSize(), textAlign: "center" }}>Rendering 3D preview…</Text>
            </View>
          );
        }
        return <Image testID="scene3d-preview-image" src={url} style={{ ...size(), objectFit: "fill" }} />;
      }}
    </View>
  );
}

function outputNames(outputs: Record<string, Output3D> | undefined): string[] {
  return Object.keys(outputs ?? {});
}

export function Scene3D(props: Scene3DProps): JSX.Element {
  const component = "Scene3D";
  const values = current<SceneValues>(props);
  const size = (): SceneSize => {
    const width = integer(component, "width", values.width);
    const height = integer(component, "height", values.height);
    if (width < 1 || height < 1) throw new Error(`${component}: width and height must be at least 1`);
    return { width, height };
  };
  size();
  if (isPreview()) return previewScene3D(props, size);
  if (isLive()) return <View style={size()} />;
  if (isAudioPass()) {
    const noop: Collector = { add: () => () => {}, bump: () => {} };
    const silent: SceneOutputs = {
      known: () => outputNames(values.outputs),
      size,
      picture: (_, style) => <View style={style()} />,
    };
    return (
      <SceneFrame root={noop} outputs={silent} layered={values.outputs !== undefined} picture={() => <View style={size()} />}>
        {props.children}
      </SceneFrame>
    );
  }
  const revision = signal(0);
  let generation = 0;
  const bump = (): void => {
    generation += 1;
    revision.set(generation);
  };
  const { collector: root, emitters } = collector(bump);
  const collectedCanvases: { current: CanvasTextureEntry[] } = { current: [] };
  const canvases = signal<CanvasTextureEntry[]>([]);
  const description = computed(createSceneDescriptor(values, emitters, revision, collectedCanvases));
  const source = signal("");
  const slotId = `s${++nextSceneSlot}`;
  let rev = 0;
  let lastPayload: string | string[] | null = null;
  let lastCanvases: CanvasTextureEntry[] = [];
  cleanup(() => send("supermotion:three-scene-drop", { id: slotId }));
  effect(() => {
    const payload = description();
    const nextCanvases = collectedCanvases.current;
    if (!sameCanvasList(lastCanvases, nextCanvases)) {
      lastCanvases = nextCanvases;
      canvases.set(nextCanvases);
    }
    let changed = false;
    if (typeof payload === "string") {
      changed = payload !== lastPayload;
    } else if (!Array.isArray(lastPayload) || payload.length !== lastPayload.length) {
      changed = true;
    } else {
      for (let i = 0; i < payload.length; i++) {
        if (payload[i] !== lastPayload[i]) {
          changed = true;
          break;
        }
      }
    }
    if (changed) {
      lastPayload = payload;
      rev += 1;
      if (typeof payload === "string") {
        send("supermotion:three-scene", { id: slotId, scene: payload });
      } else {
        send("supermotion:three-scene", { id: slotId, scenes: payload });
      }
    }
    const { width, height } = size();
    source.set(`asset:/.supermotion-3d/${slotId}_${rev}/${width}x${height}`);
  });
  const layered = values.outputs !== undefined;
  const named = (name: string): string => (source() === "" ? "" : `${source()}/${name}`);
  const outputs: SceneOutputs = {
    known: () => outputNames(values.outputs),
    size,
    picture: (of, style) => <Image src={named(of())} style={style()} />,
  };
  const picture = (): JSX.Element => (
    <>
      {() =>
        canvases().map((entry) => (
          <View
            nativeID={`supermotion-3d-canvas:${entry.name}`}
            style={{ position: "absolute", left: 0, top: 0, width: 0, height: 0, overflow: "hidden" }}
          >
            <Canvas style={{ width: entry.width, height: entry.height }} draw={entry.draw} />
          </View>
        ))
      }
      <Image src={layered ? named("color") : source()} style={size()} />
    </>
  );
  return (
    <SceneFrame root={root} outputs={outputs} layered={layered} picture={picture}>
      {props.children}
    </SceneFrame>
  );
}

export function SceneOutput(props: SceneOutputProps): JSX.Element {
  const component = "SceneOutput";
  const outputs = SceneOutputsContext();
  if (outputs === null) throw new Error(`${component} must be placed inside a Scene3D`);
  const of = (): string => {
    const name = read(props.of);
    const known = outputs.known();
    if (known.includes(name)) return name;
    const has = known.length === 0 ? "it names none in outputs" : `only ${known.join(", ")}`;
    throw new Error(`${component}: the Scene3D has no output "${name}", ${has}`);
  };
  of();
  return outputs.picture(of, () => ({ position: "absolute", left: 0, top: 0, ...outputs.size(), ...read(props.style) }));
}

type Part = () => string | null;

function objectIdOf(component: string, value: number | undefined): number {
  if (value === undefined) return 0;
  if (!Number.isInteger(value) || value < 1 || value > 255) {
    throw new Error(`${component}: objectId must be a whole number from 1 to 255, got ${value}`);
  }
  return value;
}

function groupNames(component: string, prop: string, value: string | string[] | undefined): string[] | null {
  if (value === undefined) return null;
  const names = typeof value === "string" ? [value] : value;
  if (!Array.isArray(names) || names.some((name) => typeof name !== "string" || name === "")) {
    throw new Error(`${component}: ${prop} must be a name or a list of names`);
  }
  return names;
}

function audienceJson(
  component: string,
  values: { only?: string | string[]; except?: string | string[] },
): Record<string, string[]> {
  const only = groupNames(component, "only", values.only);
  const except = groupNames(component, "except", values.except);
  if (only !== null && except !== null) throw new Error(`${component}: give only or except, not both`);
  if (only !== null) return { only };
  return except === null ? {} : { except };
}

function lightGroupJson(component: string, value: string | string[] | undefined): string | null {
  const names = groupNames(component, "lightGroup", value);
  return names === null ? null : JSON.stringify(names);
}

function cutValue(component: string, cut: Cut3D): Record<string, unknown> {
  return cutJson(cut, {
    material: (material) => materialJson(component, material),
    matrix: (place) => localMatrix(component, place),
  });
}

let activeDeform = "";

function bending(component: string, values: Bent3D, to: Collector): Collector {
  if (isAudioPass()) return to;
  const readCage = cageReader(component);
  const readSteps = reactive(() => {
    const steps = deformJson(values.deform, readCage);
    return steps === null ? "" : JSON.stringify(steps);
  });
  const bent = (emit: Emit): Emit => (world, lights, objects, inherited, watching = "") => {
    const steps = readSteps();
    if (steps === "") return emit(world, lights, objects, inherited, watching);
    const outer = activeDeform;
    const firstLight = lights.length;
    activeDeform = `{"matrix":${formatMatrix(world)},"steps":${steps}}${outer === "" ? "" : `,${outer}`}`;
    try {
      emit(world, lights, objects, inherited, watching);
      for (let i = firstLight; i < lights.length; i++) {
        if (!lights[i].includes('"deform":[')) lights[i] = `${lights[i].slice(0, -1)},"deform":[${activeDeform}]}`;
      }
    } finally {
      activeDeform = outer;
    }
  };
  return { bump: to.bump, add: (emit) => to.add(bent(emit)) };
}

const MAX_INLINE_LIST = 1024;
let nextStoredList = 0;
let nextStoredOutline = 0;

function storedList(): (json: string) => string {
  let lastJson = "";
  let lastId = "";
  return (json) => {
    if (json.length <= MAX_INLINE_LIST || isPreview()) return json;
    if (json !== lastJson) {
      lastJson = json;
      nextStoredList += 1;
      lastId = `a${nextStoredList}`;
      send("supermotion:three-list", { id: lastId, values: json });
    }
    return `{"stored":"${lastId}"}`;
  };
}

function storedOutline(): (json: string) => string {
  let lastJson = "";
  let lastId = "";
  return (json) => {
    if (isPreview()) return `"contours":${json}`;
    if (json !== lastJson) {
      lastJson = json;
      nextStoredOutline += 1;
      lastId = `o${nextStoredOutline}`;
      send("supermotion:three-outline", { id: lastId, contours: json });
    }
    return `"outline":{"stored":"${lastId}"}`;
  };
}

function watchJson(component: string, watch: string | Watch3D | undefined): string {
  if (watch === undefined) return "";
  const given: Watch3D = typeof watch === "string" ? { name: watch } : watch;
  if (typeof given.name !== "string" || given.name === "") {
    throw new Error(`${component}: watch needs a name, got ${JSON.stringify(watch)}`);
  }
  const { name, node, frames } = given;
  const limits: Record<string, number> = {};
  for (const key of ["visible", "inside", "size", "light"] as const) {
    const value = given[key];
    if (value !== undefined) limits[key] = unit(component, `watch ${key}`, value);
  }
  const ranges = frames === undefined ? undefined : ((Array.isArray(frames[0]) ? frames : [frames]) as number[][]);
  for (const range of ranges ?? []) {
    const whole = range.length === 2 && range.every((frame) => Number.isInteger(frame) && frame >= 0);
    if (!whole || range[0] > range[1]) {
      throw new Error(`${component}: watch frames must be [first, last] or a list of them, got ${JSON.stringify(frames)}`);
    }
  }
  return JSON.stringify({ name, node, ...limits, frames: ranges }).slice(0, -1);
}

function watchTag(watch: string, inherited: string, world: Matrix): string {
  if (watch === "") return inherited;
  const own = `${watch},"front":${formatVec3([world[8], world[9], world[10]])}}`;
  return inherited === "" ? own : `${inherited},${own}`;
}

function nodeGroupJson(component: string, { node, nodeScale }: NodeGroup3D): string {
  if (node !== undefined) return JSON.stringify({ kind: "nodeGroup", node, nodeScale }).slice(0, -1);
  if (nodeScale !== undefined) throw new Error(`${component}: nodeScale needs node`);
  return "";
}

function heldJson(emitters: Emit[], world: Matrix, inherited: Inherited, watching: string): string {
  const lights: string[] = [];
  const objects: string[] = [];
  for (const emit of emitters) emit(world, lights, objects, inherited, watching);
  return `"lights":[${lights.join(",")}],"objects":[${objects.join(",")}]`;
}

function addObject(
  component: string,
  values: { objectId?: number; lightGroup?: string | string[] } & Shaped3D & Watched3D,
  local: () => Matrix,
  parts: Part[],
  pieces?: () => Piece[] | null | undefined,
  children: Emit[] = [],
): null {
  const parent = requireParent(component, Scene3DContext());
  if (isAudioPass()) return null;
  const readLocal = reactive(local);
  const readId = reactive(() => objectIdOf(component, values.objectId));
  const readGroup = reactive(() => lightGroupJson(component, values.lightGroup));
  const readWatch = reactive(() => watchJson(component, values.watch));
  const readParts = parts.map(reactive);
  const readBody = reactive(() => {
    const fields: string[] = [];
    for (const part of readParts) {
      const json = part();
      if (json === null) return null;
      fields.push(json);
    }
    return fields.join(",");
  });
  const readCut = reactive(() => (values.cut ? `,"cut":${JSON.stringify(cutValue(component, values.cut))}` : ""));
  const readPieces = pieces === undefined ? undefined : reactive(pieces);
  let cachedWorld: Matrix | null = null;
  let cachedLocal: Matrix | null = null;
  let cachedBody = "";
  let cachedId = 0;
  let cachedGroup: string | null = null;
  let cachedCut = "";
  let cachedDeform = "";
  let cachedWatch = "";
  let cachedWatching = "";
  let cachedHeld = "";
  let cachedPieces: Piece[] | undefined;
  let cachedJson = "";
  const remove = bending(component, values, parent).add((world, _lights, objects, inherited, watching = "") => {
    const body = readBody();
    if (body === null) return;
    const cut = readCut();
    const matrix = readLocal();
    const id = readId() || inherited.objectId;
    const group = readGroup() ?? inherited.lightGroup;
    const watch = readWatch();
    const list = readPieces?.();
    if (list === null) return;
    const held = children.length === 0 ? "" : `,"children":{${heldJson(children, IDENTITY, { objectId: id, lightGroup: group }, "")}}`;
    const watchChanged = watch !== cachedWatch || watching !== cachedWatching;
    const reshaped = cut !== cachedCut || activeDeform !== cachedDeform;
    if (
      reshaped ||
      world !== cachedWorld ||
      matrix !== cachedLocal ||
      body !== cachedBody ||
      id !== cachedId ||
      group !== cachedGroup ||
      watchChanged ||
      held !== cachedHeld ||
      list !== cachedPieces
    ) {
      cachedCut = cut;
      cachedDeform = activeDeform;
      cachedWorld = world;
      cachedLocal = matrix;
      cachedBody = body;
      cachedId = id;
      cachedGroup = group;
      cachedWatch = watch;
      cachedWatching = watching;
      cachedHeld = held;
      cachedPieces = list;
      const deform = activeDeform === "" ? "" : `,"deform":[${activeDeform}]`;
      const groupTag = group === null ? "" : `,"lightGroup":${group}`;
      const placed = multiply(world, matrix);
      const watched = watchTag(watch, watching, placed);
      const watchField = watched === "" ? "" : `,"watch":[${watched}]`;
      const tag = `${id === 0 ? "" : `,"objectId":${id}`}${groupTag}${watchField}${cut}${deform}${held}`;
      const origin = cut === "" ? "" : `,"origin":${formatMatrix(placed)}`;
      cachedJson =
        list === undefined
          ? `{${body},"matrix":${formatMatrix(placed)}${tag}}`
          : list.map((piece) => `{${piece.fields},${body},"matrix":${formatMatrix(multiply(placed, piece.matrix))}${tag}${origin}}`).join(",");
    }
    if (cachedJson !== "") objects.push(cachedJson);
  });
  cleanup(remove);
  return null;
}

function shadowPart(component: string, values: ShadowFlags3D): string {
  const flags = shadowFlags(component, values);
  return `"castShadow":${flags.castShadow},"receiveShadow":${flags.receiveShadow}`;
}

function materialPart(component: string, values: { material?: Material3D }): string {
  return `"material":${JSON.stringify(materialJson(component, values.material))}`;
}

function solidParts(component: string, values: Solid3D): Part[] {
  return [
    () => `"instances":${instancesJsonString(component, values.instances)}`,
    () => materialPart(component, values),
    () => shadowPart(component, values),
  ];
}

function primitiveJson(component: string, values: { geometry?: Geometry; args?: number[]; src?: string }): string {
  const { geometry, src } = values;
  if ((geometry !== undefined) === (src !== undefined)) {
    throw new Error(`${component}: give exactly one of geometry or src`);
  }
  if (geometry !== undefined && !GEOMETRIES.includes(geometry)) {
    throw new Error(`${component}: unknown geometry "${geometry}"; use one of ${GEOMETRIES.join(", ")}`);
  }
  const args = (values.args ?? []).map((value) => finite(component, "args", value));
  return `"geometry":${JSON.stringify(geometry ?? null)},"args":${JSON.stringify(args)},"src":${JSON.stringify(src ?? null)}`;
}

export type ModelInfo3D = {
  readonly clips: readonly { readonly name: string | null; readonly duration: number; readonly stride: number | null }[];
  readonly variants: readonly string[];
  readonly cameras: readonly (Required<Omit<Camera3D, "orthoHeight">> & {
    readonly name: string | null;
    readonly orthoHeight: number | null;
  })[];
  readonly lights: readonly (string | null)[];
  readonly materials: readonly string[];
  readonly nodes: readonly string[];
  readonly morphs: readonly string[];
  readonly rig: readonly { readonly name: string; readonly parent: string | null; readonly position: Vec3 }[];
  readonly parts: number;
  readonly vertices: number;
  readonly triangles: number;
  readonly bounds: { readonly min: Vec3; readonly max: Vec3 };
};

const EMPTY_MODEL: ModelInfo3D = {
  clips: [],
  variants: [],
  cameras: [],
  lights: [],
  materials: [],
  nodes: [],
  morphs: [],
  rig: [],
  parts: 0,
  vertices: 0,
  triangles: 0,
  bounds: { min: [0, 0, 0], max: [0, 0, 0] },
};

export function useModelInfo(src: string): () => ModelInfo3D {
  if (typeof src !== "string" || src.length === 0) {
    throw new Error(`useModelInfo: src must be a non-empty string, got ${JSON.stringify(src)}`);
  }
  return useKit<ModelInfo3D>("model-info", { src }, EMPTY_MODEL);
}

export type ModelPosing3D = ModelPose3D &
  Pick<Transform3D, "position" | "rotation" | "scale"> &
  Pick<MeshValues, "reach" | "lookAt" | "floor">;

export type ModelNodes3D = Readonly<Record<string, number[] | undefined>>;

const NO_NODES: ModelNodes3D = {};

export function useModelPose(src: string, posing: Value<ModelPosing3D> = {}): () => ModelNodes3D {
  const component = "useModelPose";
  if (typeof src !== "string" || src.length === 0) {
    throw new Error(`${component}: src must be a non-empty string, got ${JSON.stringify(src)}`);
  }
  const args = (): Record<string, unknown> => {
    const given = read(posing);
    const matrix = localMatrix(component, given);
    return { src, posing: { ...modelPose(component, given), ...solveJson(component, given), matrix } };
  };
  return useKitLive<ModelNodes3D>("model-pose", args, NO_NODES);
}

const MODEL_ONLY = [
  "reach",
  "lookAt",
  "floor",
  "morphWeights",
  "materialOverrides",
  "nodeOverrides",
  "nodes",
  "animation",
  "animations",
  "animationTime",
  "animationLoop",
  "variant",
  "lights",
  "hide",
  "only",
  "poseStep",
] as const;

function refuseModelProps(component: string, values: Partial<Record<(typeof MODEL_ONLY)[number], unknown>>): void {
  const given = MODEL_ONLY.filter((name) => values[name] !== undefined && values[name] !== null && values[name] !== false);
  if (given.length === 0) return;
  throw new Error(`${component}: ${given.join(", ")} ${given.length === 1 ? "needs" : "need"} a model file (src); a geometry has no named parts, nodes or clips`);
}

function bakedNodesJson(
  component: string,
  nodes: BakedNodes3D,
  find: (name: string) => BakedData | null,
  frame: () => number,
): Record<string, unknown> | null {
  const bake = find(nodes.baked);
  if (bake === null) return null;
  const { rig } = nodes;
  const holds = (track: string) =>
    rig === undefined ? track === "nodes" || track.endsWith(".nodes") : track === `${rig}.nodes`;
  const tracks = bake.tracks.filter((track) => track.type === "pose" && holds(track.name));
  if (tracks.length !== 1) {
    const why = tracks.length === 0 ? `has no nodes${rig === undefined ? "" : ` of a rig "${rig}"`}` : "has several rigs; name one with nodes.rig";
    throw new Error(`${component}: the bake "${nodes.baked}" ${why}`);
  }
  return { key: bake.key, track: tracks[0].name, at: finite(component, "nodes.at", nodes.at ?? frame()) };
}

export function Mesh(props: MeshProps): JSX.Element {
  const component = "Mesh";
  const values = current<MeshValues>(props);
  const findBake = bakeFinder(component);
  const frame = FrameContext().frame;
  const { collector: inner, emitters } = collector(requireParent(component, Scene3DContext()).bump);
  const shape: Part = () => {
    const src = values.src;
    const primitive = primitiveJson(component, values);
    const colors = JSON.stringify(colorListJson(component, "colors", values.colors));
    if (src === undefined) {
      refuseModelProps(component, values);
      return `"kind":"mesh","component":"Mesh",${primitive},"colors":${colors}`;
    }
    const materials = JSON.stringify(materialOverridesJson(component, values.materialOverrides));
    const variant = values.variant === undefined ? null : modelName(component, "variant", "variant", values.variant);
    const look = `"variant":${JSON.stringify(variant)},"lights":${modelLights(component, values.lights)}`;
    return `"kind":"model","component":"Mesh",${primitive},"colors":${colors},"materialOverrides":${materials},${look}`;
  };
  const pose: Part = () => {
    const baked = values.baked;
    if (baked === null) return null;
    const pose = values.src === undefined ? {} : modelPose(component, values);
    const weights = values.src === undefined ? undefined : values.morphWeights;
    if (weights !== undefined) pose.morphWeights = morphWeightsJson(component, weights);
    if (values.decals !== undefined) pose.decals = decalsJson(component, values.decals);
    if (values.subdivide !== undefined) pose.subdivide = finite(component, "subdivide", values.subdivide);
    if (values.fur !== undefined) pose.fur = furJson(component, values.fur);
    if (values.src !== undefined && values.nodes !== undefined) {
      pose.nodes = bakedNodesJson(component, values.nodes, findBake, frame);
    }
    if (values.src !== undefined) Object.assign(pose, solveJson(component, values), { hide: values.hide, only: values.only });
    if (values.poseStep !== undefined) pose.poseStep = poseStepJson(component, values.poseStep);
    const json = JSON.stringify({ nodeOverrides: null, ...pose }).slice(1, -1);
    if (baked === undefined) return json;
    const { key, track, item } = baked;
    const at = finite(component, "baked.at", baked.at);
    const from = baked.from === undefined ? undefined : vec3(component, "baked.from", baked.from);
    return `${json},"baked":${JSON.stringify({ key, track, item: finite(component, "baked.item", item), at, from })}`;
  };
  const parts = [shape, pose, ...solidParts(component, values)];
  addObject(component, values, () => localMatrix(component, values), parts, undefined, emitters);
  if (!("children" in props)) return null;
  return <Scene3DContext.Provider value={inner}>{props.children}</Scene3DContext.Provider>;
}

export function Lathe3D(props: Lathe3DProps): null {
  const component = "Lathe3D";
  const values = current(props);
  const shape: Part = () => {
    const { segments, phiLength } = values;
    const segmentCount = segments === undefined ? null : integer(component, "segments", segments);
    const phiStart = optionalFinite(component, "phiStart", values.phiStart);
    const sweep = phiLength === undefined ? null : positive(component, "phiLength", phiLength);
    if (!Array.isArray(values.points)) {
      throw new Error(`${component}: points must be an array of [radius, y] pairs`);
    }
    const points = values.points.map((p) => vec2(component, "points", p));
    const colors = colorListJson(component, "colors", values.colors);
    return `"kind":"lathe","component":"Lathe3D","segments":${segmentCount},"phiStart":${phiStart},"phiLength":${sweep},"points":${JSON.stringify(points)},"colors":${JSON.stringify(colors)}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [shape, ...solidParts(component, values)]);
}

export function Ring3D(props: Ring3DProps): null {
  const component = "Ring3D";
  const values = current(props);
  const shape: Part = () => {
    const { outerRadius, segments } = values;
    const inner = optionalFinite(component, "innerRadius", values.innerRadius);
    const outer = outerRadius === undefined ? null : positive(component, "outerRadius", outerRadius);
    const segmentCount = segments === undefined ? null : integer(component, "segments", segments);
    return `"kind":"ring","component":"Ring3D","innerRadius":${inner},"outerRadius":${outer},"segments":${segmentCount}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [shape, ...solidParts(component, values)]);
}

export function Polygon3D(props: Polygon3DProps): null {
  const component = "Polygon3D";
  const values = current(props);
  const shape: Part = () => {
    if (!Array.isArray(values.points)) {
      throw new Error(`${component}: points must be an array of [x, y] pairs`);
    }
    return `"kind":"polygon","component":"Polygon3D","points":${JSON.stringify(values.points.map((p) => vec2(component, "points", p)))}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [shape, ...solidParts(component, values)]);
}

function radiusJson(component: string, radius: number | number[]): number | number[] {
  if (!Array.isArray(radius)) return positive(component, "radius", radius);
  if (!radius.every((r) => Number.isFinite(r) && r >= 0) || !radius.some((r) => r > 0)) {
    throw new Error(`${component}: radius values must be 0 or above, one above 0`);
  }
  return radius;
}

function drawJson(component: string, draw: Draw3D): Draw3D {
  const ends = Array.isArray(draw) ? draw : [draw];
  if (ends.length !== (Array.isArray(draw) ? 2 : 1) || !ends.every((end) => end >= 0 && end <= 1)) {
    throw new Error(`${component}: draw must be within 0..1`);
  }
  return draw;
}

function drawPart(component: string, draw: Draw3D | undefined): string {
  return draw === undefined ? "" : `,"draw":${JSON.stringify(drawJson(component, draw))}`;
}

export function Tube3D(props: Tube3DProps): null {
  const component = "Tube3D";
  const values = current(props);
  const shape: Part = () => {
    const { tubularSegments, radialSegments } = values;
    const radius = JSON.stringify(radiusJson(component, values.radius));
    const trim = `${drawPart(component, values.draw)}${values.caps ? `,"caps":true` : ""}`;
    const tubular = tubularSegments === undefined ? null : integer(component, "tubularSegments", tubularSegments);
    const radial = radialSegments === undefined ? null : integer(component, "radialSegments", radialSegments);
    if (!Array.isArray(values.path)) {
      throw new Error(`${component}: path must be an array of [x, y, z] points`);
    }
    const path = values.path.map((p) => vec3(component, "path", p));
    return `"kind":"tube","component":"Tube3D","radius":${radius},"tubularSegments":${tubular},"radialSegments":${radial},"closed":${values.closed ?? false},"path":${JSON.stringify(path)}${trim}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [shape, ...solidParts(component, values)]);
}

export function Extrude3D(props: Extrude3DProps): null {
  const component = "Extrude3D";
  const values = current(props);
  const store = storedOutline();
  const shape: Part = () => {
    const { bevelSegments } = values;
    const depth = positive(component, "depth", values.depth);
    const bevelSize = optionalFinite(component, "bevelSize", values.bevelSize);
    const bevels = bevelSegments === undefined ? null : integer(component, "bevelSegments", bevelSegments);
    if (!Array.isArray(values.contours)) {
      throw new Error(`${component}: contours must be an array of point rings`);
    }
    const contours = values.contours.map((ring) => {
      if (!Array.isArray(ring)) {
        throw new Error(`${component}: contours must be an array of point rings`);
      }
      return ring.flatMap((p) => vec2(component, "contours", p));
    });
    return `"kind":"extrude","component":"Extrude3D","depth":${depth},"bevelSize":${bevelSize},"bevelSegments":${bevels},${store(JSON.stringify(contours))}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [shape, ...solidParts(component, values)]);
}

function sdfColorJson(component: string, color: SdfColor3D | undefined): Record<string, unknown> | null {
  if (color === undefined) return null;
  if (typeof color === "string" || Array.isArray(color)) {
    return { type: "solid", color: colorInputJson(component, color).slice(0, 3) };
  }
  switch (color.type) {
    case "solid":
      return { type: "solid", color: colorInputJson(component, color.color).slice(0, 3) };
    case "linear":
      return {
        type: "linear",
        from: vec3(component, "linear color from", color.from),
        to: vec3(component, "linear color to", color.to),
        stops: color.stops.map(([offset, c]) => [finite(component, "stop offset", offset), colorInputJson(component, c).slice(0, 3)]),
      };
    case "radial":
      return {
        type: "radial",
        center: vec3(component, "radial color center", color.center),
        radius: positive(component, "radial color radius", color.radius),
        stops: color.stops.map(([offset, c]) => [finite(component, "stop offset", offset), colorInputJson(component, c).slice(0, 3)]),
      };
    case "polar":
      return {
        type: "polar",
        center: color.center === undefined ? [0, 0] : vec2(component, "polar color center", color.center),
        angleOffset: finite(component, "polar color angleOffset", color.angleOffset ?? 0),
        stops: color.stops.map(([offset, c]) => [finite(component, "stop offset", offset), colorInputJson(component, c).slice(0, 3)]),
      };
    case "zones":
      return {
        type: "zones",
        base: colorInputJson(component, color.base).slice(0, 3),
        zones: color.zones.map((z) => ({
          position: vec3(component, "zone position", z.position),
          radius: positive(component, "zone radius", z.radius),
          color: colorInputJson(component, z.color).slice(0, 3),
          sharpness: z.sharpness === undefined ? 2 : positive(component, "zone sharpness", z.sharpness),
        })),
      };
    default:
      throw new Error(`${component}: unknown SDF color type`);
  }
}

function sdfNodeJson(component: string, node: SdfNode3D): Record<string, unknown> {
  if (node === null || typeof node !== "object" || Array.isArray(node)) {
    throw new Error(`${component}: node must be an SDF node object`);
  }
  const color = sdfColorJson(component, node.color);
  switch (node.op) {
    case "sphere":
      return { op: "sphere", radius: positive(component, "sphere radius", node.radius), color };
    case "box": {
      const size: Vec3 =
        typeof node.size === "number"
          ? [positive(component, "box size", node.size), positive(component, "box size", node.size), positive(component, "box size", node.size)]
          : vec3(component, "box size", node.size);
      return { op: "box", size, radius: optionalFinite(component, "box radius", node.radius) ?? 0, color };
    }
    case "capsule":
      return {
        op: "capsule",
        from: vec3(component, "capsule from", node.from),
        to: vec3(component, "capsule to", node.to),
        radius: positive(component, "capsule radius", node.radius),
        color,
      };
    case "torus":
      return {
        op: "torus",
        major: positive(component, "torus major", node.major),
        minor: positive(component, "torus minor", node.minor),
        color,
      };
    case "cylinder":
      return {
        op: "cylinder",
        radius: positive(component, "cylinder radius", node.radius),
        height: positive(component, "cylinder height", node.height),
        bevel: optionalFinite(component, "cylinder bevel", node.bevel) ?? 0,
        color,
      };
    case "ellipsoid":
      return { op: "ellipsoid", radii: vec3(component, "ellipsoid radii", node.radii), color };
    case "extrudeSvg":
      return {
        op: "extrudeSvg",
        path: node.path,
        depth: positive(component, "extrudeSvg depth", node.depth),
        bevel: optionalFinite(component, "extrudeSvg bevel", node.bevel) ?? 0,
        dome: optionalFinite(component, "extrudeSvg dome", node.dome) ?? 0,
        scale: node.scale === undefined ? 1 : positive(component, "extrudeSvg scale", node.scale),
        normalize: node.normalize ?? true,
        color,
      };
    case "extrudePolygon":
      return {
        op: "extrudePolygon",
        points: node.points.map((p) => vec2(component, "extrudePolygon points", p)),
        holes:
          node.holes === undefined
            ? []
            : node.holes.map((hole) =>
                Array.isArray(hole) && Array.isArray(hole[0])
                  ? (hole as Vec2[]).flatMap((p) => vec2(component, "extrudePolygon holes", p))
                  : hole,
              ),
        depth: positive(component, "extrudePolygon depth", node.depth),
        bevel: optionalFinite(component, "extrudePolygon bevel", node.bevel) ?? 0,
        dome: optionalFinite(component, "extrudePolygon dome", node.dome) ?? 0,
        color,
      };
    case "transform":
      return {
        op: "transform",
        translate: node.translate === undefined ? [0, 0, 0] : vec3(component, "transform translate", node.translate),
        rotate: node.rotate === undefined ? [0, 0, 0] : vec3(component, "transform rotate", node.rotate),
        scale: scale3(component, node.scale),
        child: sdfNodeJson(component, node.child),
        color,
      };
    case "twist":
      return {
        op: "twist",
        axis: node.axis,
        angle: finite(component, "twist angle", node.angle),
        child: sdfNodeJson(component, node.child),
        color,
      };
    case "round":
      return {
        op: "round",
        radius: finite(component, "round radius", node.radius),
        child: sdfNodeJson(component, node.child),
        color,
      };
    case "union": {
      const smooth = optionalFinite(component, "union smooth", node.smooth) ?? 0;
      const colorBlend = optionalFinite(component, "union colorBlend", node.colorBlend);
      return {
        op: "union",
        children: node.children.map((c) => sdfNodeJson(component, c)),
        smooth,
        colorBlend: colorBlend === null ? smooth : colorBlend,
        color,
      };
    }
    case "subtract":
      return {
        op: "subtract",
        base: sdfNodeJson(component, node.base),
        cut: sdfNodeJson(component, node.cut),
        smooth: optionalFinite(component, "subtract smooth", node.smooth) ?? 0,
        color,
      };
    case "intersect": {
      const smooth = optionalFinite(component, "intersect smooth", node.smooth) ?? 0;
      const colorBlend = optionalFinite(component, "intersect colorBlend", node.colorBlend);
      return {
        op: "intersect",
        a: sdfNodeJson(component, node.a),
        b: sdfNodeJson(component, node.b),
        smooth,
        colorBlend: colorBlend === null ? smooth : colorBlend,
        color,
      };
    }
    case "morph":
      return {
        op: "morph",
        from: sdfNodeJson(component, node.from),
        to: sdfNodeJson(component, node.to),
        t: finite(component, "morph t", node.t),
        bulge: optionalFinite(component, "morph bulge", node.bulge) ?? 0,
        colorBlend: optionalFinite(component, "morph colorBlend", node.colorBlend) ?? 0.14,
        color,
      };
    default:
      throw new Error(`${component}: unknown SDF op "${String((node as { op?: unknown }).op)}"`);
  }
}

export const sdf = {
  sphere: (radius: number, color?: SdfColor3D): SdfNode3D => ({ op: "sphere", radius, color }),
  box: (size: Vec3 | number, opts?: { radius?: number; color?: SdfColor3D }): SdfNode3D => ({
    op: "box",
    size,
    radius: opts?.radius,
    color: opts?.color,
  }),
  capsule: (from: Vec3, to: Vec3, radius: number, color?: SdfColor3D): SdfNode3D => ({
    op: "capsule",
    from,
    to,
    radius,
    color,
  }),
  torus: (major: number, minor: number, color?: SdfColor3D): SdfNode3D => ({ op: "torus", major, minor, color }),
  cylinder: (radius: number, height: number, opts?: { bevel?: number; color?: SdfColor3D }): SdfNode3D => ({
    op: "cylinder",
    radius,
    height,
    bevel: opts?.bevel,
    color: opts?.color,
  }),
  ellipsoid: (radii: Vec3, color?: SdfColor3D): SdfNode3D => ({ op: "ellipsoid", radii, color }),
  extrudeSvg: (
    path: string,
    opts: { depth: number; bevel?: number; dome?: number; scale?: number; normalize?: boolean; color?: SdfColor3D },
  ): SdfNode3D => ({ op: "extrudeSvg", path, ...opts }),
  extrudePolygon: (
    points: Vec2[],
    opts: { holes?: Vec2[][]; depth: number; bevel?: number; dome?: number; color?: SdfColor3D },
  ): SdfNode3D => ({ op: "extrudePolygon", points, ...opts }),
  transform: (
    child: SdfNode3D,
    opts: { translate?: Vec3; rotate?: Vec3; scale?: number | Vec3; color?: SdfColor3D },
  ): SdfNode3D => ({ op: "transform", child, ...opts }),
  twist: (child: SdfNode3D, axis: "x" | "y" | "z", angle: number, color?: SdfColor3D): SdfNode3D => ({
    op: "twist",
    axis,
    angle,
    child,
    color,
  }),
  round: (child: SdfNode3D, radius: number, color?: SdfColor3D): SdfNode3D => ({ op: "round", radius, child, color }),
  union: (children: SdfNode3D[], opts?: { smooth?: number; colorBlend?: number; color?: SdfColor3D }): SdfNode3D => ({
    op: "union",
    children,
    smooth: opts?.smooth,
    colorBlend: opts?.colorBlend,
    color: opts?.color,
  }),
  subtract: (base: SdfNode3D, cut: SdfNode3D, opts?: { smooth?: number; color?: SdfColor3D }): SdfNode3D => ({
    op: "subtract",
    base,
    cut,
    smooth: opts?.smooth,
    color: opts?.color,
  }),
  intersect: (
    a: SdfNode3D,
    b: SdfNode3D,
    opts?: { smooth?: number; colorBlend?: number; color?: SdfColor3D },
  ): SdfNode3D => ({ op: "intersect", a, b, smooth: opts?.smooth, colorBlend: opts?.colorBlend, color: opts?.color }),
  morph: (
    from: SdfNode3D,
    to: SdfNode3D,
    t: number,
    opts?: { bulge?: number; colorBlend?: number; color?: SdfColor3D },
  ): SdfNode3D => ({ op: "morph", from, to, t, bulge: opts?.bulge, colorBlend: opts?.colorBlend, color: opts?.color }),
  linear: (from: Vec3, to: Vec3, stops: SdfColorStop3D[]): SdfColor3D => ({ type: "linear", from, to, stops }),
  radial: (center: Vec3, radius: number, stops: SdfColorStop3D[]): SdfColor3D => ({ type: "radial", center, radius, stops }),
  polar: (stops: SdfColorStop3D[], opts?: { center?: Vec2; angleOffset?: number }): SdfColor3D => ({
    type: "polar",
    center: opts?.center,
    angleOffset: opts?.angleOffset,
    stops,
  }),
  zones: (base: ColorInput3D, zones: SdfColorZone3D[]): SdfColor3D => ({ type: "zones", base, zones }),
};

export function Sdf3D(props: Sdf3DProps): null {
  const component = "Sdf3D";
  const values = current(props);
  const shape: Part = () => {
    const node = sdfNodeJson(component, values.node);
    const res = values.resolution === undefined ? null : integer(component, "resolution", values.resolution);
    const bounds =
      values.bounds === undefined ? null : [vec3(component, "bounds min", values.bounds[0]), vec3(component, "bounds max", values.bounds[1])];
    return `"kind":"sdf","component":"Sdf3D","node":${JSON.stringify(node)},"resolution":${res},"bounds":${JSON.stringify(bounds)}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [shape, ...solidParts(component, values)]);
}

export function CustomMesh3D(props: CustomMesh3DProps): null {
  const component = "CustomMesh3D";
  const values = current(props);
  const stores = {
    positions: storedList(),
    indices: storedList(),
    normals: storedList(),
    uvs: storedList(),
    colors: storedList(),
  };
  const list = <T,>(name: keyof typeof stores, items: T[] | undefined, check: (item: T) => unknown): string =>
    `"${name}":${items === undefined ? "null" : stores[name](JSON.stringify(items.map(check)))}`;
  return addObject(component, values, () => localMatrix(component, values), [
    () => {
      const positions = values.positions;
      if (positions === null) return null;
      const json =
        positions !== undefined && "baked" in positions
          ? `"positions":${bakedPointsJson(component, positions)}`
          : list("positions", positions, (p) => vec3(component, "positions", p));
      return `"kind":"custom","component":"CustomMesh3D",${json}`;
    },
    () => {
      const indices = values.indices;
      if (indices && "baked" in indices) return `"indices":${JSON.stringify(indices)}`;
      return list("indices", indices ?? undefined, (i) => integer(component, "indices", i));
    },
    () => list("normals", values.normals, (n) => vec3(component, "normals", n)),
    () => list("uvs", values.uvs, (uv) => vec2(component, "uvs", uv)),
    () => `"colors":${stores.colors(JSON.stringify(colorListJson(component, "colors", values.colors)))}`,
    ...solidParts(component, values),
  ]);
}

export function Group3D(props: GroupProps): JSX.Element {
  const component = "Group3D";
  const parent = requireParent(component, Scene3DContext());
  const values = current<GroupValues>(props);
  const { collector: inner, emitters } = collector(parent.bump);
  if (!isAudioPass()) {
    const readLocal = reactive(() => localMatrix(component, values));
    let cachedWorld: Matrix | null = null;
    let cachedLocal: Matrix | null = null;
    let cachedMatrix: Matrix = IDENTITY;
    const readId = reactive(() => objectIdOf(component, values.objectId));
    const readGroup = reactive(() => lightGroupJson(component, values.lightGroup));
    const readWatch = reactive(() => watchJson(component, values.watch));
    const readNode = reactive(() => nodeGroupJson(component, values));
    const remove = parent.add((world, lights, objects, inherited, watching = "") => {
      const local = readLocal();
      const node = readNode();
      const base = node === "" ? world : IDENTITY;
      if (base !== cachedWorld || local !== cachedLocal) {
        cachedWorld = base;
        cachedLocal = local;
        cachedMatrix = multiply(base, local);
      }
      const own = { objectId: readId() || inherited.objectId, lightGroup: readGroup() ?? inherited.lightGroup };
      const watched = watchTag(readWatch(), node === "" ? watching : "", cachedMatrix);
      if (node !== "") {
        const held = heldJson(emitters, cachedMatrix, own, watched);
        const outer = watching === "" ? "" : `,"watch":[${watching}]`;
        objects.push(`${node},"matrix":${formatMatrix(world)}${outer},${held}}`);
        return;
      }
      for (let i = 0; i < emitters.length; i++) {
        emitters[i](cachedMatrix, lights, objects, own, watched);
      }
    });
    cleanup(remove);
  }
  return <Scene3DContext.Provider value={bending(component, values, inner)}>{props.children}</Scene3DContext.Provider>;
}

export function Light(props: LightProps): null {
  const component = "Light";
  const parent = requireParent(component, Scene3DContext());
  if (isAudioPass()) return null;
  const values = current(props);
  const readBody = reactive(() => {
    const { type, groundColor, shadowMapSize, shadowBias, penumbra, distance, castShadow } = values;
    if (!LIGHT_TYPES.includes(type)) throw new Error(`${component}: unknown type "${type}"`);
    const color = colorInputJson(component, values.color ?? "#ffffff").slice(0, 3);
    const ground = groundColor === undefined ? null : colorInputJson(component, groundColor).slice(0, 3);
    const intensity = finite(component, "intensity", values.intensity ?? 1);
    const cone = finite(component, "angle", values.cone ?? values.angle ?? 30);
    const mapSize = shadowMapSize === undefined ? null : integer(component, "shadowMapSize", shadowMapSize);
    const softness = optionalFinite(component, "shadowSoftness", values.shadowSoftness);
    const strength = optionalFinite(component, "shadowStrength", values.shadowStrength);
    const radius = optionalFinite(component, "shadowRadius", values.shadowRadius);
    if (radius !== null && radius < 0) throw new Error(`${component}: shadowRadius must be 0 or above, got ${radius}`);
    const bounds = optionalFinite(component, "shadowBounds", values.shadowBounds);
    const casts = castShadow === undefined ? null : boolean(component, "castShadow", castShadow);
    let body = `"type":${JSON.stringify(type)},"color":${JSON.stringify(color)},"groundColor":${JSON.stringify(ground)},"intensity":${intensity},"cone":${cone},"shadowMapSize":${mapSize},"shadowSoftness":${softness},"shadowStrength":${strength},"shadowRadius":${radius},"shadowBounds":${bounds},"castShadow":${casts}`;
    if (type === "rectArea") {
      body += `,"width":${positive(component, "width", values.width ?? 1)},"height":${positive(component, "height", values.height ?? 1)}`;
    }
    if (shadowBias !== undefined) {
      const bias = finite(component, "shadowBias", shadowBias);
      if (bias < 0) throw new Error(`${component}: shadowBias must be 0 or above, got ${bias}`);
      body += `,"shadowBias":${bias}`;
    }
    if (values.shadowSamples !== undefined) body += `,"shadowSamples":${shadowSampleCount(component, values.shadowSamples)}`;
    const shadowExtra = shadowExtraJson(component, values);
    for (const [key, val] of Object.entries(shadowExtra)) body += `,"${key}":${JSON.stringify(val)}`;
    if (penumbra !== undefined) body += `,"penumbra":${unit(component, "penumbra", penumbra)}`;
    if (distance !== undefined) body += `,"distance":${positive(component, "distance", distance)}`;
    if (values.map !== undefined) body += `,"map":${JSON.stringify(textureSourceJson(component, "map", values.map))}`;
    if (values.mapTime !== undefined) body += `,"mapTime":${finite(component, "mapTime", values.mapTime)}`;
    for (const [key, names] of Object.entries(audienceJson(component, values))) body += `,"${key}":${JSON.stringify(names)}`;
    return body;
  });
  const readAim = reactive(() => {
    const { type, position, target } = values;
    const above: Vec3 = type === "hemisphere" ? [0, 1, 0] : [0, 5, 0];
    return {
      area: type === "rectArea",
      position: position === undefined ? above : vec3(component, "position", position),
      target: target === undefined ? ([0, 0, 0] as Vec3) : vec3(component, "target", target),
    };
  });
  let cachedWorld: Matrix | null = null;
  let cachedAim: ReturnType<typeof readAim> | null = null;
  let cachedBody = "";
  let cachedJson = "";
  const remove = parent.add((world, lights) => {
    const body = readBody();
    const aim = readAim();
    if (world !== cachedWorld || aim !== cachedAim || body !== cachedBody) {
      const position = world === IDENTITY ? aim.position : transformPoint(world, aim.position);
      const target = world === IDENTITY ? aim.target : transformPoint(world, aim.target);
      if (aim.area && Math.hypot(target[0] - position[0], target[1] - position[1], target[2] - position[2]) < 1e-6) {
        throw new Error(`${component}: rectArea position and target must not coincide`);
      }
      cachedWorld = world;
      cachedAim = aim;
      cachedBody = body;
      cachedJson = `{${body},"position":${formatVec3(position)},"target":${formatVec3(target)}}`;
    }
    lights.push(cachedJson);
  });
  cleanup(remove);
  return null;
}

const MAX_SURFACE_STEPS = 512;

function surfaceSteps(component: string, given = 32): number {
  const steps = wholeNumber(given);
  if (!Number.isInteger(steps) || steps < 1 || steps > MAX_SURFACE_STEPS) {
    throw new Error(`${component}: steps must be a whole number from 1 to ${MAX_SURFACE_STEPS}, got ${steps}`);
  }
  return steps;
}

function surfacePoints(
  component: string,
  fn: (u: number, v: number) => Vec3,
  uRange: [number, number] = [0, 1],
  vRange: [number, number] = [0, 1],
  steps: number,
): number[] {
  const [u0, u1] = vec2(component, "u", uRange);
  const [v0, v1] = vec2(component, "v", vRange);
  const points: number[] = [];
  for (let row = 0; row <= steps; row++) {
    for (let column = 0; column <= steps; column++) {
      const u = u0 + ((u1 - u0) * column) / steps;
      const v = v0 + ((v1 - v0) * row) / steps;
      const p = vec3(component, "fn result", fn(u, v));
      points.push(p[0], p[1], p[2]);
    }
  }
  return points;
}

export type ScatterSource3D =
  | { src: string }
  | { geometry: Geometry; args?: number[] }
  | { fn: (u: number, v: number) => Vec3; u?: [number, number]; v?: [number, number]; steps?: number };

export type ScatterOptions3D = {
  count: number;
  seed?: string | number;
  distance?: number;
  density?: { scale: number; seed?: string | number };
  upright?: boolean;
  scale?: [number, number];
};

export type Scatter3D = { readonly instances: Instances3D; readonly positions: readonly Vec3[] };

export function useScatter(source: ScatterSource3D, options: ScatterOptions3D): () => Scatter3D {
  const component = "useScatter";
  const { count, seed = 0, distance, density, upright = false, scale = [1, 1] } = options;
  if (!Number.isInteger(count) || count < 0 || count > 10000) {
    throw new Error(`${component}: count must be a whole number from 0 to 10000, got ${count}`);
  }
  const [small, large] = vec2(component, "scale", scale);
  if (!(small > 0 && large >= small)) {
    throw new Error(`${component}: scale must be [smallest, largest] above 0, got ${JSON.stringify(scale)}`);
  }
  let shape: Record<string, unknown>;
  if ("fn" in source) {
    const steps = surfaceSteps(component, source.steps);
    shape = { columns: steps + 1, points: surfacePoints(component, source.fn, source.u, source.v, steps) };
  } else {
    shape = JSON.parse(`{${primitiveJson(component, source)}}`) as Record<string, unknown>;
  }
  const args = {
    ...shape,
    count,
    seed: hashSeed(seed),
    distance: distance === undefined ? null : positive(component, "distance", distance),
    density:
      density === undefined
        ? null
        : { scale: positive(component, "density.scale", density.scale), seed: hashSeed(density.seed ?? 0) },
    upright,
    scale: [small, large],
  };
  const answer = useKit<{ matrices: number[][]; positions: Vec3[] }>("scatter", args, { matrices: [], positions: [] });
  return () => {
    const { matrices, positions } = answer();
    return { instances: { matrices }, positions };
  };
}

export type ImageGrid = {
  readonly columns: number;
  readonly rows: number;
  readonly values: readonly number[];
  readonly colors: readonly string[];
};

export function useImageGrid(src: string, options: { columns: number; rows: number }): () => ImageGrid {
  const component = "useImageGrid";
  if (typeof src !== "string" || src.length === 0) {
    throw new Error(`${component}: src must be a non-empty string, got ${JSON.stringify(src)}`);
  }
  const { columns, rows } = options;
  for (const [name, side] of Object.entries({ columns, rows })) {
    if (!Number.isInteger(side) || side < 1 || side > 256) {
      throw new Error(`${component}: ${name} must be a whole number from 1 to 256, got ${side}`);
    }
  }
  const answer = useKit<Pick<ImageGrid, "values" | "colors">>("image-grid", { src, columns, rows }, { values: [], colors: [] });
  return () => ({ columns, rows, ...answer() });
}

export function gridSample(grid: ImageGrid, u: number, v: number): number {
  const place = (t: number, cells: number) => {
    const at = Math.min(1, Math.max(0, finite("gridSample", "u and v", t))) * (cells - 1);
    const low = Math.floor(at);
    return { low, high: Math.min(cells - 1, low + 1), mix: at - low };
  };
  const x = place(u, grid.columns);
  const y = place(v, grid.rows);
  const value = (column: number, row: number) => grid.values[row * grid.columns + column] ?? 0;
  const along = (row: number) => value(x.low, row) * (1 - x.mix) + value(x.high, row) * x.mix;
  return along(y.low) * (1 - y.mix) + along(y.high) * y.mix;
}

export function voxelInstances(grid: ImageGrid, options: { height?: number } = {}): Instances3D {
  const component = "voxelInstances";
  const height = finite(component, "height", options.height ?? 1);
  if (height < 1) throw new Error(`${component}: height must be 1 or above, got ${height}`);
  const matrices: number[][] = [];
  const colors: string[] = [];
  grid.colors.forEach((color, index) => {
    if (color.length === 9 && color.endsWith("00")) return;
    const tall = 1 + grid.values[index]! * (height - 1);
    const x = (index % grid.columns) - (grid.columns - 1) / 2;
    const z = Math.floor(index / grid.columns) - (grid.rows - 1) / 2;
    matrices.push([1, 0, 0, 0, 0, tall, 0, 0, 0, 0, 1, 0, x, tall / 2, z, 1]);
    colors.push(color);
  });
  if (matrices.length > 10000) {
    throw new Error(`${component}: a scene holds 10000 blocks, got ${matrices.length}; use fewer columns or rows`);
  }
  return { matrices, colors };
}

export function Surface3D(props: Surface3DProps): null {
  const component = "Surface3D";
  const values = current<SurfaceValues>(props);
  const store = storedList();
  const shape: Part = () => {
    const fn = props.fn;
    if (typeof fn !== "function") {
      throw new Error(`${component}: fn must be a function (u, v) => [x, y, z]`);
    }
    const steps = surfaceSteps(component, values.steps);
    const points = surfacePoints(component, fn, values.u, values.v, steps);
    return `"kind":"surface","component":"Surface3D","columns":${steps + 1},"rows":${steps + 1},"points":${store(JSON.stringify(points))}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [
    shape,
    () => `"colorBy":${JSON.stringify(values.colorBy ?? "none")}`,
    () => materialPart(component, values),
    () => shadowPart(component, values),
  ]);
}

function waterFields(component: string, values: WaterValues): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  if (values.size !== undefined) out.size = spriteSize(component, values.size);
  for (const prop of ["segments", "waves", "height", "wavelength", "direction", "foam", "seed", "time"] as const) {
    const value = values[prop];
    if (value !== undefined) out[prop] = finite(component, prop, value);
  }
  return out;
}

export function Fluid3D(props: Fluid3DProps): null {
  if (isAudioPass()) return null;
  const component = "Fluid3D";
  const bake = useBake(props.baked);
  const values = current(props);
  const frame = FrameContext().frame;
  const shape: Part = () => {
    const points = bake.points(values.of, values.at ?? frame());
    if (points === null) return null;
    return `"kind":"fluid","component":"Fluid3D","positions":${bakedPointsJson(component, points)}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [shape, ...solidParts(component, values)]);
}

export function Water3D(props: Water3DProps): null {
  const component = "Water3D";
  const values = current<Solid3D & WaterValues>(props);
  const shape: Part = () => JSON.stringify({ kind: "water", component, ...waterFields(component, values) }).slice(1, -1);
  return addObject(component, values, () => localMatrix(component, values), [shape, ...solidParts(component, values)]);
}

function volumeLightJson(component: string, light: VolumeLight3D): boolean | number | Record<string, unknown> {
  if (typeof light === "boolean") return light;
  if (typeof light === "number") return finite(component, "light", light);
  if (typeof light !== "object" || light === null || Array.isArray(light)) {
    throw new Error(`${component}: light must be true, false, a number or an object, got ${JSON.stringify(light)}`);
  }
  const out: Record<string, unknown> = { ...audienceJson(component, light) };
  if (light.intensity !== undefined) out.intensity = finite(component, "light intensity", light.intensity);
  if (light.castShadow !== undefined) out.castShadow = boolean(component, "light castShadow", light.castShadow);
  return out;
}

function volumeFields(component: string, kind: unknown, values: VolumeValues): Record<string, unknown> {
  if (kind !== "cloud" && kind !== "smoke" && kind !== "fire") {
    throw new Error(`${component}: kind must be cloud, smoke or fire, got ${JSON.stringify(kind)}`);
  }
  const out: Record<string, unknown> = { type: kind };
  if (values.size !== undefined) {
    out.size =
      typeof values.size === "number"
        ? [values.size, values.size, values.size].map((side) => positive(component, "size", side))
        : vec3(component, "size", values.size);
  }
  for (const prop of ["density", "seed", "time", "steps", "glow"] as const) {
    const value = values[prop];
    if (value !== undefined) out[prop] = finite(component, prop, value);
  }
  if (values.color !== undefined) out.color = colorInputJson(component, values.color).slice(0, 3);
  if (values.colors !== undefined) {
    out.colors = colorListJson(component, "colors", values.colors)?.map((color) => color.slice(0, 3));
  }
  if (values.light !== undefined) out.light = volumeLightJson(component, values.light);
  return out;
}

export function Volume3D(props: Volume3DProps): null {
  const component = "Volume3D";
  const values = current<VolumeValues & { kind: VolumeKind3D; position?: Vec3; rotation?: Vec3; scale?: number | Vec3 }>(props);
  const shape: Part = () =>
    JSON.stringify({ kind: "volume", component, ...volumeFields(component, values.kind, values) }).slice(1, -1);
  return addObject(component, {}, () => localMatrix(component, values), [shape]);
}

function strokeJson(component: string, values: { width?: number; color?: ColorInput3D }): string {
  const width = positive(component, "width", values.width ?? 0.05);
  return `"width":${width},"color":${JSON.stringify(colorInputJson(component, values.color ?? "#ffffff"))}`;
}

function lineExtraJson(
  component: string,
  values: {
    closed?: boolean;
    dashSize?: number;
    gapSize?: number;
    dashScale?: number;
    dashOffset?: number;
    colors?: ColorInput3D[];
  },
  forceClosed?: boolean,
  expectedColors?: number,
): string {
  let out = "";
  const closed = forceClosed ?? values.closed;
  if (closed !== undefined) out += `,"closed":${boolean(component, "closed", closed)}`;
  if (values.dashSize !== undefined) out += `,"dashSize":${finite(component, "dashSize", values.dashSize)}`;
  if (values.gapSize !== undefined) out += `,"gapSize":${finite(component, "gapSize", values.gapSize)}`;
  if (values.dashScale !== undefined) out += `,"dashScale":${finite(component, "dashScale", values.dashScale)}`;
  if (values.dashOffset !== undefined) out += `,"dashOffset":${finite(component, "dashOffset", values.dashOffset)}`;
  const colors = colorListJson(component, "colors", values.colors);
  if (colors !== null) {
    if (expectedColors !== undefined && colors.length !== expectedColors) {
      throw new Error(`${component}: colors must have ${expectedColors} entries to match points, got ${colors.length}`);
    }
    out += `,"colors":${JSON.stringify(colors)}`;
  }
  return out;
}

function lineObject(component: string, props: Line3DProps, forceClosed?: boolean): null {
  const values = current(props);
  return addObject(component, values, () => localMatrix(component, values), [
    () => {
      const points = values.points;
      if (!Array.isArray(points) || points.length < 2) throw new Error(`${component}: points needs at least two points`);
      return `"kind":"line","component":"${component}","points":${JSON.stringify(points.flatMap((point) => vec3(component, "point", point)))}${drawPart(component, values.draw)}${lineExtraJson(component, values, forceClosed, points.length)}`;
    },
    () => strokeJson(component, values),
  ]);
}

export function Line3D(props: Line3DProps): null {
  return lineObject("Line3D", props);
}

export function LineLoop3D(props: Omit<Line3DProps, "closed">): null {
  return lineObject("LineLoop3D", props, true);
}

function lineSegmentsObject(component: string, props: LineSegments3DProps): null {
  const values = current(props);
  return addObject(component, values, () => localMatrix(component, values), [
    () => {
      const segments = flattenSegments(component, values.segments);
      return `"kind":"lineSegments","component":"${component}","segments":${JSON.stringify(segments)}${lineExtraJson(component, values, undefined, values.segments.length * 2)}`;
    },
    () => strokeJson(component, values),
  ]);
}

export function LineSegments3D(props: LineSegments3DProps): null {
  return lineSegmentsObject("LineSegments3D", props);
}

export function LightProbe3D(props: LightProbe3DProps): null {
  const component = "LightProbe3D";
  const values = current(props);
  return addObject(component, values, () => IDENTITY, [
    () => {
      const sh = lightProbeShJson(component, values.sh);
      const intensity = finite(component, "intensity", values.intensity ?? 1);
      return `"kind":"lightProbe","component":"${component}","sh":${JSON.stringify(sh)},"intensity":${intensity}`;
    },
  ]);
}

export function ContactShadows3D(props: ContactShadows3DProps): null {
  const component = "ContactShadows3D";
  const values = current(props);
  const shadow: Part = () => {
    const size = values.size ?? 4;
    const [width, depth] = (typeof size === "number" ? [size, size] : vec2(component, "size", size)).map((side) =>
      positive(component, "size", side),
    );
    const height = positive(component, "height", values.height ?? 2);
    const blur = finite(component, "blur", values.blur ?? 0.4);
    if (blur < 0) throw new Error(`${component}: blur must be 0 or more, got ${blur}`);
    const opacity = unit(component, "opacity", values.opacity ?? 0.4);
    const color = colorInputJson(component, values.color ?? [0, 0, 0]).slice(0, 3);
    return `"kind":"contactShadows","component":"${component}","width":${width},"depth":${depth},"height":${height},"blur":${blur},"opacity":${opacity},"color":${JSON.stringify(color)}`;
  };
  return addObject(component, {}, () => localMatrix(component, { position: values.position ?? [0, 0.002, 0] }), [shadow]);
}

function gridLines(size: number, divisions: number, axes: boolean): [Vec3, Vec3][] {
  const half = size * 0.5;
  const step = size / divisions;
  const segments: [Vec3, Vec3][] = [];
  for (let i = 0; i <= divisions; i++) {
    if ((i * 2 === divisions) !== axes) continue;
    const at = -half + i * step;
    segments.push(
      [[-half, 0, at], [half, 0, at]],
      [[at, 0, -half], [at, 0, half]],
    );
  }
  return segments;
}

export function GridHelper3D(props: GridHelper3DProps): JSX.Element {
  const component = "GridHelper3D";
  const values = current(props);
  const Lines = (lines: LineSegments3DProps): null => lineSegmentsObject(component, lines);
  const lines = (axes: boolean): [Vec3, Vec3][] => {
    const divisions = wholeNumber(values.divisions ?? 10);
    if (!Number.isInteger(divisions) || divisions < 1 || divisions > 200) {
      throw new Error(`${component}: divisions must be a whole number from 1 to 200, got ${divisions}`);
    }
    return gridLines(positive(component, "size", values.size ?? 10), divisions, axes);
  };
  const width = (): number => positive(component, "lineWidth", values.lineWidth ?? 0.02);
  const color = (value: ColorInput3D): ColorInput3D => colorInputJson(component, value) as ColorInput3D;
  return (
    <Group3D position={values.position} rotation={values.rotation} scale={values.scale} objectId={values.objectId} lightGroup={values.lightGroup}>
      <Lines segments={lines(true)} width={width()} color={color(values.colorCenter ?? "#64748b")} />
      <Lines segments={lines(false)} width={width()} color={color(values.colorGrid ?? "#334155")} />
    </Group3D>
  );
}

export function AxesHelper3D(props: AxesHelper3DProps): JSX.Element {
  const component = "AxesHelper3D";
  const values = current(props);
  const Axis = (line: Line3DProps): null => lineObject(component, line);
  const size = (): number => positive(component, "size", values.size ?? 1);
  const width = (): number => positive(component, "lineWidth", values.lineWidth ?? 0.03);
  return (
    <Group3D position={values.position} rotation={values.rotation} scale={values.scale} objectId={values.objectId} lightGroup={values.lightGroup}>
      <Axis points={[[0, 0, 0], [size(), 0, 0]]} width={width()} color="#ef4444" />
      <Axis points={[[0, 0, 0], [0, size(), 0]]} width={width()} color="#22c55e" />
      <Axis points={[[0, 0, 0], [0, 0, size()]]} width={width()} color="#3b82f6" />
    </Group3D>
  );
}

function pointAttributesJson(
  component: string,
  attributes: unknown,
  count: number | null,
  countLabel = "positions",
): Record<string, number[]> {
  if (typeof attributes !== "object" || attributes === null || Array.isArray(attributes)) {
    throw new Error(`${component}: attributes must be a plain object with 1 to 4 entries`);
  }
  const record = attributes as Record<string, unknown>;
  const keys = Object.keys(record).sort();
  if (keys.length < 1 || keys.length > 4) {
    throw new Error(`${component}: attributes must have 1 to 4 entries, got ${keys.length}`);
  }
  const out: Record<string, number[]> = {};
  for (const key of keys) {
    if (!SHADER_IDENT.test(key)) {
      throw new Error(`${component}: attributes key "${key}" must be a valid identifier`);
    }
    const values = record[key];
    if (!Array.isArray(values)) {
      throw new Error(`${component}: attributes.${key} must be an array of numbers`);
    }
    if (count !== null && values.length !== count) {
      throw new Error(`${component}: attributes.${key} length ${values.length} must match ${countLabel} length ${count}`);
    }
    out[key] = values.map((v) => finite(component, `attributes.${key}`, v));
  }
  return out;
}

export function Points3D(props: Points3DProps): null {
  const component = "Points3D";
  const values = current(props);
  const stores = { positions: storedList(), colors: storedList(), sizes: storedList() };
  const cloud: Part = () => {
    const raw = values.positions;
    if (raw === null) return null;
    const baked = typeof raw === "object" && "baked" in raw;
    if (!baked && !Array.isArray(raw)) throw new Error(`${component}: positions must be an array`);
    const positions = Array.isArray(raw)
      ? stores.positions(JSON.stringify(raw.flatMap((point) => vec3(component, "positions", point))))
      : bakedPointsJson(component, raw);
    const count = Array.isArray(raw) ? raw.length : null;
    const colors = colorListJson(component, "colors", values.colors);
    if (count !== null && colors !== null && colors.length > 0 && colors.length !== count) {
      throw new Error(`${component}: colors length ${colors.length} must match positions length ${count}`);
    }
    const sizes = values.sizes === undefined || values.sizes === null ? null : sizeListJson(component, values.sizes);
    if (count !== null && sizes !== null && sizes.length > 0 && sizes.length !== count) {
      throw new Error(`${component}: sizes length ${sizes.length} must match positions length ${count}`);
    }
    let extra = "";
    if (values.shader !== undefined && values.shader !== null) {
      const spec: ShaderMaterial3D =
        typeof values.shader === "string"
          ? {
              wgsl: values.shader,
              ...(values.uniforms !== undefined ? { uniforms: values.uniforms } : {}),
              ...(values.time !== undefined ? { time: values.time } : {}),
              ...(values.maps !== undefined ? { maps: values.maps } : {}),
            }
          : values.shader;
      extra += `,"shader":${JSON.stringify(shaderJson(component, spec))}`;
    }
    if (values.attributes !== undefined && values.attributes !== null) {
      extra += `,"attributes":${JSON.stringify(pointAttributesJson(component, values.attributes, count))}`;
    }
    return `"kind":"points","component":"Points3D","positions":${positions},"colors":${stores.colors(JSON.stringify(colors))},"sizes":${stores.sizes(JSON.stringify(sizes))}${extra}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [
    cloud,
    () => `"size":${positive(component, "size", values.size ?? 0.1)},${billboardJson(component, values)}`,
  ]);
}

const MAX_ORIGIN_FRAMES = 600;

function bornAndEnd(component: string, prop: string, value: number | Vec2): Vec2 {
  return typeof value === "number" ? vec2(component, prop, [value, value]) : vec2(component, prop, value);
}

function emitterOrigin(
  component: string,
  origin: Vec3 | ((frame: number) => Vec3),
  values: EmitterValues,
  time: number,
  fps: number,
): Vec3 | { from: number; step: number; points: Vec3[] } {
  if (typeof origin !== "function") return vec3(component, "origin", origin);
  const life = finite(component, "life", values.life ?? 2);
  const ends = values.duration === undefined ? time : Math.min(time, finite(component, "duration", values.duration));
  const last = Math.ceil(Math.max(0, ends) * fps);
  const first = Math.min(last, Math.floor(Math.max(0, time - life) * fps));
  if (last - first > MAX_ORIGIN_FRAMES) {
    throw new Error(`${component}: life spans ${last - first} frames of a moving origin, at most ${MAX_ORIGIN_FRAMES}`);
  }
  const points = Array.from({ length: last - first + 1 }, (_, index) => vec3(component, "origin", origin(first + index)));
  const still = points.every((point) => point.every((value, axis) => value === points[0][axis]));
  return still ? points[0] : { from: first / fps, step: 1 / fps, points };
}

function emitterFields(component: string, values: EmitterValues): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const prop of ["rate", "burst", "duration", "life", "spread", "drag", "seed"] as const) {
    const value = values[prop];
    if (value !== undefined) out[prop] = finite(component, prop, value);
  }
  for (const prop of ["speed", "size", "opacity"] as const) {
    const value = values[prop];
    if (value !== undefined) out[prop] = bornAndEnd(component, prop, value);
  }
  const { direction, gravity, turbulence, toward, floor } = values;
  if (direction !== undefined) out.direction = vec3(component, "direction", direction);
  if (gravity !== undefined) {
    out.gravity = typeof gravity === "number" ? [0, -finite(component, "gravity", gravity), 0] : vec3(component, "gravity", gravity);
  }
  if (turbulence !== undefined) {
    out.turbulence = {
      scale: finite(component, "turbulence scale", turbulence.scale),
      strength: finite(component, "turbulence strength", turbulence.strength),
    };
  }
  if (toward !== undefined) {
    out.toward = {
      position: vec3(component, "toward position", toward.position),
      strength: finite(component, "toward strength", toward.strength),
    };
  }
  if (floor !== undefined) {
    out.floor = {
      y: optionalFinite(component, "floor y", floor.y),
      bounce: optionalFinite(component, "floor bounce", floor.bounce),
      friction: optionalFinite(component, "floor friction", floor.friction),
    };
  }
  if (values.soft !== undefined) out.soft = softDistance(component, "soft", values.soft);
  return {
    ...out,
    colors: colorListJson(component, "colors", values.colors),
    colorOverLife: colorListJson(component, "colorOverLife", values.colorOverLife),
    shape: values.shape,
    blending: values.blending,
    map: textureSourceJson(component, "map", values.map),
  };
}

export function Emitter3D(props: Emitter3DProps): null {
  const component = "Emitter3D";
  const values = current<EmitterValues>(props);
  const { fps } = ConfigContext();
  const { frame } = FrameContext();
  const source: Part = () => {
    const time = finite(component, "time", values.time ?? frame() / fps);
    const origin = emitterOrigin(component, props.origin ?? [0, 0, 0], values, time, fps);
    return JSON.stringify({ kind: "emitter", component, ...emitterFields(component, values), time, origin }).slice(1, -1);
  };
  return addObject(component, values, () => localMatrix(component, values), [source]);
}

function sizeListJson(component: string, sizes: number[]): number[] {
  if (!Array.isArray(sizes)) throw new Error(`${component}: sizes must be an array of numbers`);
  return sizes.map((size) => {
    const value = finite(component, "sizes", size);
    if (value < 0) throw new Error(`${component}: sizes must be 0 or above, got ${value}`);
    return value;
  });
}

function spriteSize(component: string, raw: number | Vec2): Vec2 {
  if (typeof raw === "number") {
    const side = positive(component, "size", raw);
    return [side, side];
  }
  const pair = vec2(component, "size", raw);
  return [positive(component, "size", pair[0]), positive(component, "size", pair[1])];
}

function billboardJson(
  component: string,
  values: { color?: ColorInput3D; opacity?: number; sizeAttenuation?: boolean; blending?: Blending3D; soft?: number; map?: TextureSource3D },
): string {
  const color = values.color === undefined ? [1, 1, 1, 1] : colorInputJson(component, values.color);
  const opacity = unit(component, "opacity", values.opacity ?? 1);
  const sizeAttenuation = boolean(component, "sizeAttenuation", values.sizeAttenuation ?? true);
  const blending = values.blending ?? "normal";
  if (blending !== "normal" && blending !== "additive" && blending !== "multiply") {
    throw new Error(`${component}: blending must be normal, additive, or multiply, not ${String(blending)}`);
  }
  const soft = values.soft === undefined ? "" : `,"soft":${softDistance(component, "soft", values.soft)}`;
  const map = textureSourceJson(component, "map", values.map);
  return `"color":${JSON.stringify(color)},"opacity":${opacity},"sizeAttenuation":${sizeAttenuation},"blending":${JSON.stringify(blending)}${soft},"map":${JSON.stringify(map)}`;
}

export type LensFlare3DProps = Reactive3D<{
  light: Vec3;
  camera: Camera3D;
  width: number;
  height: number;
  color?: ColorInput3D;
  intensity?: number;
}>;

function flareMap(stops: string): TextureSource3D {
  return svgTexture(
    `<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256"><defs><radialGradient id="g">${stops}</radialGradient></defs><circle cx="128" cy="128" r="128" fill="url(#g)"/></svg>`,
    256,
    256,
  );
}

function flareStops(...stops: [number, number][]): TextureSource3D {
  return flareMap(stops.map(([offset, opacity]) => `<stop offset="${offset}" stop-color="#fff" stop-opacity="${opacity}"/>`).join(""));
}

const FLARE_GLOW = flareStops([0, 1], [0.15, 0.6], [0.5, 0.12], [1, 0]);
const FLARE_DISC = flareStops([0, 0.6], [0.8, 0.9], [1, 0]);
const FLARE_RING = flareStops([0, 0], [0.7, 0.1], [0.88, 1], [1, 0]);

const FLARE_GHOSTS: readonly { along: number; size: number; opacity: number; tint: Vec3; map: TextureSource3D }[] = [
  { along: 1, size: 0.6, opacity: 0.8, tint: [1, 1, 1], map: FLARE_GLOW },
  { along: 1, size: 0.14, opacity: 1, tint: [1, 1, 1], map: FLARE_GLOW },
  { along: 0.55, size: 0.06, opacity: 0.25, tint: [1, 0.7, 0.4], map: FLARE_DISC },
  { along: -0.2, size: 0.045, opacity: 0.3, tint: [0.6, 0.8, 1], map: FLARE_DISC },
  { along: -0.55, size: 0.13, opacity: 0.18, tint: [0.5, 1, 0.7], map: FLARE_DISC },
  { along: -1, size: 0.09, opacity: 0.35, tint: [0.75, 0.65, 1], map: FLARE_DISC },
  { along: -1.45, size: 0.3, opacity: 0.2, tint: [1, 0.85, 0.6], map: FLARE_RING },
];

export function LensFlare3D(props: LensFlare3DProps): JSX.Element {
  const component = "LensFlare3D";
  const values = current(props);
  const Disc = (disc: Sprite3DProps): null => spriteObject(component, disc);
  const view = (): Camera3D & PictureSize => ({
    ...values.camera,
    width: positive(component, "width", values.width),
    height: positive(component, "height", values.height),
  });
  return FLARE_GHOSTS.map((ghost) => {
    const place = (): { position: Vec3; opacity: number } => {
      const { width, height, ...camera } = view();
      const light = vec3(component, "light", values.light);
      const at = projectToScreen(light, { camera, width, height });
      const eye = vec3(component, "camera position", camera.position);
      const ahead = dot(sub(light, eye), sub(vec3(component, "camera target", camera.target), eye)) > 0;
      const intensity = finite(component, "intensity", values.intensity ?? 1);
      if (intensity < 0) throw new Error(`${component}: intensity must be 0 or more, got ${intensity}`);
      const x = (at.x / width) * 2 - 1;
      const y = 1 - (at.y / height) * 2;
      const beyond = Math.max(Math.abs(x), Math.abs(y)) - 1;
      const seen = ahead && Number.isFinite(beyond) ? Math.min(1, Math.max(0, 1 - beyond * 2)) : 0;
      const position =
        seen === 0 ? (camera.target as Vec3) : inPicture(component, camera, width / height, x * ghost.along, y * ghost.along);
      return { position, opacity: Math.min(1, ghost.opacity * intensity * seen) };
    };
    const color = (): ColorInput3D => {
      const [r, g, b] = colorInputJson(component, values.color ?? "#ffd9a6");
      return [r * ghost.tint[0], g * ghost.tint[1], b * ghost.tint[2]];
    };
    return (
      <Disc
        position={() => place().position}
        opacity={() => place().opacity}
        size={() => ghost.size * positive(component, "height", values.height)}
        color={color}
        map={ghost.map}
        sizeAttenuation={false}
        depthTest={false}
        blending="additive"
      />
    );
  });
}

function inPicture(component: string, camera: Camera3D, aspect: number, x: number, y: number): Vec3 {
  const eye = vec3(component, "camera position", camera.position);
  const toTarget = sub(vec3(component, "camera target", camera.target), eye);
  const forward = normalize(toTarget, `${component}: the camera position and target must differ`);
  const requested = camera.up === undefined ? ([0, 1, 0] as Vec3) : vec3(component, "camera up", camera.up);
  const up = cameraUp(forward, normalize(requested, `${component}: the camera up must not be zero`));
  const right = normalize(cross(forward, up), `${component}: the camera up must not be zero`);
  const upward = cross(right, forward);
  const depth = (camera.near ?? 0.1) * 2;
  const halfHeight =
    camera.orthoHeight !== undefined
      ? camera.orthoHeight * 0.5
      : depth * Math.tan((cameraFov(component, camera, { width: aspect, height: 1 }) * Math.PI) / 360);
  const across = x * halfHeight * aspect;
  const above = y * halfHeight;
  return [0, 1, 2].map((axis) => eye[axis] + forward[axis] * depth + right[axis] * across + upward[axis] * above) as Vec3;
}

export function Sprite3D(props: Sprite3DProps): null {
  return spriteObject("Sprite3D", props);
}

function spriteObject(component: string, props: Sprite3DProps): null {
  const values = current(props);
  const card: Part = () => {
    const size = spriteSize(component, values.size ?? 1);
    const center = vec2(component, "center", values.center ?? [0.5, 0.5]);
    const rotation = (finite(component, "rotation", values.rotation ?? 0) * Math.PI) / 180;
    const depthTest = boolean(component, "depthTest", values.depthTest ?? true);
    let axisLockPart = "";
    if (values.axisLock !== undefined) {
      if (values.axisLock !== "none" && values.axisLock !== "y") {
        throw new Error(`${component}: axisLock must be "none" or "y", got ${String(values.axisLock)}`);
      }
      axisLockPart = `,"axisLock":${JSON.stringify(values.axisLock)}`;
    }
    return `"kind":"sprite","component":"${component}","size":${JSON.stringify(size)},"center":${JSON.stringify(center)},"rotation":${rotation},"depthTest":${depthTest}${axisLockPart},${billboardJson(component, values)}`;
  };
  return addObject(component, values, () => localMatrix(component, { position: values.position, scale: values.scale }), [card]);
}

export function Reflector3D(props: Reflector3DProps): null {
  const component = "Reflector3D";
  const values = current(props);
  const mirror: Part = () => {
    const width = positive(component, "width", values.width ?? 10);
    const depth = positive(component, "depth", values.depth ?? 10);
    const color = colorInputJson(component, values.color ?? [1, 1, 1]).slice(0, 3);
    if (color[0] < 0 || color[1] < 0 || color[2] < 0) {
      throw new Error(`${component}: color must be finite and non-negative`);
    }
    const reflectivity = unit(component, "reflectivity", values.reflectivity ?? 0.6);
    const fresnel = unit(component, "fresnel", values.fresnel ?? 0.5);
    const roughness = unit(component, "roughness", values.roughness ?? 0);
    return `"kind":"reflector","component":"Reflector3D","width":${width},"depth":${depth},"color":${JSON.stringify(color)},"reflectivity":${reflectivity},"fresnel":${fresnel},"roughness":${roughness}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [mirror]);
}

export function Edges3D(props: Edges3DProps): null {
  const component = "Edges3D";
  const values = current(props);
  const lines: Part = () => {
    const threshold = finite(component, "threshold", values.threshold ?? 15);
    if (threshold < 0 || threshold > 180) {
      throw new Error(`${component}: threshold must be from 0 to 180, got ${threshold}`);
    }
    const width = positive(component, "width", values.width ?? 0.02);
    const color = colorInputJson(component, values.color ?? "#ffffff");
    const opacity = unit(component, "opacity", values.opacity ?? 1);
    return `"kind":"edges","component":"Edges3D",${primitiveJson(component, values)},"threshold":${threshold},"width":${width},"color":${JSON.stringify(color)},"opacity":${opacity}`;
  };
  return addObject(component, values, () => localMatrix(component, values), [lines]);
}

function letterPoses(component: string, letter: (letter: Letter3D) => LetterPose3D, text: string): (Pose | null)[] {
  const chars = text.split("\n").flatMap((raw, line) => Array.from(raw.replace(/\r$/, "")).map((char) => ({ line, char })));
  return chars.map(({ line, char }, index) => {
    if (char === " ") return null;
    const pose: unknown = letter({ index, count: chars.length, line, char });
    if (
      typeof pose !== "object" ||
      pose === null ||
      Array.isArray(pose) ||
      Object.keys(pose).some((key) => key !== "position" && key !== "rotation" && key !== "scale")
    ) {
      throw new Error(`${component}: letter must return { position?, rotation?, scale? }`);
    }
    const { position, rotation, scale } = pose as LetterPose3D;
    const sized = scale3(component, scale);
    if (sized.includes(0)) return null;
    return {
      position: position === undefined ? [0, 0, 0] : vec3(component, "position", position),
      rotation: rotation === undefined ? [0, 0, 0] : vec3(component, "rotation", rotation),
      scale: sized,
    };
  });
}

export function Text3D(props: Text3DProps): null {
  const component = "Text3D";
  const values = current<TextValues>(props);
  const kitArgs = (): Record<string, unknown> => {
    const received: unknown = values.children ?? "";
    if (typeof received !== "string") {
      const parts = Array.isArray(received) ? received.map(unwrapChild) : received;
      throw new Error(`${component}: children must be one string, got ${JSON.stringify(parts)}; pass mixed text as one string, such as {"Score " + score}`);
    }
    const fontWeight = wholeNumber(values.fontWeight ?? 700);
    if (!Number.isInteger(fontWeight) || fontWeight < 1 || fontWeight > 1000) {
      throw new Error(`${component}: fontWeight must be a whole number from 1 to 1000, got ${fontWeight}`);
    }
    const align = values.align ?? "center";
    if (!ALIGNS.includes(align)) throw new Error(`${component}: align must be left, center or right, got ${align}`);
    const { fontPath, fontSrc, fontData } = values;
    const custom = fontPath !== undefined || fontSrc !== undefined || fontData !== undefined;
    const args: Record<string, unknown> = {
      text: received,
      fontWeight,
      size: positive(component, "size", values.size ?? 1),
      lineHeight: positive(component, "lineHeight", values.lineHeight ?? 1.25),
      align,
    };
    const fontFamily = values.fontFamily ?? values.font ?? (custom ? undefined : "Inter");
    if (fontFamily !== undefined) args.fontFamily = fontFamily;
    if (fontPath !== undefined) args.fontPath = fontPath;
    if (fontSrc !== undefined) args.fontSrc = fontSrc;
    if (fontData !== undefined) args.fontData = fontData;
    return args;
  };
  const shape: Part = () => {
    const args = kitArgs();
    const { letter } = props;
    if (isPreview()) {
      const letters =
        letter === undefined
          ? undefined
          : letterPoses(component, letter, args.text as string).map((pose) =>
              pose === null ? null : transform(pose.position, pose.rotation, pose.scale),
            );
      return `"kind":"text","component":"Text3D",${JSON.stringify({ ...args, letters }).slice(1, -1)}`;
    }
    if (letter !== undefined || values.path !== undefined) return `"component":"Text3D"`;
    const outline = useKit<TextOutline | null>("three-text", args, null)();
    if (outline === null || outline.count === 0) return null;
    return `"kind":"extrude","component":"Text3D","outline":${JSON.stringify(outline.outline)}`;
  };
  const extrusion: Part = () => {
    const { bevelSegments } = values;
    const depth = positive(component, "depth", values.depth ?? 0.2);
    const bevelSize = optionalFinite(component, "bevelSize", values.bevelSize);
    const bevels = bevelSegments === undefined ? null : integer(component, "bevelSegments", bevelSegments);
    return `"depth":${depth},"bevelSize":${bevelSize},"bevelSegments":${bevels}`;
  };
  const glyphs = (): Piece[] | null | undefined => {
    const { letter } = props;
    const { path } = values;
    if ((letter === undefined && path === undefined) || isPreview()) return undefined;
    const args = kitArgs();
    const poses = letterPoses(component, letter ?? (() => ({})), args.text as string);
    const curve =
      path === undefined ? null : pathFrames(component, path, String(path[0]) === String(path[path.length - 1]));
    const anchor = args.align === "left" ? 0 : args.align === "right" ? 1 : 0.5;
    const offset = anchor + finite(component, "pathOffset", values.pathOffset ?? 0);
    const split = useKit<TextGlyphs | null>("three-text", { ...args, split: true }, null)();
    if (split === null) return null;
    return split.glyphs.flatMap(({ index, x, y, outline }) => {
      const pose = poses[index];
      if (!pose) return [];
      const middle: Vec3 = [(curve ? 0 : x) + pose.position[0], y + pose.position[1], pose.position[2]];
      const placed = transform(middle, pose.rotation, pose.scale);
      const matrix = curve ? multiply(pathMatrix(curve, offset + x / curve.length), placed) : placed;
      return [{ fields: `"kind":"extrude","outline":${JSON.stringify(outline)}`, matrix }];
    });
  };
  return addObject(
    component,
    values,
    () => localMatrix(component, values),
    [shape, extrusion, () => materialPart(component, values), () => shadowPart(component, values)],
    glyphs,
  );
}

export function projectToScreen(
  point: Vec3,
  options: { camera: Camera3D; width: number; height: number },
): ScreenPoint {
  const component = "projectToScreen";
  const camera = options.camera;
  if (camera.projection !== undefined) {
    throw new Error("projectToScreen: does not take camera projection equirect");
  }
  const eye = vec3(component, "camera position", camera.position);
  const target = vec3(component, "camera target", camera.target);
  const forward = normalize(sub(target, eye), "projectToScreen: the camera position and target must differ");
  const requested = camera.up === undefined ? [0, 1, 0] : vec3(component, "camera up", camera.up);
  const up = cameraUp(forward, normalize(requested as Vec3, "projectToScreen: the camera up must not be zero"));
  const right = normalize(cross(forward, up), "projectToScreen: the camera up must not be zero");
  const upward = cross(right, forward);
  const offset = sub(vec3(component, "point", point), eye);
  const x = dot(offset, right);
  const y = dot(offset, upward);
  const z = dot(offset, forward);
  const aspect = options.width / options.height;
  const near = camera.near ?? 0.1;
  const far = camera.far ?? 100;
  if (camera.orthoHeight !== undefined) {
    const orthoHeight = positive(component, "camera orthoHeight", camera.orthoHeight);
    const halfH = orthoHeight * 0.5;
    const halfW = halfH * aspect;
    return {
      x: ((x / halfW) * 0.5 + 0.5) * options.width,
      y: (0.5 - (y / halfH) * 0.5) * options.height,
      depth: (z - near) / (far - near),
    };
  }
  const fovY = (cameraFov(component, camera, options) * Math.PI) / 180;
  const focal = 1 / Math.tan(fovY / 2);
  if (z <= 0) return { x: Number.NaN, y: Number.NaN, depth: Number.NaN };
  const clipX = (x * focal) / aspect;
  const clipY = y * focal;
  return {
    x: ((clipX / z) * 0.5 + 0.5) * options.width,
    y: (0.5 - (clipY / z) * 0.5) * options.height,
    depth: (far * (z - near)) / ((far - near) * z),
  };
}

export function pixelSize(
  camera: Camera3D,
  worldPoint: Vec3,
  worldDiameter: number,
  viewportHeight: number,
  viewportWidth?: number,
): number {
  const component = "pixelSize";
  const eye = vec3(component, "camera position", camera.position);
  const target = vec3(component, "camera target", camera.target);
  const forward = normalize(sub(target, eye), "pixelSize: the camera position and target must differ");
  const offset = sub(vec3(component, "worldPoint", worldPoint), eye);
  const depth = dot(offset, forward);
  const diameter = finite(component, "worldDiameter", worldDiameter);
  const height = positive(component, "viewportHeight", viewportHeight);
  if (camera.orthoHeight !== undefined) {
    const orthoHeight = positive(component, "camera orthoHeight", camera.orthoHeight);
    return (diameter * height) / orthoHeight;
  }
  if (depth <= 0) return 0;
  if (camera.focalLength !== undefined && viewportWidth === undefined) {
    throw new Error("pixelSize: a focalLength camera needs viewportWidth");
  }
  const size = viewportWidth === undefined ? undefined : { width: positive(component, "viewportWidth", viewportWidth), height };
  const fovY = (cameraFov(component, camera, size) * Math.PI) / 180;
  return (diameter * height) / (2 * depth * Math.tan(fovY / 2));
}

export function composeMatrix(options: { position?: Vec3; rotation?: Vec3; scale?: number | Vec3 } = {}): number[] {
  const component = "composeMatrix";
  const position = options.position === undefined ? ([0, 0, 0] as Vec3) : vec3(component, "position", options.position);
  const rotation = options.rotation === undefined ? ([0, 0, 0] as Vec3) : vec3(component, "rotation", options.rotation);
  const scale = scale3(component, options.scale);
  return transform(position, rotation, scale);
}

export function sceneDesc(desc: Scene3DDesc): Scene3DDesc {
  return normalizeSceneDesc(desc) as unknown as Scene3DDesc;
}

export function svgTexture(
  svg: string,
  width: number,
  height: number,
  options: {
    embeds?: Record<string, SvgEmbed3D>;
    repeat?: Vec2;
    offset?: Vec2;
    rotation?: number;
    wrap?: TextureWrap3D;
    filter?: TextureFilter3D;
    flipY?: boolean;
    anisotropy?: number;
    mipmaps?: boolean;
    maxAnisotropy?: number;
  } = {},
): TextureSource3D {
  const out: {
    svg: string;
    width: number;
    height: number;
    embeds?: Record<string, SvgEmbed3D>;
    repeat?: Vec2;
    offset?: Vec2;
    rotation?: number;
    wrap?: TextureWrap3D;
    filter?: TextureFilter3D;
    flipY?: boolean;
    anisotropy?: number;
    mipmaps?: boolean;
    maxAnisotropy?: number;
  } = {
    svg,
    width,
    height,
  };
  if (options.embeds !== undefined) out.embeds = options.embeds;
  if (options.repeat !== undefined) out.repeat = options.repeat;
  if (options.offset !== undefined) out.offset = options.offset;
  if (options.rotation !== undefined) out.rotation = options.rotation;
  if (options.wrap !== undefined) out.wrap = options.wrap;
  if (options.filter !== undefined) out.filter = options.filter;
  if (options.flipY !== undefined) out.flipY = options.flipY;
  if (options.anisotropy !== undefined) out.anisotropy = options.anisotropy;
  if (options.mipmaps !== undefined) out.mipmaps = options.mipmaps;
  if (options.maxAnisotropy !== undefined) out.maxAnisotropy = options.maxAnisotropy;
  return out;
}

export function proceduralTexture(kind: ProceduralKind3D, options: ProceduralOptions3D = {}): TextureSource3D {
  return { ...options, procedural: kind };
}

export function canvasTexture(
  name: string,
  width: number,
  height: number,
  draw: (cx: CanvasRenderingContext2D) => void,
  options: {
    repeat?: Vec2;
    offset?: Vec2;
    rotation?: number;
    wrap?: TextureWrap3D;
    filter?: TextureFilter3D;
    color?: boolean;
    flipY?: boolean;
    anisotropy?: number;
    mipmaps?: boolean;
    maxAnisotropy?: number;
  } = {},
): TextureSource3D {
  const component = "canvasTexture";
  if (typeof name !== "string" || name.length === 0) {
    throw new Error(`${component}: name must be a non-empty string`);
  }
  const w = canvasDimension(component, "width", width);
  const h = canvasDimension(component, "height", height);
  if (typeof draw !== "function") {
    throw new Error(`${component}: draw must be a function`);
  }
  const out: {
    canvas: string;
    width: number;
    height: number;
    repeat?: Vec2;
    offset?: Vec2;
    rotation?: number;
    wrap?: TextureWrap3D;
    filter?: TextureFilter3D;
    color?: boolean;
    flipY?: boolean;
    anisotropy?: number;
    mipmaps?: boolean;
    maxAnisotropy?: number;
  } = {
    canvas: name,
    width: w,
    height: h,
  };
  if (options.repeat !== undefined) out.repeat = options.repeat;
  if (options.offset !== undefined) out.offset = options.offset;
  if (options.rotation !== undefined) out.rotation = options.rotation;
  if (options.wrap !== undefined) out.wrap = options.wrap;
  if (options.filter !== undefined) out.filter = options.filter;
  if (options.color !== undefined) out.color = boolean(component, "color", options.color);
  if (options.flipY !== undefined) out.flipY = options.flipY;
  if (options.anisotropy !== undefined) out.anisotropy = options.anisotropy;
  if (options.mipmaps !== undefined) out.mipmaps = options.mipmaps;
  if (options.maxAnisotropy !== undefined) out.maxAnisotropy = options.maxAnisotropy;
  canvasTextures.set(out, { name, width: w, height: h, draw });
  return out;
}

export function spriteFrame(
  src: string,
  options: { columns: number; rows: number; frame: number },
): TextureSource3D {
  const component = "spriteFrame";
  const columns = positive(component, "columns", options.columns);
  const rows = positive(component, "rows", options.rows);
  if (!Number.isInteger(columns) || !Number.isInteger(rows)) {
    throw new Error(`${component}: columns and rows must be whole numbers`);
  }
  const cells = columns * rows;
  const cell = ((Math.floor(finite(component, "frame", options.frame)) % cells) + cells) % cells;
  return {
    src,
    repeat: [1 / columns, 1 / rows],
    offset: [(cell % columns) / columns, Math.floor(cell / columns) / rows],
    wrap: "clamp",
  };
}

export function sceneTexture(
  scene: Scene3DDesc | string,
  width: number,
  height: number,
  options: {
    repeat?: Vec2;
    offset?: Vec2;
    rotation?: number;
    wrap?: TextureWrap3D;
    filter?: TextureFilter3D;
    flipY?: boolean;
    anisotropy?: number;
    mipmaps?: boolean;
    maxAnisotropy?: number;
  } = {},
): TextureSource3D {
  const out: {
    scene: Scene3DDesc | string;
    width: number;
    height: number;
    repeat?: Vec2;
    offset?: Vec2;
    rotation?: number;
    wrap?: TextureWrap3D;
    filter?: TextureFilter3D;
    flipY?: boolean;
    anisotropy?: number;
    mipmaps?: boolean;
    maxAnisotropy?: number;
  } = {
    scene: typeof scene === "string" ? scene : (normalizeSceneDesc(scene, { width, height }) as unknown as Scene3DDesc),
    width,
    height,
  };
  if (options.repeat !== undefined) out.repeat = options.repeat;
  if (options.offset !== undefined) out.offset = options.offset;
  if (options.rotation !== undefined) out.rotation = options.rotation;
  if (options.wrap !== undefined) out.wrap = options.wrap;
  if (options.filter !== undefined) out.filter = options.filter;
  if (options.flipY !== undefined) out.flipY = options.flipY;
  if (options.anisotropy !== undefined) out.anisotropy = options.anisotropy;
  if (options.mipmaps !== undefined) out.mipmaps = options.mipmaps;
  if (options.maxAnisotropy !== undefined) out.maxAnisotropy = options.maxAnisotropy;
  return out;
}

export function orbit(
  frame: number,
  options: { radius: number; height: number; speed: number; start?: number; target?: Vec3 },
): Camera3D {
  const component = "orbit";
  const radius = finite(component, "radius", options.radius);
  const height = finite(component, "height", options.height);
  const start = finite(component, "start", options.start ?? 0);
  const angle = start + finite(component, "speed", options.speed) * finite(component, "frame", frame);
  const target = options.target ?? [0, 0, 0];
  return {
    position: [target[0] + radius * Math.cos(angle), target[1] + height, target[2] + radius * Math.sin(angle)],
    target,
    up: [0, 1, 0],
  };
}

export function turntable(frame: number, durationInFrames: number, options: { radius?: number; height?: number } = {}): Camera3D {
  if (!(durationInFrames > 0)) throw new Error(`turntable: durationInFrames must be above 0, got ${durationInFrames}`);
  return orbit(frame, {
    radius: options.radius ?? 4.5,
    height: options.height ?? 1.2,
    speed: (2 * Math.PI) / durationInFrames,
  });
}

export function dollyZoom(camera: Camera3D, options: { distance: number }): Camera3D {
  const component = "dollyZoom";
  const target = vec3(component, "camera target", camera.target);
  const offset = sub(vec3(component, "camera position", camera.position), target);
  const before = Math.hypot(...offset);
  const back = normalize(offset, "dollyZoom: the camera position and target must differ");
  const distance = positive(component, "distance", options.distance);
  const position: Vec3 = [target[0] + back[0] * distance, target[1] + back[1] * distance, target[2] + back[2] * distance];
  if (camera.orthoHeight !== undefined) return { ...camera, position };
  if (camera.focalLength !== undefined) {
    return { ...camera, position, focalLength: (camera.focalLength * distance) / before };
  }
  const half = (finite(component, "camera fov", camera.fov ?? 45) * Math.PI) / 360;
  return { ...camera, position, fov: (2 * Math.atan((Math.tan(half) * before) / distance) * 180) / Math.PI };
}

export function stereoCameras(camera: Camera3D, options: { separation: number }): [Camera3D, Camera3D] {
  const component = "stereoCameras";
  const eye = vec3(component, "camera position", camera.position);
  const target = vec3(component, "camera target", camera.target);
  const forward = normalize(sub(target, eye), "stereoCameras: the camera position and target must differ");
  const requested = camera.up === undefined ? ([0, 1, 0] as Vec3) : vec3(component, "camera up", camera.up);
  const up = cameraUp(forward, normalize(requested, "stereoCameras: the camera up must not be zero"));
  const right = normalize(cross(forward, up), "stereoCameras: the camera up must not be zero");
  const half = finite(component, "separation", options.separation) / 2;
  const shifted = (point: Vec3, by: number): Vec3 => [point[0] + right[0] * by, point[1] + right[1] * by, point[2] + right[2] * by];
  return [
    { ...camera, position: shifted(eye, -half), target: shifted(target, -half) },
    { ...camera, position: shifted(eye, half), target: shifted(target, half) },
  ];
}

const MAX_SPLINE_POINTS = 65536;

export function catmullRom3(
  points: Vec3[],
  options: { segments?: number; closed?: boolean; tension?: number } = {},
): Vec3[] {
  const component = "catmullRom3";
  if (!Array.isArray(points) || points.length < 2) {
    throw new Error(`${component}: points must have at least 2 entries`);
  }
  const pts = points.map((p) => vec3(component, "points", p));
  const closed = options.closed ?? false;
  if (typeof closed !== "boolean") {
    throw new Error(`${component}: closed must be true or false, got ${String(closed)}`);
  }
  const segments = options.segments ?? 16;
  if (!Number.isInteger(segments) || segments < 1) {
    throw new Error(`${component}: segments must be a positive integer, got ${segments}`);
  }
  const tension = options.tension === undefined ? 0.5 : finite(component, "tension", options.tension);
  if (tension < 0 || tension > 1) {
    throw new Error(`${component}: tension must be between 0 and 1, got ${tension}`);
  }
  const n = pts.length;
  const spans = closed ? n : n - 1;
  const total = spans * segments + 1;
  if (total > MAX_SPLINE_POINTS) {
    throw new Error(`${component}: total sampled points (${total}) exceeds limit ${MAX_SPLINE_POINTS}`);
  }
  const out: Vec3[] = [];
  for (let i = 0; i < spans; i++) {
    const p0: Vec3 = closed
      ? pts[(i - 1 + n) % n]
      : i === 0
        ? [2 * pts[0][0] - pts[1][0], 2 * pts[0][1] - pts[1][1], 2 * pts[0][2] - pts[1][2]]
        : pts[i - 1];
    const p1 = pts[i];
    const p2 = closed ? pts[(i + 1) % n] : pts[i + 1];
    const p3: Vec3 = closed
      ? pts[(i + 2) % n]
      : i + 2 < n
        ? pts[i + 2]
        : [2 * pts[n - 1][0] - pts[n - 2][0], 2 * pts[n - 1][1] - pts[n - 2][1], 2 * pts[n - 1][2] - pts[n - 2][2]];
    const t0 = 0;
    const t1 = t0 + knotStep(p0, p1, tension);
    const t2 = t1 + knotStep(p1, p2, tension);
    const t3 = t2 + knotStep(p2, p3, tension);
    for (let j = 0; j < segments; j++) {
      if (j === 0) {
        out.push([p1[0], p1[1], p1[2]]);
        continue;
      }
      const t = t1 + (j / segments) * (t2 - t1);
      const a1 = lerpVec3(p0, p1, (t - t0) / (t1 - t0));
      const a2 = lerpVec3(p1, p2, (t - t1) / (t2 - t1));
      const a3 = lerpVec3(p2, p3, (t - t2) / (t3 - t2));
      const b1 = lerpVec3(a1, a2, (t - t0) / (t2 - t0));
      const b2 = lerpVec3(a2, a3, (t - t1) / (t3 - t1));
      out.push(lerpVec3(b1, b2, (t - t1) / (t2 - t1)));
    }
  }
  const end = closed ? pts[0] : pts[n - 1];
  out.push([end[0], end[1], end[2]]);
  return out;
}

export function fitCamera(
  bounds: { min: Vec3; max: Vec3 },
  options: { fov?: number; aspect?: number; direction?: Vec3; padding?: number } = {},
): Camera3D {
  const component = "fitCamera";
  if (typeof bounds !== "object" || bounds === null) {
    throw new Error(`${component}: bounds must be { min, max }`);
  }
  const min = vec3(component, "bounds.min", bounds.min);
  const max = vec3(component, "bounds.max", bounds.max);
  for (let i = 0; i < 3; i++) {
    if (min[i] > max[i]) {
      throw new Error(`${component}: bounds.min[${i}] (${min[i]}) must not exceed bounds.max[${i}] (${max[i]})`);
    }
  }
  const fov = options.fov === undefined ? 45 : finite(component, "fov", options.fov);
  if (!(fov > 0 && fov < 180)) {
    throw new Error(`${component}: fov must be between 0 and 180, got ${fov}`);
  }
  const aspect = positive(component, "aspect", options.aspect ?? 16 / 9);
  const padding = positive(component, "padding", options.padding ?? 1.2);
  const requestedDir = options.direction === undefined ? ([0.6, 0.4, 1] as Vec3) : vec3(component, "direction", options.direction);
  const dir = normalize(requestedDir, `${component}: direction must not be zero`);
  const forward: Vec3 = [-dir[0], -dir[1], -dir[2]];
  const up = cameraUp(forward, [0, 1, 0]);
  const right = normalize(cross(forward, up), `${component}: direction must not be zero`);
  const upward = cross(right, forward);
  const target: Vec3 = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5, (min[2] + max[2]) * 0.5];
  const hx = (max[0] - min[0]) * 0.5;
  const hy = (max[1] - min[1]) * 0.5;
  const hz = (max[2] - min[2]) * 0.5;
  const focal = 1 / Math.tan((fov * Math.PI) / 360);
  let maxNeed = 0;
  let maxFront = 0;
  for (const sx of [-1, 1]) {
    for (const sy of [-1, 1]) {
      for (const sz of [-1, 1]) {
        const corner: Vec3 = [sx * hx, sy * hy, sz * hz];
        const x = dot(corner, right);
        const y = dot(corner, upward);
        const z = dot(corner, forward);
        maxFront = Math.max(maxFront, -z);
        maxNeed = Math.max(maxNeed, (padding * Math.abs(x) * focal) / aspect - z, padding * Math.abs(y) * focal - z);
      }
    }
  }
  const degenerate = hx === 0 && hy === 0 && hz === 0;
  const distance = degenerate ? padding : Math.max(maxNeed, maxFront + Math.max(maxFront * 0.05, 1e-3));
  const near = Math.max(1e-4, Math.min(0.1, (distance - maxFront) * 0.5));
  const far = Math.max(100, (distance + maxFront) * 4);
  return {
    position: [target[0] + dir[0] * distance, target[1] + dir[1] * distance, target[2] + dir[2] * distance],
    target,
    up,
    fov,
    near,
    far,
  };
}

function knotStep(a: Vec3, b: Vec3, tension: number): number {
  if (tension === 0) return 1;
  const d = Math.hypot(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
  return Math.max(d ** tension, 1e-6);
}

function lerpVec3(a: Vec3, b: Vec3, t: number): Vec3 {
  return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
}

export function cubicBezier3(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, segments = 24): Vec3[] {
  const component = "cubicBezier3";
  const a = vec3(component, "p0", p0);
  const b = vec3(component, "p1", p1);
  const c = vec3(component, "p2", p2);
  const d = vec3(component, "p3", p3);
  if (!Number.isInteger(segments) || segments < 1 || segments > 1024) {
    throw new Error(`${component}: segments must be a whole number from 1 to 1024, got ${segments}`);
  }
  const out: Vec3[] = [];
  for (let i = 0; i <= segments; i++) {
    if (i === 0) {
      out.push([a[0], a[1], a[2]]);
      continue;
    }
    if (i === segments) {
      out.push([d[0], d[1], d[2]]);
      continue;
    }
    const t = i / segments;
    const u = 1 - t;
    const u2 = u * u;
    const t2 = t * t;
    const w0 = u2 * u;
    const w1 = 3 * u2 * t;
    const w2 = 3 * u * t2;
    const w3 = t2 * t;
    out.push([
      w0 * a[0] + w1 * b[0] + w2 * c[0] + w3 * d[0],
      w0 * a[1] + w1 * b[1] + w2 * c[1] + w3 * d[1],
      w0 * a[2] + w1 * b[2] + w2 * c[2] + w3 * d[2],
    ]);
  }
  return out;
}

export function lookAtAngles(from: Vec3, to: Vec3): Vec3 {
  const component = "lookAtAngles";
  const origin = vec3(component, "from", from);
  const target = vec3(component, "to", to);
  const dx = target[0] - origin[0];
  const dy = target[1] - origin[1];
  const dz = target[2] - origin[2];
  const len = Math.hypot(dx, dy, dz);
  if (!(len > 1e-12)) {
    throw new Error(`${component}: from and to must differ`);
  }
  const nx = dx / len;
  const ny = Math.max(-1, Math.min(1, dy / len));
  const nz = dz / len;
  const rxRad = Math.asin(ny);
  const horiz = Math.hypot(nx, nz);
  const ryRad = horiz > 1e-6 ? Math.atan2(-nx, -nz) : 0;
  const deg = (rad: number): number => {
    const value = (rad * 180) / Math.PI;
    return Object.is(value, -0) ? 0 : value;
  };
  return [deg(rxRad), deg(ryRad), 0];
}

type PathRun = { from: number; size: number; start: Vec3; along: Vec3; up: Vec3 };
type PathFrames = { length: number; twist: number; runs: PathRun[] };

function carry(up: Vec3, from: Vec3, to: Vec3): Vec3 {
  const axis = cross(from, to);
  const cos = dot(from, to);
  let turned = up;
  if (1 + cos > 1e-9) {
    const swung = cross(axis, up);
    const k = dot(axis, up) / (1 + cos);
    turned = [up[0] * cos + swung[0] + axis[0] * k, up[1] * cos + swung[1] + axis[1] * k, up[2] * cos + swung[2] + axis[2] * k];
  }
  const lean = dot(turned, to);
  return normalize([turned[0] - to[0] * lean, turned[1] - to[1] * lean, turned[2] - to[2] * lean], "path: cannot keep an up direction");
}

function pathFrames(component: string, path: Vec3[], closed: boolean): PathFrames {
  const tooShort = `${component}: path must have at least 2 different points`;
  if (!Array.isArray(path)) throw new Error(tooShort);
  const points = path.map((p) => vec3(component, "path", p));
  if (closed && points.length > 0) points.push(points[0]);
  const runs: PathRun[] = [];
  let length = 0;
  for (let i = 1; i < points.length; i++) {
    const start = points[i - 1];
    const step: Vec3 = [points[i][0] - start[0], points[i][1] - start[1], points[i][2] - start[2]];
    const size = Math.hypot(...step);
    if (size === 0) continue;
    const along: Vec3 = [step[0] / size, step[1] / size, step[2] / size];
    const last = runs[runs.length - 1];
    const upright = Math.hypot(along[0], along[2]) > 1e-6;
    const up = last
      ? carry(last.up, last.along, along)
      : carry(upright ? [0, 1, 0] : [-Math.sign(along[1]), 0, 0], along, along);
    runs.push({ from: length, size, start, along, up });
    length += size;
  }
  if (runs.length === 0) throw new Error(tooShort);
  let twist = 0;
  if (closed) {
    const first = runs[0];
    const last = runs[runs.length - 1];
    const back = carry(last.up, last.along, first.along);
    twist = Math.atan2(dot(cross(first.up, back), first.along), dot(first.up, back));
  }
  return { length, twist, runs };
}

function pathMatrix(frames: PathFrames, fraction: number): Matrix {
  const at = fraction < 0 || fraction > 1 ? fraction - Math.floor(fraction) : fraction;
  const distance = at * frames.length;
  let low = 0;
  let high = frames.runs.length - 1;
  while (low < high) {
    const middle = (low + high + 1) >> 1;
    if (frames.runs[middle].from <= distance) low = middle;
    else high = middle - 1;
  }
  const { from, size, start, along, up } = frames.runs[low];
  const travelled = Math.min(size, distance - from);
  const roll = -frames.twist * at;
  const side = cross(along, up);
  const cos = Math.cos(roll);
  const sin = Math.sin(roll);
  const top: Vec3 = [up[0] * cos + side[0] * sin, up[1] * cos + side[1] * sin, up[2] * cos + side[2] * sin];
  const front = cross(along, top);
  return [
    along[0], along[1], along[2], 0,
    top[0], top[1], top[2], 0,
    front[0], front[1], front[2], 0,
    start[0] + along[0] * travelled, start[1] + along[1] * travelled, start[2] + along[2] * travelled, 1,
  ];
}

function anglesOf(m: Matrix): Vec3 {
  const degrees = 180 / Math.PI;
  const rx = Math.asin(Math.max(-1, Math.min(1, -m[9])));
  if (Math.hypot(m[8], m[10]) < 1e-9) return [rx * degrees, Math.atan2(-m[2], m[0]) * degrees, 0];
  return [rx * degrees, Math.atan2(m[8], m[10]) * degrees, Math.atan2(m[1], m[5]) * degrees];
}

export function pointOnPath3(path: Vec3[], t: number): { position: Vec3; rotation: Vec3 } {
  const component = "pointOnPath3";
  const fraction = Math.max(0, Math.min(1, finite(component, "t", t)));
  const m = pathMatrix(pathFrames(component, path, false), fraction);
  return { position: [m[12], m[13], m[14]], rotation: anglesOf(m) };
}

export function pathInstances(
  path: Vec3[],
  options: { count: number; offset?: number; spacing?: number; scale?: number | Vec3; closed?: boolean },
): Instances3D {
  const component = "pathInstances";
  const { count } = options;
  if (!Number.isInteger(count) || count < 1 || count > 10000) {
    throw new Error(`${component}: count must be a whole number from 1 to 10000, got ${count}`);
  }
  const offset = finite(component, "offset", options.offset ?? 0);
  const closed = boolean(component, "closed", options.closed ?? false);
  const frames = pathFrames(component, path, closed);
  const gaps = closed ? count : Math.max(1, count - 1);
  const step = options.spacing === undefined ? 1 / gaps : positive(component, "spacing", options.spacing) / frames.length;
  const sized = transform([0, 0, 0], [0, 0, 0], scale3(component, options.scale));
  return { matrices: Array.from({ length: count }, (_, index) => multiply(pathMatrix(frames, index * step + offset), sized)) };
}

function instanceColors(component: string, total: number, colors: ColorInput3D[] | undefined): ColorInput3D[] | undefined {
  if (colors === undefined) return undefined;
  if (!Array.isArray(colors) || colors.length === 0) {
    throw new Error(`${component}: colors must be a non-empty array`);
  }
  for (const item of colors) colorInputJson(component, item);
  return Array.from({ length: total }, (_, i) => colors[i % colors.length]);
}

export function ringInstances(
  count: number,
  radius: number,
  options: { y?: number; faceCenter?: boolean; scale?: number | Vec3; colors?: ColorInput3D[] } = {},
): Instances3D {
  const component = "ringInstances";
  if (!Number.isInteger(count) || count < 1) {
    throw new Error(`${component}: count must be a positive integer, got ${count}`);
  }
  const r = positive(component, "radius", radius);
  const y = finite(component, "y", options.y ?? 0);
  const faceCenter = options.faceCenter ?? false;
  if (typeof faceCenter !== "boolean") {
    throw new Error(`${component}: faceCenter must be true or false, got ${String(faceCenter)}`);
  }
  const scale = scale3(component, options.scale);
  const center: Vec3 = [0, y, 0];
  const matrices: number[][] = [];
  for (let i = 0; i < count; i++) {
    const angle = (i / count) * Math.PI * 2;
    const position: Vec3 = [r * Math.cos(angle), y, r * Math.sin(angle)];
    const rotation: Vec3 = faceCenter ? lookAtAngles(position, center) : [0, 0, 0];
    matrices.push(transform(position, rotation, scale));
  }
  const colors = instanceColors(component, count, options.colors);
  return colors === undefined ? { matrices } : { matrices, colors };
}

export function gridInstances(
  rows: number,
  cols: number,
  spacing: number | [number, number] = 1,
  options: { y?: number; scale?: number | Vec3; colors?: ColorInput3D[] } = {},
): Instances3D {
  const component = "gridInstances";
  if (!Number.isInteger(rows) || rows < 1) {
    throw new Error(`${component}: rows must be a positive integer, got ${rows}`);
  }
  if (!Number.isInteger(cols) || cols < 1) {
    throw new Error(`${component}: cols must be a positive integer, got ${cols}`);
  }
  let sx: number;
  let sz: number;
  if (typeof spacing === "number") {
    sx = positive(component, "spacing", spacing);
    sz = sx;
  } else {
    const pair = vec2(component, "spacing", spacing);
    sx = positive(component, "spacing", pair[0]);
    sz = positive(component, "spacing", pair[1]);
  }
  const y = finite(component, "y", options.y ?? 0);
  const scale = scale3(component, options.scale);
  const halfCols = (cols - 1) * 0.5;
  const halfRows = (rows - 1) * 0.5;
  const matrices: number[][] = [];
  for (let row = 0; row < rows; row++) {
    const z = (row - halfRows) * sz;
    for (let col = 0; col < cols; col++) {
      const x = (col - halfCols) * sx;
      matrices.push(transform([x, y, z], [0, 0, 0], scale));
    }
  }
  const colors = instanceColors(component, rows * cols, options.colors);
  return colors === undefined ? { matrices } : { matrices, colors };
}

export function shaderMaterial(wgsl: string, options: ShaderMaterialOptions3D = {}): Material3D {
  if (options.maps !== undefined) validateShaderMaps("shaderMaterial", options.maps);
  const compiledWgsl =
    options.defines !== undefined || options.includes !== undefined
      ? compileShaderDefines(wgsl, options.defines, options.includes)
      : wgsl;
  const compiledVertex =
    options.vertexWgsl !== undefined && (options.defines !== undefined || options.includes !== undefined)
      ? compileShaderDefines(options.vertexWgsl, options.defines, options.includes)
      : options.vertexWgsl;
  const mat: Material3D = {
    shader: {
      wgsl: compiledWgsl,
      ...(compiledVertex !== undefined ? { vertexWgsl: compiledVertex } : {}),
      ...(options.time !== undefined ? { time: options.time } : {}),
      ...(options.uniforms !== undefined ? { uniforms: options.uniforms } : {}),
      ...(options.maps !== undefined ? { maps: options.maps } : {}),
      ...(options.transparent !== undefined ? { transparent: options.transparent } : {}),
    },
  };
  if (options.blending !== undefined) mat.blending = options.blending;
  if (options.doubleSided !== undefined) mat.doubleSided = options.doubleSided;
  if (options.map !== undefined) mat.map = options.map;
  if (options.clipPlane !== undefined) mat.clipPlane = options.clipPlane;
  if (options.wireframe !== undefined) mat.wireframe = options.wireframe;
  if (options.flatShading !== undefined) mat.flatShading = options.flatShading;
  if (options.color !== undefined) mat.color = options.color;
  if (options.opacity !== undefined) mat.opacity = options.opacity;
  if (options.renderOrder !== undefined) mat.renderOrder = options.renderOrder;
  if (options.depthWrite !== undefined) mat.depthWrite = options.depthWrite;
  return mat;
}

export function surfaceMaterial(wgsl: string, options: SurfaceMaterialOptions3D = {}): Material3D {
  if (options.maps !== undefined) validateShaderMaps("surfaceMaterial", options.maps);
  const compiledWgsl =
    options.defines !== undefined || options.includes !== undefined
      ? compileShaderDefines(wgsl, options.defines, options.includes)
      : wgsl;
  const mat: Material3D = {
    shader: {
      wgsl: compiledWgsl,
      surface: true,
      ...(options.time !== undefined ? { time: options.time } : {}),
      ...(options.uniforms !== undefined ? { uniforms: options.uniforms } : {}),
      ...(options.maps !== undefined ? { maps: options.maps } : {}),
    },
  };
  if (options.map !== undefined) mat.map = options.map;
  return mat;
}

export function lambertMaterial(options: Omit<Material3D, "metalness" | "roughness"> = {}): Material3D {
  return { ...options, metalness: 0, roughness: 1 };
}

export function phongMaterial(options: Material3D & { shininess?: number } = {}): Material3D {
  const { shininess = 30, ...rest } = options;
  const s = Math.max(0, finite("phongMaterial", "shininess", shininess));
  const roughness = Math.min(1, Math.max(0.04, Math.sqrt(2 / (s + 2))));
  return { roughness, ...rest };
}

export function depthMaterial(): Material3D {
  return shaderMaterial(
    "fn shade_custom(input: CustomInput) -> vec4f { let d = clamp(length(input.world - input.eye) / 20.0, 0.0, 1.0); let v = 1.0 - d; return vec4f(v, v, v, 1.0); }",
  );
}

export function normalMaterial(): Material3D {
  return shaderMaterial(
    "fn shade_custom(input: CustomInput) -> vec4f { let n = normalize(input.normal) * 0.5 + vec3f(0.5, 0.5, 0.5); return vec4f(n, 1.0); }",
  );
}

export function quadraticBezier3(p0: Vec3, p1: Vec3, p2: Vec3, t: number): Vec3 {
  const component = "quadraticBezier3";
  const a = vec3(component, "p0", p0);
  const b = vec3(component, "p1", p1);
  const c = vec3(component, "p2", p2);
  const u = finite(component, "t", t);
  const inv = 1 - u;
  const w0 = inv * inv;
  const w1 = 2 * inv * u;
  const w2 = u * u;
  return [
    w0 * a[0] + w1 * b[0] + w2 * c[0],
    w0 * a[1] + w1 * b[1] + w2 * c[1],
    w0 * a[2] + w1 * b[2] + w2 * c[2],
  ];
}

export function sampleQuadraticBezier3(p0: Vec3, p1: Vec3, p2: Vec3, segments = 24): Vec3[] {
  const component = "sampleQuadraticBezier3";
  if (!Number.isInteger(segments) || segments < 1 || segments > 1024) {
    throw new Error(`${component}: segments must be a whole number from 1 to 1024, got ${segments}`);
  }
  const out: Vec3[] = [];
  for (let i = 0; i <= segments; i++) {
    out.push(quadraticBezier3(p0, p1, p2, i / segments));
  }
  return out;
}

export function lineCurve3(p0: Vec3, p1: Vec3, t: number): Vec3 {
  const component = "lineCurve3";
  const a = vec3(component, "p0", p0);
  const b = vec3(component, "p1", p1);
  return lerpVec3(a, b, finite(component, "t", t));
}

export function ellipseCurve(
  cx: number,
  cy: number,
  rx: number,
  ry: number,
  startAngle: number,
  endAngle: number,
  t: number,
  clockwise = false,
  rotation = 0,
): Vec2 {
  const twoPi = Math.PI * 2;
  let deltaAngle = endAngle - startAngle;
  const samePoints = Math.abs(deltaAngle) < Number.EPSILON;
  while (deltaAngle < 0) deltaAngle += twoPi;
  while (deltaAngle > twoPi) deltaAngle -= twoPi;
  if (deltaAngle < Number.EPSILON) {
    deltaAngle = samePoints ? 0 : twoPi;
  }
  if (clockwise && !samePoints) {
    deltaAngle = deltaAngle === twoPi ? -twoPi : deltaAngle - twoPi;
  }
  const angle = startAngle + t * deltaAngle;
  let x = cx + rx * Math.cos(angle);
  let y = cy + ry * Math.sin(angle);
  if (rotation !== 0) {
    const cos = Math.cos(rotation);
    const sin = Math.sin(rotation);
    const dx = x - cx;
    const dy = y - cy;
    x = dx * cos - dy * sin + cx;
    y = dx * sin + dy * cos + cy;
  }
  return [x, y];
}

export function arcCurve(
  cx: number,
  cy: number,
  radius: number,
  startAngle: number,
  endAngle: number,
  t: number,
  clockwise = false,
): Vec2 {
  return ellipseCurve(cx, cy, radius, radius, startAngle, endAngle, t, clockwise, 0);
}

export function createCurvePath(curves: ReadonlyArray<(t: number) => Vec3>): (t: number) => Vec3 {
  if (!Array.isArray(curves) || curves.length === 0) {
    throw new Error("createCurvePath: curves must contain at least one curve");
  }
  const count = curves.length;
  return (t: number): Vec3 => {
    const u = Math.max(0, Math.min(1, finite("createCurvePath", "t", t)));
    if (u >= 1) return curves[count - 1](1);
    const scaled = u * count;
    const index = Math.min(count - 1, Math.floor(scaled));
    return curves[index](scaled - index);
  };
}

export function sampleCurvePath(curves: ReadonlyArray<(t: number) => Vec3>, segments = 32): Vec3[] {
  const component = "sampleCurvePath";
  if (!Number.isInteger(segments) || segments < 1 || segments >= MAX_SPLINE_POINTS) {
    throw new Error(`${component}: segments must be a whole number from 1 to ${MAX_SPLINE_POINTS - 1}, got ${segments}`);
  }
  const path = createCurvePath(curves);
  const out: Vec3[] = [];
  for (let i = 0; i <= segments; i++) out.push(path(i / segments));
  return out;
}

export type Box3 = { min: Vec3; max: Vec3 };

export function box3FromPoints(points: readonly Vec3[]): Box3 {
  if (!Array.isArray(points) || points.length === 0) {
    return {
      min: [Infinity, Infinity, Infinity],
      max: [-Infinity, -Infinity, -Infinity],
    };
  }
  let minX = Infinity, minY = Infinity, minZ = Infinity;
  let maxX = -Infinity, maxY = -Infinity, maxZ = -Infinity;
  for (let i = 0; i < points.length; i++) {
    const [x, y, z] = vec3("box3FromPoints", "points", points[i]);
    if (x < minX) minX = x;
    if (y < minY) minY = y;
    if (z < minZ) minZ = z;
    if (x > maxX) maxX = x;
    if (y > maxY) maxY = y;
    if (z > maxZ) maxZ = z;
  }
  return { min: [minX, minY, minZ], max: [maxX, maxY, maxZ] };
}

export function box3Expand(box: Box3, amount: number | Vec3): Box3 {
  const [ex, ey, ez]: Vec3 =
    typeof amount === "number"
      ? (() => {
          const v = finite("box3Expand", "amount", amount);
          return [v, v, v];
        })()
      : vec3("box3Expand", "amount", amount);
  return {
    min: [box.min[0] - ex, box.min[1] - ey, box.min[2] - ez],
    max: [box.max[0] + ex, box.max[1] + ey, box.max[2] + ez],
  };
}

export function box3Center(box: Box3): Vec3 {
  return [(box.min[0] + box.max[0]) * 0.5, (box.min[1] + box.max[1]) * 0.5, (box.min[2] + box.max[2]) * 0.5];
}

export function box3Size(box: Box3): Vec3 {
  return [box.max[0] - box.min[0], box.max[1] - box.min[1], box.max[2] - box.min[2]];
}

export function box3ContainsPoint(box: Box3, point: Vec3): boolean {
  return (
    point[0] >= box.min[0] &&
    point[0] <= box.max[0] &&
    point[1] >= box.min[1] &&
    point[1] <= box.max[1] &&
    point[2] >= box.min[2] &&
    point[2] <= box.max[2]
  );
}

export function box3IntersectsBox(a: Box3, b: Box3): boolean {
  return (
    a.max[0] >= b.min[0] &&
    a.min[0] <= b.max[0] &&
    a.max[1] >= b.min[1] &&
    a.min[1] <= b.max[1] &&
    a.max[2] >= b.min[2] &&
    a.min[2] <= b.max[2]
  );
}

export type Sphere3D = { center: Vec3; radius: number };

export function sphereFromPoints(points: readonly Vec3[]): Sphere3D {
  if (!Array.isArray(points) || points.length === 0) {
    return { center: [0, 0, 0], radius: 0 };
  }
  const center = box3Center(box3FromPoints(points));
  let maxDistSq = 0;
  for (let i = 0; i < points.length; i++) {
    const p = points[i];
    const dx = p[0] - center[0];
    const dy = p[1] - center[1];
    const dz = p[2] - center[2];
    const d2 = dx * dx + dy * dy + dz * dz;
    if (d2 > maxDistSq) maxDistSq = d2;
  }
  return { center, radius: Math.sqrt(maxDistSq) };
}

export function sphereIntersectsSphere(a: Sphere3D, b: Sphere3D): boolean {
  const dx = a.center[0] - b.center[0];
  const dy = a.center[1] - b.center[1];
  const dz = a.center[2] - b.center[2];
  const rSum = a.radius + b.radius;
  return dx * dx + dy * dy + dz * dz <= rSum * rSum;
}

export function sphereContainsPoint(sphere: Sphere3D, point: Vec3): boolean {
  const dx = point[0] - sphere.center[0];
  const dy = point[1] - sphere.center[1];
  const dz = point[2] - sphere.center[2];
  return dx * dx + dy * dy + dz * dz <= sphere.radius * sphere.radius;
}

export function unprojectFromScreen(point: ScreenPoint, camera: Camera3D, width: number, height: number): Vec3 {
  const component = "unprojectFromScreen";
  if (camera.projection !== undefined) {
    throw new Error(`${component}: does not take camera projection equirect`);
  }
  const w = positive(component, "width", width);
  const h = positive(component, "height", height);
  const eye = vec3(component, "camera position", camera.position);
  const target = vec3(component, "camera target", camera.target);
  const forward = normalize(sub(target, eye), `${component}: the camera position and target must differ`);
  const requested = camera.up === undefined ? ([0, 1, 0] as Vec3) : vec3(component, "camera up", camera.up);
  const up = cameraUp(forward, normalize(requested, `${component}: the camera up must not be zero`));
  const right = normalize(cross(forward, up), `${component}: the camera up must not be zero`);
  const upward = cross(right, forward);
  const aspect = w / h;
  const near = camera.near ?? 0.1;
  const far = camera.far ?? 100;
  const ndcX = (finite(component, "point.x", point.x) / w) * 2 - 1;
  const ndcY = 1 - (finite(component, "point.y", point.y) / h) * 2;
  const depth = finite(component, "point.depth", point.depth);
  let x: number;
  let y: number;
  let z: number;
  if (camera.orthoHeight !== undefined) {
    const orthoHeight = positive(component, "camera orthoHeight", camera.orthoHeight);
    const halfH = orthoHeight * 0.5;
    const halfW = halfH * aspect;
    x = ndcX * halfW;
    y = ndcY * halfH;
    z = near + depth * (far - near);
  } else {
    const fovY = (cameraFov(component, camera, { width: w, height: h }) * Math.PI) / 180;
    const focal = 1 / Math.tan(fovY / 2);
    const denom = far - depth * (far - near);
    if (Math.abs(denom) < 1e-12) return [Number.NaN, Number.NaN, Number.NaN];
    z = (far * near) / denom;
    x = (ndcX * aspect * z) / focal;
    y = (ndcY * z) / focal;
  }
  return [
    eye[0] + right[0] * x + upward[0] * y + forward[0] * z,
    eye[1] + right[1] * x + upward[1] * y + forward[1] * z,
    eye[2] + right[2] * x + upward[2] * y + forward[2] * z,
  ];
}

export function rayFromScreen(
  x: number,
  y: number,
  camera: Camera3D,
  width: number,
  height: number,
): { origin: Vec3; direction: Vec3 } {
  const component = "rayFromScreen";
  const eye = vec3(component, "camera position", camera.position);
  const target = vec3(component, "camera target", camera.target);
  const forward = normalize(sub(target, eye), `${component}: the camera position and target must differ`);
  if (camera.orthoHeight !== undefined) {
    return { origin: unprojectFromScreen({ x, y, depth: 0 }, camera, width, height), direction: forward };
  }
  const farPoint = unprojectFromScreen({ x, y, depth: 1 }, camera, width, height);
  return { origin: eye, direction: normalize(sub(farPoint, eye), `${component}: invalid ray direction`) };
}

export function intersectRayPlane(
  ray: { origin: Vec3; direction: Vec3 },
  plane: { normal: Vec3; constant: number },
): Vec3 | null {
  const denom = dot(plane.normal, ray.direction);
  if (Math.abs(denom) < 1e-12) return null;
  const t = -(dot(plane.normal, ray.origin) + plane.constant) / denom;
  if (t < 0) return null;
  return [ray.origin[0] + ray.direction[0] * t, ray.origin[1] + ray.direction[1] * t, ray.origin[2] + ray.direction[2] * t];
}

export function intersectRaySphere(ray: { origin: Vec3; direction: Vec3 }, sphere: Sphere3D): Vec3 | null {
  const oc = sub(ray.origin, sphere.center);
  const a = dot(ray.direction, ray.direction);
  const b = dot(oc, ray.direction);
  const c = dot(oc, oc) - sphere.radius * sphere.radius;
  const disc = b * b - a * c;
  if (disc < 0 || a === 0) return null;
  const sqrtDisc = Math.sqrt(disc);
  let t = (-b - sqrtDisc) / a;
  if (t < 0) t = (-b + sqrtDisc) / a;
  if (t < 0) return null;
  return [ray.origin[0] + ray.direction[0] * t, ray.origin[1] + ray.direction[1] * t, ray.origin[2] + ray.direction[2] * t];
}

export function intersectRayBox(ray: { origin: Vec3; direction: Vec3 }, box: Box3): Vec3 | null {
  let tmin = -Infinity;
  let tmax = Infinity;
  for (let i = 0; i < 3; i++) {
    const o = ray.origin[i];
    const d = ray.direction[i];
    if (Math.abs(d) < 1e-12) {
      if (o < box.min[i] || o > box.max[i]) return null;
    } else {
      const inv = 1 / d;
      let t1 = (box.min[i] - o) * inv;
      let t2 = (box.max[i] - o) * inv;
      if (t1 > t2) {
        const tmp = t1;
        t1 = t2;
        t2 = tmp;
      }
      if (t1 > tmin) tmin = t1;
      if (t2 < tmax) tmax = t2;
      if (tmin > tmax) return null;
    }
  }
  if (tmax < 0) return null;
  const t = tmin >= 0 ? tmin : tmax;
  return [ray.origin[0] + ray.direction[0] * t, ray.origin[1] + ray.direction[1] * t, ray.origin[2] + ray.direction[2] * t];
}

export function intersectRayTriangle(
  ray: { origin: Vec3; direction: Vec3 },
  a: Vec3,
  b: Vec3,
  c: Vec3,
  backfaceCulling = false,
): Vec3 | null {
  const e1 = sub(b, a);
  const e2 = sub(c, a);
  const h = cross(ray.direction, e2);
  const det = dot(e1, h);
  if (backfaceCulling ? det < 1e-12 : Math.abs(det) < 1e-12) return null;
  const invDet = 1 / det;
  const s = sub(ray.origin, a);
  const u = invDet * dot(s, h);
  if (u < 0 || u > 1) return null;
  const q = cross(s, e1);
  const v = invDet * dot(ray.direction, q);
  if (v < 0 || u + v > 1) return null;
  const t = invDet * dot(e2, q);
  if (t < 1e-12) return null;
  return [ray.origin[0] + ray.direction[0] * t, ray.origin[1] + ray.direction[1] * t, ray.origin[2] + ray.direction[2] * t];
}

export function shapeArea(points: readonly Vec2[]): number {
  const n = points.length;
  let a = 0;
  for (let p = n - 1, q = 0; q < n; p = q++) {
    a += points[p][0] * points[q][1] - points[q][0] * points[p][1];
  }
  return a * 0.5;
}

export function isClockWise(points: readonly Vec2[]): boolean {
  return shapeArea(points) < 0;
}

function pointInTri2D(p: Vec2, a: Vec2, b: Vec2, c: Vec2): boolean {
  const cross2 = (o: Vec2, u: Vec2, v: Vec2): number => (u[0] - o[0]) * (v[1] - o[1]) - (u[1] - o[1]) * (v[0] - o[0]);
  const d1 = cross2(p, a, b);
  const d2 = cross2(p, b, c);
  const d3 = cross2(p, c, a);
  const hasNeg = d1 < 0 || d2 < 0 || d3 < 0;
  const hasPos = d1 > 0 || d2 > 0 || d3 > 0;
  return !(hasNeg && hasPos);
}

function bridgeHole(outer: number[], hole: number[], coords: readonly Vec2[]): number[] {
  let hx = -Infinity;
  let holePos = 0;
  for (let i = 0; i < hole.length; i++) {
    const x = coords[hole[i]][0];
    if (x > hx) {
      hx = x;
      holePos = i;
    }
  }
  const m = coords[hole[holePos]];
  let bestDist = Infinity;
  let bridgePos = -1;
  let intersectX = Infinity;
  for (let i = 0; i < outer.length; i++) {
    const a = coords[outer[i]];
    const b = coords[outer[(i + 1) % outer.length]];
    if ((a[1] <= m[1] && b[1] > m[1]) || (b[1] <= m[1] && a[1] > m[1])) {
      const ix = a[0] + ((m[1] - a[1]) / (b[1] - a[1])) * (b[0] - a[0]);
      if (ix >= m[0] && ix < intersectX) {
        intersectX = ix;
        bridgePos = a[0] >= b[0] ? i : (i + 1) % outer.length;
      }
    }
  }
  if (bridgePos === -1) {
    for (let i = 0; i < outer.length; i++) {
      const p = coords[outer[i]];
      const dx = p[0] - m[0];
      const dy = p[1] - m[1];
      const d = dx * dx + dy * dy;
      if (d < bestDist) {
        bestDist = d;
        bridgePos = i;
      }
    }
  } else {
    const p = coords[outer[bridgePos]];
    const tanVertex: Vec2 = [intersectX, m[1]];
    let minAngle = Infinity;
    for (let i = 0; i < outer.length; i++) {
      const v = coords[outer[i]];
      if (v[0] >= m[0] && v[0] <= Math.max(p[0], intersectX) && pointInTri2D(v, m, tanVertex, p)) {
        const angle = Math.abs(v[1] - m[1]) / Math.max(v[0] - m[0], 1e-12);
        if (angle < minAngle) {
          minAngle = angle;
          bridgePos = i;
        }
      }
    }
  }
  const merged: number[] = [];
  for (let i = 0; i <= bridgePos; i++) merged.push(outer[i]);
  for (let i = 0; i <= hole.length; i++) merged.push(hole[(holePos + i) % hole.length]);
  merged.push(outer[bridgePos]);
  for (let i = bridgePos + 1; i < outer.length; i++) merged.push(outer[i]);
  return merged;
}

function dedupeRingIndices(ring: readonly Vec2[], offset: number): number[] {
  const out: number[] = [];
  for (let i = 0; i < ring.length; i++) {
    const p = ring[i];
    if (out.length > 0) {
      const prev = ring[out[out.length - 1] - offset];
      if (Math.abs(p[0] - prev[0]) < 1e-12 && Math.abs(p[1] - prev[1]) < 1e-12) continue;
    }
    out.push(offset + i);
  }
  if (out.length > 1) {
    const first = ring[out[0] - offset];
    const last = ring[out[out.length - 1] - offset];
    if (Math.abs(first[0] - last[0]) < 1e-12 && Math.abs(first[1] - last[1]) < 1e-12) out.pop();
  }
  return out;
}

export function triangulateShape(contour: readonly Vec2[], holes: readonly (readonly Vec2[])[] = []): number[][] {
  const coords: Vec2[] = [];
  for (let i = 0; i < contour.length; i++) coords.push([contour[i][0], contour[i][1]]);
  let poly = dedupeRingIndices(contour, 0);
  if (poly.length < 3) return [];
  if (shapeArea(poly.map((idx) => coords[idx])) < 0) poly.reverse();
  const holeRings: { maxX: number; indices: number[] }[] = [];
  for (let h = 0; h < holes.length; h++) {
    const offset = coords.length;
    const hole = holes[h];
    for (let i = 0; i < hole.length; i++) coords.push([hole[i][0], hole[i][1]]);
    const indices = dedupeRingIndices(hole, offset);
    if (indices.length < 3) continue;
    if (shapeArea(indices.map((idx) => coords[idx])) > 0) indices.reverse();
    let maxX = -Infinity;
    for (let i = 0; i < indices.length; i++) maxX = Math.max(maxX, coords[indices[i]][0]);
    holeRings.push({ maxX, indices });
  }
  holeRings.sort((a, b) => b.maxX - a.maxX);
  for (let h = 0; h < holeRings.length; h++) {
    poly = bridgeHole(poly, holeRings[h].indices, coords);
  }
  const triangles: number[][] = [];
  const cross2 = (a: Vec2, b: Vec2, c: Vec2): number => (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
  let guard = poly.length * poly.length + 16;
  let i = 0;
  while (poly.length > 3 && guard-- > 0) {
    const n = poly.length;
    const prevIdx = poly[(i + n - 1) % n];
    const currIdx = poly[i % n];
    const nextIdx = poly[(i + 1) % n];
    const a = coords[prevIdx];
    const b = coords[currIdx];
    const c = coords[nextIdx];
    if (cross2(a, b, c) > 1e-12) {
      let contains = false;
      for (let j = 0; j < n; j++) {
        const testIdx = poly[j];
        if (testIdx === prevIdx || testIdx === currIdx || testIdx === nextIdx) continue;
        if (pointInTri2D(coords[testIdx], a, b, c)) {
          contains = true;
          break;
        }
      }
      if (!contains) {
        triangles.push([prevIdx, currIdx, nextIdx]);
        poly.splice(i % n, 1);
        i = 0;
        continue;
      }
    }
    i = (i + 1) % n;
  }
  if (poly.length === 3) {
    triangles.push([poly[0], poly[1], poly[2]]);
  }
  return triangles;
}

function expandShaderIncludes(
  wgsl: string,
  includes: Record<string, string> | undefined,
  depth: number,
): string {
  if (!includes) return wgsl;
  if (depth > 16) throw new Error("compileShaderDefines: #include nesting exceeded 16 levels");
  return wgsl.replace(/^[ \t]*#include[ \t]*<([^>]+)>[ \t]*$/gm, (_match, rawName: string) => {
    const name = rawName.trim();
    const snippet = includes[name];
    if (snippet === undefined) {
      throw new Error(`compileShaderDefines: unknown #include <${name}>`);
    }
    return expandShaderIncludes(snippet, includes, depth + 1);
  });
}

export function compileShaderDefines(
  wgsl: string,
  defines?: Record<string, string | number | boolean>,
  includes?: Record<string, string>,
): string {
  const expanded = expandShaderIncludes(wgsl, includes, 0);
  const defs = defines ?? {};
  const isDefined = (name: string): boolean => {
    if (!Object.prototype.hasOwnProperty.call(defs, name)) return false;
    return defs[name] !== false;
  };
  const activeEntries: [RegExp, string][] = [];
  for (const key of Object.keys(defs).sort((a, b) => b.length - a.length)) {
    const val = defs[key];
    if (val === false || !SHADER_IDENT.test(key)) continue;
    activeEntries.push([new RegExp(`\\b${key}\\b`, "g"), val === true ? "1" : String(val)]);
  }
  const lines = expanded.split(/\r?\n/);
  const stack: { parentActive: boolean; active: boolean; matched: boolean }[] = [];
  const currentlyActive = (): boolean => (stack.length === 0 ? true : stack[stack.length - 1].active);
  const out: string[] = [];
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const ifdefMatch = /^[ \t]*#ifdef[ \t]+([A-Za-z_][A-Za-z0-9_]*)[ \t]*$/.exec(line);
    if (ifdefMatch) {
      const parentActive = currentlyActive();
      const matched = isDefined(ifdefMatch[1]);
      stack.push({ parentActive, active: parentActive && matched, matched });
      continue;
    }
    const ifndefMatch = /^[ \t]*#ifndef[ \t]+([A-Za-z_][A-Za-z0-9_]*)[ \t]*$/.exec(line);
    if (ifndefMatch) {
      const parentActive = currentlyActive();
      const matched = !isDefined(ifndefMatch[1]);
      stack.push({ parentActive, active: parentActive && matched, matched });
      continue;
    }
    if (/^[ \t]*#else[ \t]*$/.test(line)) {
      if (stack.length === 0) throw new Error("compileShaderDefines: unmatched #else");
      const top = stack[stack.length - 1];
      top.active = top.parentActive && !top.matched;
      top.matched = true;
      continue;
    }
    if (/^[ \t]*#endif[ \t]*$/.test(line)) {
      if (stack.length === 0) throw new Error("compileShaderDefines: unmatched #endif");
      stack.pop();
      continue;
    }
    if (!currentlyActive()) continue;
    let processed = line;
    for (let j = 0; j < activeEntries.length; j++) {
      processed = processed.replace(activeEntries[j][0], activeEntries[j][1]);
    }
    out.push(processed);
  }
  if (stack.length !== 0) throw new Error("compileShaderDefines: unclosed #ifdef or #ifndef");
  return out.join("\n");
}

export const materials: Record<"chrome" | "gold" | "plastic" | "matte" | "glass", Material3D> = {
  chrome: { color: "#e6e9ee", metalness: 1, roughness: 0.12 },
  gold: { color: "#e9b44c", metalness: 1, roughness: 0.22 },
  plastic: { color: "#d9473a", metalness: 0, roughness: 0.35 },
  matte: { color: "#d8d8d4", metalness: 0, roughness: 0.85 },
  glass: { color: "#cfe8ff", metalness: 0, roughness: 0.05, transmission: 1, ior: 1.5, thickness: 0.5 },
};

function sub(a: Vec3, b: Vec3): Vec3 {
  return [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
}

function dot(a: Vec3, b: Vec3): number {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}

function cross(a: Vec3, b: Vec3): Vec3 {
  return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
}

function normalize(a: Vec3, message: string): Vec3 {
  const length = Math.hypot(a[0], a[1], a[2]);
  if (!(length > 0)) throw new Error(message);
  return [a[0] / length, a[1] / length, a[2] / length];
}

function cameraUp(forward: Vec3, requested: Vec3): Vec3 {
  if (Math.hypot(...cross(forward, requested)) > 1e-6) return requested;
  return Math.abs(forward[2]) < 0.9 ? [0, 0, 1] : [1, 0, 0];
}
