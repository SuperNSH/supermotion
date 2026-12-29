# Porting Guide: GLSL, Three.js & Canvas 2D to Super Motion

This guide covers porting shaders, Three.js scenes, Canvas 2D routines, and custom rendering logic into Super Motion (`skills/supermotion/reference/porting.md`).

---

## 1. Mapping Table: GLSL, Three.js & Canvas 2D to Super Motion

| Source Concept | GLSL / Three.js / Canvas 2D | Super Motion Equivalent |
|---|---|---|
| Frag coords & resolution | `gl_FragCoord.xy / uRes` (y-up) | `uv` (y-down; invert `uv.y` where needed) |
| Texture sampling | `texture(tex, uv)` | `sample_<name>(uv)` (`load_<name>(cell)` for unfiltered 3D LUTs) |
| Modulo operation | `mod(a, b)` | `a - b * floor(a / b)` (WGSL `%` differs for negative operands) |
| Uniform arrays | `float x[3]` | `vec4f` or individual scalar/vector uniforms |
| Time uniform | `uTime` | Pass `frame() / fps` as a uniform |
| Rotation angles | Radians | Degrees (`[rx, ry, rz]` in degrees on 3D components) |
| Post-processing pipeline | `EffectComposer` chain | `Scene3D` props first, then `<Effects>` / `Fx.*` |
| Multiple render targets | Second render target / MRT | `sceneTexture` or secondary element in `Fx.custom` `maps` |
| PBR materials & lighting | Standard/physical materials, glass, clearcoat, shadow maps, soft shadows, `ShadowMaterial`, `RectAreaLight`, HDR env, AO, bloom, DoF, tone mapping, glTF | Built-in Super Motion equivalents (`material={{ roughness, metalness, clearcoat, ... }}`, `shadows`, `rectArea` lights, environment presets) |
| Shaders & custom geometry | `onBeforeCompile`, `ShaderMaterial`, extrude, lathe, tube, instancing, custom geometry, marching cubes (`Sdf3D`) | `surfaceMaterial`, `Points3D`, `<Mesh subdivide>`, built-in geometries |
| Passes & helpers | Depth/normal/mask passes, reflector, clipping planes | `Scene3D output`, object IDs, mattes |

---

## 2. API Reference: New Porting Primitives (F1–F9)

- **F1: `Fx.custom({ source, uniforms, maps })`**
  Custom WGSL post-processing effect. Supports 1–3 named maps packed in a sorted 2×2 grid. Enforces a 4096 device-pixel limit (fails loudly if exceeded); fully safe for splitting and chaining.
- **F2: `canvasTexture(name, width, height, draw, options)`**
  Creates a live procedural canvas texture. Pixel size ranges from `1` to `8192` (ignoring `--scale`). Duplicate names fail at bundle time. Cached automatically by drawing hash and loaded fonts.
- **F3: `shaderMaterial` / `surfaceMaterial` `maps`**
  Custom 3D shader material texture sampling. Supports 1–4 named maps accessed via `sample_<name>(uv)` and `load_<name>(cell)`. Linear filtering by default unless `color: true` is set. `vertexWgsl` cannot sample textures. Unsupported under `--renderer cpu` (fails with an explicit error).
- **F4: `OffscreenCanvas.convertToBlob`**
  Supported in headless renders for exporting PNG image blobs, bounded by standard size limits.
- **F5: `usePixelImage` and `usePixels`**
  Setup-only pixel data access hooks. Note that JS pixel loops over 1080p are roughly 8× slower than Node native execution; use WGSL shaders for per-frame pixel processing.
- **F6: `canvasCompat(cx)`**
  Enhances a 2D Canvas context with compatibility methods and properties: `letterSpacing`, `getTransform`/`setTransform`, `actualBoundingBox*`, and shadow-only `filter: blur()`. Unsupported APIs throw explicit errors rather than failing silently.
- **F7: Multi-Texture Limits**
  Shaders requiring more than 4 textures in a single pass are currently deferred pending multi-texture `ShaderEffect` support. Where practical, split shader logic into two `Fx.custom` passes.
- **F8: Blend Modes**
  `blending: "multiply"` is supported on materials, sprites, and points in both CPU and GPU renderers (refused by the path tracer).
- **F9: `Points3D` Custom Shaders & Attributes**
  Instanced point clouds supporting custom shader functions (`fn shade_point(p: PointInput) -> vec4f`) and up to 4 float attributes per point. Not supported under `--renderer cpu` (fails explicitly).

---

## 3. Recommended Porting Path

1. **Risograph:** Recommended as the first reference port (single fragment shader, one texture, one canvas).
2. **Desktop Flythrough:** Recommended as the next Three.js reference port for testing camera motion, PBR lighting, and geometry instantiation.
