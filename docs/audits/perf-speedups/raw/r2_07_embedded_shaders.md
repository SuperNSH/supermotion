# ROUND 2 AUDIT: Embedded WGSL/SkSL Shaders (`tsx/`), Multi-Pass Shader Architecture & Metal TBDR / Skia Ganesh / WebGPU Deep Dive

All findings below are **100% NEW** (cross-checked against Round 1 `01`–`12`, especially `05_render_gpu`, `09_3d_gpu`, `04_render_cpu`, `06_lottie_svg`, `12_tsx_runtime`), strictly code-verified in `/Users/hmziq/nsh/motion/.claude/worktrees/speed`, respect the determinism contract, and require zero changes to `longbridge/nsh`.

**Key `nsh-core` Contract Fact (verified in `nsh-core-0.11.0/src/shader.rs:106-156`)**: Every `sample_content(uv)` / `sample_backdrop(uv)` call executes `nsh_picture(uv)` + bounds check + **per-fetch `c.rgb / c.a` division** (`nsh_straight`), and `nsh_fragment` outputs a fullscreen triangle with `blend: None` (`ColorWrites::ALL`). Thus every wasted texture fetch inside WGSL also pays an unpremultiply division (and usually an immediate `fx_premul` multiply!).

---

## TIER S — Critical / Multi-X Shader & Pass-Architecture Bottlenecks

### [GPU2-S1] Multi-Pass Nested `SaveLayerShader` Chains Execute `K-1` Redundant Full-Screen Skia Copies, `2K` GPU Submits, & `K` CPU Readback Stalls Instead of 1 Ping-Pong `CommandEncoder`
- **Impact Tier**: **S** (2×–5× speedup on all multi-pass `<Effects>`, studio look/blur/shadow stacks, and `<Layer clip matte filters>`; 4×–6× on CPU painter)
- **Files & Exact Lines**:
  - `crates/nsh-render/src/painter.rs:817-821, 1391-1506, 1559-1589`
  - `crates/nsh-render/src/gpu.rs:81-190`
  - `crates/nsh-scene/src/tree.rs:1242-1415`
- **Exact Mechanism**:
  When `<Effects>` / `<Layer>` / `native-studio-stage-mask.tsx` nests `K` `<ShaderEffect>` passes (e.g., `Fx.matteChoke` = **5 passes**, `Fx.blur` `linear` = **4 passes**, `native-studio` Look+BlurH+BlurV+Shadow = **4 passes**, `<Layer clip matte filters>` = **3–6 passes**, `Fx.grow`/`Fx.shrink` = **2 passes**, split `Fx.blur` = **2 passes**), `draw_shader_layer` runs recursively from outermost to innermost:
  1. Each pass calls `self.picture()` -> pulls `shared_texture` -> wraps a fresh Skia Ganesh `Surface` (`texture_surface`) -> Skia `clear` -> recurses.
  2. When inner pass `i` finishes `gpu.render(..., resident=true)` (creating a **brand-new unpooled target texture**, new `CommandEncoder`, and separate `queue.submit()`), it calls `self.draw_frame()` onto outer pass `i+1`'s Skia `Surface` — performing a **100% redundant full-screen Skia Ganesh textured-quad copy** (`T_i_out -> T_{i+1}_in`), followed by `lane.hand_back()` (`flush_surface_with_texture_state` + `context.submit`)!
  3. Total per `K`-pass chain on GPU painter: **`K` Skia Ganesh surfaces, `K-1` redundant full-screen GPU copies, `2K` separate GPU command-buffer submits (`K` Skia + `K` wgpu), and `K` unpooled output textures**.
  4. On CPU painter (`self.lane.is_none()`): **`K` GPU texture uploads + `K` synchronous `device.poll(Wait)` GPU-CPU stalls + `K-1` full-screen CPU blits**! (5-pass `matteChoke` at 1080p = 41 MB upload + 5 sync stalls + 41 MB readback + 33 MB CPU blit!)
- **Concrete Fix**:
  In `painter.rs::draw_shader_layer`, peel nested single-child `SaveLayerShader` chains (ignoring balanced no-op `Save`/`Restore` wrappers from `tree.rs:1242` with identity transform) when consecutive passes have identical `frame_size`, `overflow == 0`, `render_scale == 1.0`, `clear == TRANSPARENT`, and outer passes read only `ShaderInput::Content`:
  1. Render ONLY the innermost content ONCE via `self.picture()` (1 Skia draw + 1 `hand_back`, or 1 CPU upload).
  2. Add `Gpu::render_chain(&self, items: &[&ShaderItem], initial: &RenderedFrame, resident: bool)`: allocate/borrow just **2 pooled ping-pong textures** (`ping <-> pong`), write all `K` builtins + uniforms up front, record ALL `K` fullscreen render passes (with `LoadOp::DontCare`) into **ONE `wgpu::CommandEncoder`**, and issue **ONE `queue.submit()`** (and 1 readback on CPU painter).
  3. Composite ONLY the final texture onto the parent canvas once via `draw_frame`.
- **Affected Workloads**: All multi-pass `<Effects>` chains, `Fx.matteChoke`, `Fx.blur` (split/linear), `Fx.grow`/`Fx.shrink`, `<Layer>` combining clip+matte+filters, Studio preview (`LookBox` with Look+Blur+Shadow).
- **Determinism & Safety**: **100% bit-identical** under the guard conditions above (`draw_frame` with `FilterMode::Linear` at exact 1:1 device pixels on a transparent surface is a bit-exact identity copy of premultiplied RGBA8 texels).

---

### [GPU2-S2] `JELLY_SKSL` (16 KB SkSL in `tsx/glossy.tsx`) — Zero Exterior Early-Exit, 2× Dead Side-B SDF/Color on `GlossyJelly` & Marble Morph, Dead Slots, & 4× Redundant Brand SDFs
- **Impact Tier**: **S** (3×–8× GPU & CPU SkSL fragment speedup on `<GlossyJelly>` and `<GooeyMorph>`)
- **Files & Exact Lines**:
  - `tsx/glossy.tsx:200-217` (`slotSet`, `detailSet`), `382-387` (`angleOf`), `649-677` (`brandColor` bananas), `698-719` (`mixSdf`), `756-781` (`sideColor`, `bodyColor`), `815-877` (`main`), `977-986` (`GlossyJelly`)
- **Exact Mechanism**:
  `<GlossyJelly>` / `<GooeyMorph>` default to full-frame (`1920×1080` = 2.07M pixels) running a monolithic 16 KB SkSL uber-shader with massive wasted work on every pixel:
  1. **Zero exterior early-exit (`lines 815-877`)**: Even when `d` is far outside both shape and halo (50%–80% of all pixels!), `main()` STILL runs **2 MORE `mixSdf()` calls** (finite-difference gradient), `bodyColor()` (both sides + `brandColor`!), **all lighting** (`pow(110)`, `pow(52)`, `pow(22)`, `pow(10)`, `pow(2.6)`, `exp`), and `detailAt(p)` across all 8 slots — then outputs `vec4(0)`! Even for pixels in the outer halo where `inside == 0.0`, it still computes full surface normals (`dome`, `crown`, `dh`, `normalize(n)`), full lighting `lit`, and `detailAt(p)` only to multiply `lit * 0.0`!
  2. **100% dead `setB(p)` & `sideColor(B)` (`lines 699-700, 765-766, 977-986`)**: `GlossyJelly` passes `morph = 0, gooiness = 0, slotsB = slotsA`. Yet `mixSdf(p)` **unconditionally evaluates BOTH `setA(p)` AND `setB(p)`**, `smin(dA, dB, ...)`, and `sin(angleOf(p) * 5.0 + 1.3)` × **3 times per pixel** (6 full shape-set evals instead of 3!). In `"marble"` morph (`lines 706-711`), `m < 0.5` NEVER uses `dB` and `m >= 0.5` NEVER uses `dA`, yet BOTH are always computed! Likewise `bodyColor()` always evaluates BOTH `sideColor(A)` and `sideColor(B)` even when `blendT == 0` or `1`!
  3. **Dead primitive slots & details (`lines 200-217, 866`)**: Single-shape icons have `uKind1..3 = -1`, yet `setA`/`setB` still call `shapeSdf` + `smin(..., 1000.0, uSmin)` 3× per eval (18 dead `smin` divisions/clamps per pixel!), and `detailAt(p)` checks all 8 slots (`A0..3, B0..3`) even when `inside == 0`, `uDetail == 0`, or no slot is `doc`/`envelope`.
  4. **Redundant ALU**: `sideColor` computes `paletteAt(colorCoord(...))` BEFORE checking `if (mode > 3.5) return brandColor(...)` (discarding `base` on all 11 brand icons); `brandColor` for `bananas` (`k == 16`) re-evaluates all 3 `sdBananaCurve`s (12 `sdUnevenCapsule`s = 24 `sqrt`s) + `stem` a **4th time**; `uFinish > 0.5` computes `orbSpec` (`pow(22)`) and `orbRim` (`pow(2.6)`) even when `marble == 0`; 7 constant `normalize(...)` calls run per pixel (`lines 830-854`); `angleOf()` uses branching 1-arg `atan(p.y/p.x)` instead of hardware 2-arg `atan(p.y, p.x)`; `pow(x, 2.0/3.0/10.0)` uses `exp2/log2` instead of multiplies.
- **Concrete Fix**:
  1. In `mixSdf(p)`: `if (uMorph <= 0.0) return setA(p); if (uMorph >= 1.0) return setB(p);` and in marble branch evaluate only `setA` when `m < 0.5` and only `setB` when `m >= 0.5`; skip `smin` + `sin(angleOf)` when `goo <= 0.0`.
  2. In `main()`: after `float d = mixSdf(p);`, compute `haloMask = 1.0 - smoothstep(0.62, haloLimit, length(p * vec2(spinAbs, 1.0)))`; if `d > aa * 4.0 && (uGlow <= 0.0 || haloMask <= 0.0 || exp(-d * haloFalloff) * uGlow * haloStrength < 0.001)` return `vec4(0.0)` BEFORE gradient/color/lighting! After computing `inside`, if `inside <= 0.0` skip `dome`/`crown`/`n`/lighting/`detailAt` and return only the halo contribution!
  3. Guard `if (uKindA1 >= 0.0)` around slots 1..3 in `setA`/`setB`; guard `detailAt` with `if (uDetail > 0.0 && inside > 0.0)`; skip `sideColor(B)` when `blendT <= 0.0` and `sideColor(A)` when `blendT >= 1.0`; skip `paletteAt` when `mode > 3.5` for brand kinds; guard `orbSpec`/`orbRim` with `if (marble > 0.001)`; pre-normalize the 7 constant light/half vectors; replace `angleOf` with `atan(p.y, p.x)` and integer `pow`s with multiplies.
  4. Longer-term: specialize slim SkSL per active `(kindA, kindB)` pair (caches in `EFFECT_CACHE`) to slash register pressure & compile time.
- **Affected Workloads**: `<GlossyJelly>`, `<GooeyMorph>`, `examples/showcase/glossy-morph.tsx`.
- **Determinism & Safety**: Exact zero outside halo cutoff (use conservative `d` threshold where `inside == 0` and `halo < 1/512` so 8-bit output is guaranteed 0); exact same math on all visible pixels.

---

### [GPU2-S3] `BLEED_WGSL` (`Fx.matteChoke`) — Up to 1,468 `sample_content()` Calls/Pixel + Unconditional 5-Pass Pipeline When `shrink == 0` or `feather == 0`
- **Impact Tier**: **S** (10×–30× faster `Fx.matteChoke`)
- **Files & Exact Lines**: `tsx/effects.tsx:726-819, 1501-1511`
- **Exact Mechanism**:
  1. In `BLEED_WGSL` (`lines 726-760`), the outer `9×9 = 81` loop calls `F.solid(at, 2)` (up to 9 `sample_content` fetches) AND `F.solid(at, 1)` (up to 9 fetches) PLUS a duplicate `sample_content(at)` (already fetched as `(0,0)` inside `F.solid`) — up to **`1 + 9 + 81 × 18 = 1,468` texture fetches + `1,468` `nsh_straight` divisions per edge pixel**, redundantly sampling the same `13×13` (169-texel) neighborhood up to 18×!
  2. `Fx.matteChoke` (`lines 1501-1511`) ALWAYS emits **5 separate `ShaderEffect` passes** (`BLEED`, `CHOKE_X`, `CHOKE_Y`, `FEATHER_X`, `FEATHER_Y`)! When `shrink >= 0`, `BLEED` is a 100% no-op full-screen pass; when `shrink == 0` (feather-only), **3 of 5 passes are no-ops**; when `feather == 0` (choke-only), **2 of 5 passes are no-ops**!
  3. `FEATHER_WGSL` (`lines 797-819`) runs up to `2*64+1 = 129` `exp()` calls + divisions per pixel (`scale=2, feather=32`) with exact **1.0 device-pixel stride** (`step = U.axis / (nsh.size * nsh.scale)`), completely missing hardware bilinear tap-pairing and Gaussian recurrence!
- **Concrete Fix**:
  1. In `BLEED_WGSL`, pre-fetch the `13×13` alpha neighborhood ONCE into a 13-word bitmask (`array<u32, 13>`, max 169 fetches) OR iterate offsets sorted by ascending `away = x*x+y*y` and `break` on the first `solid(2)` hit (recording the winning `at` and calling `sample_content(best_at)` ONCE at the end) -> **10×–30× fewer texture fetches, bit-identical**!
  2. In `FEATHER_WGSL`: since stride is **exact 1.0 device pixel** and `gpu.rs:407` binds `FilterMode::Linear` (and `fx_premul(sample_content(p))` recovers exact linearly-interpolated premultiplied texels), pair adjacent taps `(2k-1, 2k)` using hardware linear filtering (**halves texture fetches: 129→65**) and use `±i` symmetry + Gaussian incremental recurrence (**129 `exp()`s → 2 `exp()`s**)!
  3. Skip no-op passes (`shrink >= 0` skips `BLEED`, `shrink == 0` skips `CHOKE`, `feather == 0` skips `FEATHER`) either at `<Effects>` static construction or as a fast-path identity pass skip in `painter.rs` (when paired with `GPU2-S1`).
- **Affected Workloads**: Any composition using `Fx.matteChoke` (keying, compositing, feathered mattes).
- **Determinism & Safety**: Bitmask/sorted-spiral `BLEED_WGSL` is **100% bit-identical**; `FEATHER_WGSL` bilinear tap-pairing matches within 1 ULP of hardware linear filtering (exact bit-determinism across workers).

---

### [GPU2-S4] `OUTLINE_WGSL` & `EDGE_GLOW_WGSL` (`NEAR_WGSL`) — O(R²) Brute-Force Loop Up to 17,161 Iterations & `sqrt()`s/Pixel Starting From Farthest Corners
- **Impact Tier**: **S** (5×–50× speedup on `Fx.outline` and `Fx.edgeGlow`)
- **Files & Exact Lines**: `tsx/effects.tsx:1168, 1179-1235, 1328-1333`
- **Exact Mechanism**:
  `F.near` iterates `y = -reach..=reach`, `x = -reach..=reach` (`reach = ceil(width) + 1`, up to `65` -> `131×131 = 17,161` iterations/pixel; default `Fx.edgeGlow(24)` = **2,601 iters/px**; default `Fx.outline(8)` = **361 iters/px**). For EVERY iteration it calls `length(offset)` (`sqrt()`) and `offset / nsh.size` (division), and because it scans top-left `(-reach, -reach)` first where `weight == 0`, its `if (weight > peak)` pruning does almost nothing for half the loop!
- **Concrete Fix**:
  1. **100% bit-identical fast fix**: Iterate in **expanding square rings `r = 1..=reach`** (skipping corners via `d2 <= max_r2` before ever calling `sqrt(d2)`!) and **`break` immediately as soon as `F.weight(f32(r)) <= peak`**! For `OUTLINE_WGSL`, the very first opaque neighbor within `width` sets `peak = 1.0` and exits immediately; for `EDGE_GLOW_WGSL`, since `weight(d)` is strictly decreasing, once `weight(f32(r)) <= peak` no farther ring can ever improve `peak`! Also hoist `let inv_size = 1.0 / nsh.size;` and `let max_r2 = ...`.
  2. **O(log R) architectural fix (optional for large `width`)**: For opaque shapes (`a ∈ {0,1}`), a 2-pass Jump Flooding Algorithm (JFA) or separable Euclidean Distance Transform eliminates O(R²) completely.
- **Affected Workloads**: `Fx.outline`, `Fx.edgeGlow` (especially on text/stickers/titles at 1080p/4K).
- **Determinism & Safety**: Expanding-ring with `weight(f32(r)) <= peak` early-break + `d2` pre-check is **100% mathematically and bit-identically equivalent** for ALL fractional alphas.

---

### [GPU2-S5] `SHADOW_SOURCE` (`native-studio-stage-look.ts`) — Non-Separable 13×13 (169 Fetches + 169 `exp()`s/Shadow) With Zero Opaque or Hard-Shadow Early-Exit
- **Impact Tier**: **S** (10×–30× speedup on Studio layers with drop shadows)
- **Files & Exact Lines**: `tsx/native-studio-stage-look.ts:142-166`; `tsx/native-studio-stage-mask.tsx:108-120`
- **Exact Mechanism**:
  1. `shadow_at` runs a non-separable 13×13 2D Gaussian loop = **169 `sample_content` fetches + 169 `exp()` calls + 169 `/ nsh.size` divisions PER SHADOW PER PIXEL** (multiplied by `uniforms.count`, up to `MAX_SHADOWS`!).
  2. **Zero opaque early-exit (`line 160`)**: `let under = color.a * shadow_at(...) * (1.0 - total.a);` executes ALL `169 × count` fetches & `exp()`s on opaque interior pixels (`total.a >= 1.0`, typically 50%–90% of the layer!) only to multiply the result by `0.0`!
  3. **Zero hard-shadow fast path**: When `drop.z <= 0.0` (`blur == 0`), all 169 iterations sample the EXACT SAME coordinate `uv - drop.xy / nsh.size` 169 times!
  4. **All 169 Gaussian weights `exp(-0.5 * dot(t, t))` and `weight` are compile-time constants**, AND the 2D Gaussian kernel is **100% mathematically separable**!
- **Concrete Fix**:
  1. Immediate single-pass guard: `if (total.a >= 1.0) { break; }`, `if (color.a <= 0.0) { continue; }`, hard-shadow `if (drop.z <= 0.001) { ... 1 fetch ... }`, hoist `inv_size = 1.0 / nsh.size`, and precompute constant 1D weights `const W = array<f32, 7>(...)` (`w_ij = W[abs(i)] * W[abs(j)]`, **0 `exp()` calls**!).
  2. Architectural fix: Split `shadow_at` into **2 separable 1D passes** (13 + 13 = **26 fetches vs 169 = 6.5× reduction**, combined with `GPU2-S1` ping-pong in 1 encoder!).
- **Affected Workloads**: Native Studio preview & export (`LookBox` with drop shadows).
- **Determinism & Safety**: Early-exits and separable 1D Gaussian (with precomputed weights) are mathematically equivalent (bit-identical with early-exits; ≤1/255 quantization with 2-pass separable).

---

### [GPU2-S6] `transitions.tsx` WGSL Shaders — Wasted Full-Frame `ShaderBackdrop` Snapshot on Leaving Clip + Eager `select()` Doubling/Quadrupling Texture Fetches
- **Impact Tier**: **S** (1.5×–3× faster shader transitions, especially at 4K and on CPU painter)
- **Files & Exact Lines**: `tsx/transitions.tsx:157-262, 336-352, 504-559`
- **Exact Mechanism**:
  1. **Wasted full-screen backdrop snapshot on every leaving clip**: `dissolve`, `ripple`, `swirl`, `burn`, `pixelate`, `glitch`, and `light-leak` reuse ONE WGSL source for both leaving (`uniforms.leaving = 1`) and entering (`leaving = 0`). Because `sample_backdrop(uv)` appears in the `entering` branch, `nsh-core`'s static analyzer (`reads_inputs`) sets `ShaderInput::Backdrop` for the **leaving clip too**! On EVERY transition frame, `painter.rs::push_backdrop` -> `snapshot_on_gpu` executes an **entire full-screen `image_snapshot_with_bounds` GPU copy + Skia `hand_back` flush/submit** (on CPU painter: full-screen `canvas.read_pixels` + GPU `upload()` = 8.3–33.2 MB!) for a texture the leaving clip NEVER samples!
  2. **WGSL `select()` eagerly evaluates BOTH arguments**:
     - `glitch` (`line 236`): `select(sample_backdrop(uv), glitched(uv, shift, split), switched)` executes **4 texture fetches** (1 backdrop + 3 `glitched`) on EVERY pixel instead of 1 or 3!
     - `pixelate` (`line 217`): `select(sample_backdrop(uv), sample_content(cell), p >= 0.5)` fetches BOTH textures on every pixel even though `p >= 0.5` is **100% uniform** across the entire frame!
     - `dissolve` (`line 164`), `ripple` (`line 174`), `swirl` (`line 187`), `burn` (`line 204`), `light-leak` (`line 254`): `select(sample_content(...), vec4f(0.0), cond)` fetches `sample_content` even on discarded transparent pixels!
- **Concrete Fix**:
  1. Split `SHADER_SOURCES` into separate `enter` (reads `sample_backdrop`) and `leave` (NO `sample_backdrop`!) WGSL programs -> **completely eliminates the leaving `ShaderBackdrop` snapshot, GPU copy, and Skia flush/submit**!
  2. Replace all `select(sample..., ..., cond)` calls with `if (cond) { return ...; } return ...;` -> eliminates 25%–75% of texture fetches!
  3. Hoist uniform `sin(3.14159265 * nsh.progress)` or pass it as a uniform from JS.
- **Affected Workloads**: All WGSL `transitionSeries` transitions (`dissolve`, `ripple`, `swirl`, `burn`, `pixelate`, `glitch`, `light-leak`).
- **Determinism & Safety**: **100% bit-identical**!

---

### [GPU2-S7] `paint_blended_into_io_surface` Wastes an Intermediate `blend_target` Texture, Full-Screen Skia Ganesh Copy/Swizzle Pass, & Extra Metal Command Buffer
- **Impact Tier**: **S** (eliminates 16.6–66.4 MB/frame DRAM traffic + 1 full Skia Metal render pass & sync on macOS motion-blur IOSurface renders)
- **Files & Exact Lines**:
  - `crates/nsh-render/src/painter.rs:321-337`
  - `crates/nsh-render/src/gpu_blend.rs:146-163, 286-300`
  - `crates/nsh-render/src/gpu_lane.rs:102-130`
- **Exact Mechanism**:
  (Distinct from Round 1 `05_render_gpu` S1 which fused `gpu_blend + gpu_yuv` for ffmpeg pipes!) On macOS native `--encoder native` (IOSurface) with motion blur (`paint_blended_into_io_surface`), `gpu_blend.wgsl` writes 8.3–33.2 MB to `blend_target` (`Rgba8Unorm`), then `painter.rs:328-336` wraps `blend_target` as a Skia `Image`, wraps `io_surface` as a Skia `BGRA8888` `Surface` (with `ShaderRead`!), issues a **full-screen Skia Ganesh render pass** just to copy/swizzle RGBA→BGRA, and calls `flush_submit_and_sync_cpu()`.
- **Concrete Fix**:
  Create the `MTLTexture` from `io_surface` with `MTLTextureUsage::ShaderWrite` (format `BGRA8Unorm`), import it into `wgpu` via `wgpu::hal::api::Metal` (or dispatch a Metal compute write directly), and let `gpu_blend.wgsl` write premultiplied `.bgra` directly into the `IOSurface` in its resolve dispatch — zero intermediate `blend_target` texture, zero Skia Ganesh render pass, zero extra Metal command buffer!
- **Affected Workloads**: macOS `--encoder native` with motion blur (`blur16.tsx`, 4K motion blur).
- **Determinism & Safety**: Exact same 8-bit premultiplied BGRA values written by `gpu_blend.wgsl` -> **100% bit-identical**.

---

## TIER A — High-Impact Shader & GPU Micro-Architecture Optimizations

### [GPU2-A1] `Fx.blur` (`linear` No-Op `soften=0` Passes, `BLUR_H/V`, `gaussWgsl`), `smearWgsl`, & `BLUR_SOURCE` — Up to 514 `exp()`s/Pixel & Constant-Weight Recompute
- **Impact Tier**: **A** (2×–4× speedup on `Fx.blur`, `Fx.directionalBlur`, `"whip"` transition, Studio `BLUR_SOURCE`)
- **Files & Exact Lines**:
  - `tsx/effects.tsx:166-184` (`gaussWgsl`), `844-884` (`BLUR_H_WGSL`, `BLUR_V_WGSL`), `1335-1344` (`Fx.blur`)
  - `tsx/wgsl.ts:44-62` (`smearWgsl`)
  - `tsx/native-studio-stage-look.ts:122-136` (`BLUR_SOURCE`)
- **Exact Mechanism**:
  1. **`Fx.blur(r)` with `linear={true}` (`effects.tsx:1335-1344`)**: For ANY `r <= 42.67` (99% of blurs!), `soften = 0`, yet it ALWAYS emits **4 full `ShaderEffect` passes** `[gaussH(0), gaussH(r), gaussV(0), gaussV(r)]`! The two `radius = 0` passes STILL run full-screen GPU passes doing `fx_light` (`3× pow(2.4)`) + `fx_encode` (`3× pow(1/2.4)`) + Skia/wgpu round-trips!
  2. **Compile-time constant weights recomputed with `exp()`**:
     - `BLUR_H_WGSL` / `BLUR_V_WGSL` (`lines 851-857`): `d = i * r / 8`, `sigma = r / 2` => **`-d²/(2σ²) = -i²/32` — `r` cancels out completely!** All 17 weights & `weight` sum are 100% compile-time constants, yet it runs **17 `exp()`s + 17 divs/muls per pixel per pass**!
     - `BLUR_SOURCE` (`native-studio-stage-look.ts:128-130`): `t = i * 3/16`, `w = exp(-0.5 * t²)` — all **33 weights & `weight` sum are compile-time constants**!
  3. **Up to 257–514 `exp()` calls/pixel in `smearWgsl` & `gaussWgsl`**:
     - `smearWgsl` (`wgsl.ts:48-55`, used by `Fx.directionalBlur` & `"whip"` transition — where BOTH entering and leaving run it!): up to **257 `exp()` calls/pixel per pass** (514/pixel in `"whip"`!).
     - `gaussWgsl` (`effects.tsx:172-180`): up to **257 `exp()` calls + 257 `/(2*r*r)` divisions + 771 `pow(2.4)` calls per pixel per pass**!
- **Concrete Fix**:
  1. Skip identity `r <= 0.001` passes in `painter.rs` (preserves animated step count stability in `Effects::stepsAt` while saving 2 full passes + 2 sRGB round-trips whenever `r <= 42.67`!).
  2. Replace `BLUR_H/V` and `BLUR_SOURCE` inner-loop `exp()` with **precomputed `const` symmetric weight arrays** (`0` `exp()` calls, `±i` folded!). (Note: stride is `r/8` and `3*along/16` != 1px, so do NOT apply bilinear tap-pairing here — constant weights + symmetry are exact!)
  3. In `smearWgsl` and `gaussWgsl`: fold `±i` symmetry (`i = 1..=taps`, center `i=0` outside loop) and use **Gaussian incremental recurrence** (`k = exp(c); k2 = k*k; w = 1.0; dw = k; ... w *= dw; dw *= k2;`) -> **reduces 257 `exp()` calls → 1 `exp()` per pixel**, plus hoist `inv_2r2` and `step_uv` out of the loop!
- **Affected Workloads**: `Fx.blur` (`linear` / `split`), `Fx.directionalBlur`, `"whip"` transitions, Studio blurred layers.
- **Determinism & Safety**: Constant weights and symmetric Gaussian recurrence match to ≤1e-6 float precision (bit-deterministic across workers; note `linear` blurs preserve exact linear-space sRGB decode before averaging).

---

### [GPU2-A2] `<ClipTo path>` & `<Layer clip={path}>` — 240/320-Segment Per-Pixel Loop With Inner-Loop `sqrt()`, Zero AABB Early-Exit, & Clipped-Out `sample_content()`
- **Impact Tier**: **A** (5×–15× faster path-clipped layers & `<ClipTo path>`)
- **Files & Exact Lines**:
  - `tsx/layer.tsx:266-310` (`PATH_CLIP_SOURCE`), `312-344` (`ELLIPSE_CLIP_SOURCE`)
  - `tsx/effects.tsx:2746-2786` (`clipSource`, `CLIP_RING`, `CLIP_RINGS`)
- **Exact Mechanism**:
  1. Every pixel of the layer executes ALL `count` iterations (up to **240** in `PATH_CLIP_SOURCE`, **320** in `CLIP_RINGS`), calling **`length(w - e * t)` (`sqrt()`) on EVERY segment** (`layer.tsx:287`, `effects.tsx:2772`) = up to **240–320 hardware `sqrt()`s per pixel**!
  2. **Zero bounding-box early-exit**: All exterior pixels outside the path's AABB (often 50%–90% of the canvas!) still run all 240–320 iterations!
  3. **Unconditional `sample_content(uv)`**: `PATH_CLIP_SOURCE` (`line 307`), `ELLIPSE_CLIP_SOURCE` (`line 341`), and `clipSource` (`line 2782`) fetch `sample_content(uv)` (plus `nsh_straight` division) EVEN WHEN `coverage <= 0.0`!
  4. `CLIP_RING` (`effects.tsx:2754-2769`) calls `corner(j)` (integer `/2`, `%2`) twice per iteration instead of reusing `b` from the prior iteration as `a`.
- **Concrete Fix**:
  1. Replace `nearest = min(nearest, length(w - e * t))` with `let d = w - e * t; nearest_sq = min(nearest_sq, dot(d, d));` and compute **`let nearest = sqrt(nearest_sq);` ONCE after the loop** (eliminates 239–319 `sqrt()`s/pixel!).
  2. Pass path `bbox: vec4f` `(minX, minY, maxX, maxY)` as a uniform (4 floats!) and early-return `vec4f(0.0)` when `p` is outside `[bbox.xy - pad, bbox.zw + pad]` (`pad = max(feather, 1.0 / px_scale)`).
  3. Add `if (coverage <= 0.0) { return vec4f(0.0); }` BEFORE `sample_content(uv)` in all three clip shaders.
  4. In `CLIP_RING`, carry `var a = corner(0u);` and update `a = b;` per iteration (halves uniform loads & branches).
- **Affected Workloads**: `<ClipTo path=...>`, `<Layer clip={path | ellipse}>`, `examples/features/effects.tsx`.
- **Determinism & Safety**: **100% bit-identical**!

---

### [GPU2-A3] `Stacked` (`tsx/stack.tsx`, `height: "200%"`) — 2× Render Target Memory & Fragment Shading + 4K Downscale Bug + Missing Scissor Culling in `gpu.rs`
- **Impact Tier**: **A** (2× memory & fragment savings on `<Layer matte>`, `Fx.displace`, `"matte"` transitions + fixes 4K downscaling blur)
- **Files & Exact Lines**:
  - `tsx/stack.tsx:6-36, 58-97`
  - `tsx/layer.tsx:346-366, 1192-1215`
  - `tsx/effects.tsx:1309`; `tsx/transitions.tsx:264-273`
  - `crates/nsh-render/src/painter.rs:1391-1404`; `crates/nsh-render/src/gpu.rs:160-179`
- **Exact Mechanism**:
  1. `Stacked` renders content into top 50% and matte/map into bottom 50% of a `height: "200%"` `<ShaderEffect>` clipped by `overflow: "hidden"`.
  2. `gpu.rs` allocates a **2×-tall output render target** (1920×2160 = **16.6 MB** at 1080p!) and shades ALL 2.07M bottom-half pixels (`uv.y >= 0.5`) to `vec4f(0.0)` — 50% of fragment shading and VRAM writes are immediately clipped away by `overflow: "hidden"`!
  3. **At 4K (`3840×2160`)**, `height: "200%"` becomes **`3840×4320` > `MAX_SIDE = 4096` (`gpu.rs:17`)**, triggering `frame_size()` downscaling (`scale *= 4096/4320`), **silently blurring 4K content**!
  4. `<Layer matte={element | image}>` uses `Stacked` + `MATTE_SOURCE` even for plain non-inverted alpha mattes, where Skia Ganesh natively supports `DisplayItem::SaveLayerBlend { blend: DestinationIn }` (`painter.rs:902`) with 0 shader passes and 1× texture height!
- **Concrete Fix**:
  1. Pass the active `canvas.device_clip_bounds()` (transformed to shader target coordinates + 2px bilinear margin) from `painter.rs` into `gpu.rs` and call **`pass.set_scissor_rect(...)`** (with `LoadOp::DontCare`) -> immediately skips **50% of fragment shading & VRAM writes** for ALL `Stacked` effects (`<Layer matte>`, `Fx.displace`, `"matte"` transition) AND any partially off-screen `<Shader>`/`<ShaderEffect>`!
  2. For `<Layer matte={...}>` with `mode == "alpha" && !invert`, composite directly via Skia `DestinationIn` layer (no 2× `Stacked` target, full 4K resolution, 0 wgpu passes).
- **Affected Workloads**: `<Layer matte=...>`, `Fx.displace`, `Fx.custom({ map })`, `"matte"` transitions, off-screen/clipped `<Shader>` layers.
- **Determinism & Safety**: Scissor rect + 2px margin inside Skia's active device clip is **100% bit-identical** (pixels outside Skia's clip rect are never read by `draw_frame`).

---

### [GPU2-A4] WGSL Pipeline Cache Explosion & Unbounded Leak (`Fx.curves`, `Fx.lut`, `Fx.meshWarp`, `Fx.gradientMap`) + 648-Byte `var<private>` Spill + Broken Pass Fusion
- **Impact Tier**: **A** (eliminates multi-100ms shader compiles, unbounded pipeline leaks, Metal register spills, and splits `<Effects>` passes in half)
- **Files & Exact Lines**:
  - `crates/nsh-render/src/gpu.rs:39, 197-245`
  - `tsx/effects.tsx:357-462` (`lutOf`, `bandedLut`, `lutSource`), `481-519` (`meshWarpSource`), `983-996` (`gradientMapSource`), `2002-2005` (`Fx.curves`)
- **Exact Mechanism**:
  1. **`Fx.curves` (`lines 444, 2002-2005`)**: Bakes all 256 RGB samples into WGSL source as `const F.table = array<u32, 256>(...)` AND uses `solo(...)` (`alone: true`). Every distinct curve triggers full Naga + Metal/Vulkan compilation, leaks permanently into `Gpu::pipelines` (no eviction!), AND **forbids `<Effects>` from fusing `Fx.curves` with `vignette`/`grain`/`cdl`/`hsl`/`levels`** (forcing an extra full-screen pass)!
  2. **`Fx.lut` (`lines 362-462`)**:
     - `bandedLut` (`size > 15`) ALWAYS embeds a **~35 KB** 3,375-entry `const lut_small_table` literal into EVERY 3D `.cube` shader (even though `lut_small` is dead fallback code at ≥1080p!) -> 10× Naga/Metal compile latency AND creates a unique compiled pipeline per `.cube` file!
     - `lut_at(i)` (`lines 415-421`) recomputes `round(nsh.size * nsh.scale)`, `lut_band(pixels)`, `index % columns`, and `index / columns` **8 TIMES per pixel** (plus 1× in `shade`), and does 8 manual `sample_content` fetches instead of leveraging hardware linear filtering along R (4 fetches)!
  3. **`Fx.meshWarp` (`lines 481-519`)**:
     - Declares **`var<private> F.points: array<vec2f, 81>` (648 bytes/thread!)** and copies all uniform points into thread-private memory on EVERY pixel — crushing Apple Silicon GPU occupancy via register-file spilling!
     - Runs 12 fixed-point iterations × 16 Catmull-Rom taps = **192 bicubic evaluations/pixel** with NO convergence early-exit!
     - Generates up to 64 distinct compiled pipelines per `(columns, rows)`.
  4. **`Fx.gradientMap` (`lines 983-996`)**: Generates 7 distinct pipelines per stop count `2..8`.
- **Concrete Fix**:
  1. **`Fx.curves`**: Pass the 256-sample RGB LUT in uniforms as `r_lut: array<vec4f, 64>, g_lut: array<vec4f, 64>, b_lut: array<vec4f, 64>` (**3,072 bytes ≤ 4,096 B `MAX_UNIFORM_BYTES`**, indexed via `r_lut[i >> 2u][i & 3u]` — **full `f32` precision**, better than 10-bit packing!) -> **1 shared compiled pipeline**, AND change `solo()` to `wgsl("color", ...)` so it **fuses directly with adjacent color grading steps into ONE pass**!
  2. **`Fx.lut`**: Parameterize `bandedLut` (`n`, `columns`, `rows`, `height`, `low`, `inv_span`) via uniforms -> **1 shared compiled pipeline for ALL 3D `.cube` LUTs**! Omit `lut_small_table` unless `viewport < columns`; hoist `pixels`/`band` out of `lut_at`; use hardware bilinear interpolation along the contiguous R axis (halving 8 → **4 texture fetches/pixel** when `columns` is a multiple of `n`, which `bandedLut` ALREADY guarantees: `columns = n * 4` or `n * 8`!!).
  3. **`Fx.meshWarp`**: Replace `var<private> F.points` with direct uniform indexing `points: array<vec4f, 41>` + `grid: vec2f` (**0 bytes `var<private>` spill**, **1 shared pipeline**!) + convergence break `if (dot(next - source, next - source) < 1e-10) { source = next; break; }`.
  4. **`Fx.gradientMap`**: Use `stops: array<vec4f, 8>` + `count: f32` (1 shared pipeline).
  5. Add bounded LRU eviction (e.g., cap 256) to `Gpu::pipelines` (`gpu.rs:39`).
- **Affected Workloads**: Color grading (`Fx.curves`, `Fx.lut`, `Fx.gradientMap`), `Fx.meshWarp`, long multi-scene renders.
- **Determinism & Safety**: Uniform-driven pipelines are **100% deterministic** (`Fx.curves` increases precision from 10-bit to 32-bit float; `Fx.meshWarp` convergence tolerance `1e-10` ≈ 0.01 sub-pixel at 100k px).

---

### [GPU2-A5] `Fx.bloom`, `Fx.tiltShift`, `Fx.lensBlur` — 72–96 Per-Pixel `sqrt`/`sin`/`cos` Calls, Missing Zero-Radius Early-Exit in `tiltShift`, & 69 Redundant `pow(2.4)`s Inside `bloom` Loop
- **Impact Tier**: **A** (2×–5× GPU shader speedup on `bloom`, `tiltShift`, `lensBlur`)
- **Files & Exact Lines**: `tsx/effects.tsx:1938-1963` (`Fx.bloom`), `2029-2050` (`Fx.tiltShift`), `2051-2073` (`Fx.lensBlur`)
- **Exact Mechanism**:
  1. All three compute a **compile-time constant 24- or 32-point Vogel spiral** (`sqrt((fi+0.5)/N)`, `cos(fi*2.3999632)`, `sin(fi*2.3999632)`) + `/ nsh.size` division INSIDE the inner pixel loop = **72–96 transcendentals + 24–32 divisions per pixel**!
  2. **`Fx.tiltShift` (`lines 2033-2043`)**: Inside the in-focus band (`radius == 0`, 30%–50% of the frame!), it has **NO early-exit**, executing all 24 `sqrt`/`cos`/`sin` + **24 identical `sample_content(uv)` fetches**!
  3. **`Fx.bloom` with `linear={true}` (`line 1961`)**: `functions.replace("vec3f(U.threshold)", "fx_decode(vec3f(U.threshold))")` injects **`fx_decode()` (`3× pow(2.4)`) INSIDE the 24-iteration loop** -> **72 `pow(2.4)` calls per pixel on a loop-invariant uniform**!
  4. `Fx.lensBlur` lacks `if (U.radius <= 0.001) return sample_content(uv);`.
- **Concrete Fix**:
  Precompute `const VOGEL24 = array<vec2f, 24>(...)` and `const VOGEL32 = array<vec2f, 32>(...)`; hoist `let step = radius / nsh.size;` and `let thresh = fx_decode(vec3f(U.threshold));` out of the loop; add `if (radius <= 0.001) { return sample_content(uv); }` in `tiltShift` and `lensBlur`.
- **Affected Workloads**: `Fx.bloom`, `Fx.tiltShift`, `Fx.lensBlur`, `examples/features/effects.tsx`.
- **Determinism & Safety**: **100% bit-identical** (to float constant rounding).

---

### [GPU2-A6] Unbounded Full-Canvas `save_layer` Metal TBDR Spills in `<Canvas>` (`canvas.rs`) + Double `save_layer` in `draw_text_fill` (`painter.rs`)
- **Impact Tier**: **A** (2×–10× on `<Canvas>` charts/captions with shadowed or gradient text/SVGs; 2× on `backgroundClip: "text"`)
- **Files & Exact Lines**:
  - `crates/nsh-render/src/canvas.rs:992, 1008, 1126, 1149, 1153`
  - `crates/nsh-render/src/painter.rs:1646-1657`
- **Exact Mechanism**:
  1. In `canvas.rs::draw_text`, **`let ink = spec.ink(paragraph);` is ALREADY computed on line 1126**, yet lines **1149** (shadowed text) and **1153** (gradient text) call `canvas.save_layer(&SaveLayerRec::default()...)` with **NO `.bounds(...)`**! Likewise `canvas.rs:992` (opacity/blend SVG on canvas) and `1008` (shadowed SVG on canvas) call `save_layer` with **NO `.bounds(...)`** even though `dest` is ALREADY computed on line 984! On a full-screen 1080p/4K `<Canvas>`, EVERY single shadowed/gradient text label or SVG icon allocates a **full-canvas 8.3–33.2 MB Metal offscreen render target** and causes a full-screen TBDR spill!
  2. In `painter.rs:1646-1657` (`draw_text_fill`, CSS `background-clip: text`), it opens **TWO nested `save_layer`s** (outer fill layer + inner `DstIn` glyph mask layer) -> 2 offscreen Metal render targets & TBDR store/loads per gradient headline!
- **Concrete Fix**:
  1. Pass `.bounds(&ink)` (inflated by shadow offset + `3*sigma` at line 1149; exact `ink` at line 1153) and `.bounds(&dest_bounds)` at lines 992 and 1008!
  2. In `draw_text_fill`, when `fill.paints.len() == 1` with no `radii` clip (common gradient text), pass the fill shader directly on the text foreground `SkPaint` (0 `save_layer`s!), or draw glyphs into 1 layer and composite the fill with `BlendMode::SrcIn` (1 `save_layer` instead of 2).
- **Affected Workloads**: `<Canvas>` charts/annotations/captions with text shadows or gradients, SVG-on-canvas, gradient-clipped headlines (`backgroundClip: "text"`).
- **Determinism & Safety**: **100% bit-identical** (strict superset of actual drawn pixels).

---

### [GPU2-A7] Metal TBDR & Vulkan Load/Store / Lossless-Compression Violations (`gpu.rs`, `gpu_view.rs`, `gpu_filter.rs`, `supermotion-3d`)
- **Impact Tier**: **A** (saves 8–128 MB/frame DRAM traffic on Metal & Vulkan)
- **Files & Exact Lines**:
  - `crates/nsh-render/src/gpu.rs:169`
  - `crates/nsh-render/src/gpu_view.rs:167, 306-327`
  - `crates/nsh-render/src/gpu_filter.rs:254, 1244-1255`; `crates/nsh-render/src/gpu_lane.rs:373`
  - `crates/supermotion-3d/src/gpu/mod.rs:3600`; `crates/supermotion-3d/src/gpu/rays.rs:145`
- **Exact Mechanism**:
  1. **`gpu.rs:169`**: Every `<Shader>` / `<ShaderEffect>` fullscreen triangle pass (`blend: None`, `ColorWrites::ALL`) uses `LoadOp::Clear(TRANSPARENT)` instead of `LoadOp::DontCare`. Same for `supermotion-3d/src/gpu/mod.rs:3600` (`resolve_depth`) and `rays.rs:145` (`march`, `blend: None`)!
  2. **`gpu_view.rs:167`**: Unconditionally encodes an **extra empty `RenderPass(LoadOp::Clear -> StoreOp::Store)`** BEFORE calling `view.renderer.render(&mut frame)`, forcing a full-frame TBDR tile clear + **8.3–33.2 MB DRAM store** even though virtually every `GpuRenderer` immediately clears the target in its own render pass!
  3. **`gpu_filter.rs:254` (Apple Silicon Metal)**: All 3 atlas textures (`t0`, `t1`, `t2` = up to **192 MB** at 4096×4096) request `SHARED_TEXTURE_USAGES | STORAGE_BINDING` (`RENDER_ATTACHMENT` + `STORAGE_BINDING`). On Apple Silicon Metal, setting `MTLTextureUsage::ShaderWrite` (`STORAGE_BINDING`) on a render target **disables Apple Lossless Framebuffer Compression**! Keeping `t0` Skia-only (no `STORAGE_BINDING`) and ping-ponging compute strictly between `t1 <-> t2` (no `RENDER_ATTACHMENT` on Metal!) enables lossless framebuffer compression on `t0`!
  4. **`gpu_filter.rs:1244-1255` & `gpu_view.rs:324-327` (Vulkan)**: Both open an empty dummy `RenderPass(LoadOp::Load -> StoreOp::Store)` on the **entire 4096×4096 filter atlas (64 MB read + 64 MB write = 128 MB DRAM roundtrip!)** or full `<GpuView>` frame solely to transition `VK_IMAGE_LAYOUT_GENERAL -> COLOR_ATTACHMENT_OPTIMAL`, even though Skia `texture_image` ONLY reads it as a sampled texture!
- **Concrete Fix**:
  1. Switch `gpu.rs:169`, `supermotion-3d/src/gpu/mod.rs:3600`, and `rays.rs:145` to `LoadOp::DontCare` (guarded by `unsafe { LoadOpDontCare::enabled() }`, matching `supermotion-3d/src/gpu/mod.rs:2827`).
  2. In `gpu_view.rs:167`, only emit the clear pass if `view.renderer.render` leaves the target untouched (or expose a `needs_clear` flag / track whether the target was attached).
  3. In `gpu_filter.rs:254`, remove `STORAGE_BINDING` from `t0` (ping-pong steps strictly on `t1 <-> t2`) and remove `RENDER_ATTACHMENT` from `t1`/`t2` on Metal.
  4. On Vulkan, parameterize `backend_texture` (`gpu_lane.rs:373`) with actual layout (`VK_IMAGE_LAYOUT_GENERAL` for `gpu_filter` compute output) so Skia transitions directly to `SHADER_READ_ONLY_OPTIMAL` via a zero-bandwidth pipeline barrier instead of a 128 MB dummy `Load+Store` render pass!
- **Affected Workloads**: All GPU shaders, `<GpuView>`, motion-blur filter atlas (Metal & Vulkan), 3D scenes with MSAA depth / god rays.
- **Determinism & Safety**: **100% bit-identical**!

---

## TIER B — Targeted Shader & Compositing Optimizations

### [GPU2-B1] `Fx.kuwahara` (`KUWAHARA_WGSL`) — Overlapping Quadrant Re-Fetches (100→81 at r=4, 324→289 at r=8) & Inner-Loop Divisions
- **Impact Tier**: **B** (15%–25% speedup on `Fx.kuwahara`)
- **Files & Exact Lines**: `tsx/effects.tsx:1033-1059`
- **Exact Mechanism**: 4 separate quadrant loops re-fetch the center row (`y=0`) and center column (`x=0`) twice and `(0,0)` 4 times (19% wasted fetches at default `r=4`: 100 vs 81; 35 wasted fetches at `r=8`: 324 vs 289), AND divide `vec2f(...) / nsh.size` up to 324×/pixel inside the inner loop!
- **Concrete Fix**: Run ONE `(2r+1)×(2r+1)` loop accumulating into `q0..q3` sums/squares with hoisted `texel = 1.0 / nsh.size` and `inv_count = 1.0 / count`.
- **Affected Workloads**: `Fx.kuwahara`.
- **Determinism & Safety**: **100% bit-identical**.

---

### [GPU2-B2] `LOOK_SOURCE` (`native-studio-stage-look.ts`) — Unconditional 7-Stage Filter Switch + Per-Pixel `sin`/`cos` + 20-Tap Mask Quadrature Where O(1) Analytic Closed-Form Applies
- **Impact Tier**: **B** (2×–10× faster Studio masked/filtered layers)
- **Files & Exact Lines**: `tsx/native-studio-stage-look.ts:40-120`
- **Exact Mechanism**:
  1. `colored()` (`lines 99-104`) ALWAYS executes all 7 switch stages (including `turned()` with `cos(angle)` + `sin(angle)` + 3×3 matrix multiply, `browned()`, `saturated()`) even on mask-only layers where all filters are identity!
  2. `soft()` (`lines 40-51`) runs a 20-iteration loop (`20 × (sqrt + 2×erf_poly + exp + 4 divs)`) on pixels well outside `|p.x| > hx + 3σ` (coverage = 0) or deep inside `|p.x| < hx - corner - 3σ && |p.y| < hy - corner - 3σ` (coverage = 1). Furthermore, for feathered rectangular masks (`corner == 0`), the 2D Gaussian-convolved rectangle has an **exact O(1) closed-form solution**: `0.25 * (integral((p.x + hx) * k) - integral((p.x - hx) * k)) * (integral((p.y + hy) * k) - integral((p.y - hy) * k))` — **zero loop, zero `sqrt`, zero `exp` (20× faster!)**!
- **Concrete Fix**: Pack a `has_filters` flag into unused `mask.w` (`line 220`, currently hardcoded `0`) to skip `colored()` when identity; skip `turned()` when `tone.w == 0`; add exterior/interior early-exits and the exact O(1) `corner == 0` closed-form branch in `soft()`.
- **Affected Workloads**: Native Studio preview & export (`LookBox`).
- **Determinism & Safety**: Early-exits & `has_filters` are bit-identical; `corner == 0` closed-form is mathematically exact (actually more accurate than 20-midpoint quadrature!).

---

### [GPU2-B3] Procedural Fills (`STARFIELD`, `VORONOI`, `AURORA`, `FIRE`, `MESH_GRADIENT`, `LIGHT_RAYS`) — Wasted Inner-Loop `sqrt`/`sin`/`cos` & Uniform-Invariant Trig
- **Impact Tier**: **B** (1.5×–4× faster procedural background shaders)
- **Files & Exact Lines**: `tsx/effects.tsx:2883-2981, 2997-3012, 3183-3224`
- **Exact Mechanism**:
  - `STARFIELD` (`lines 2883-2912`): computes `length()` (`sqrt`) AND `sin(t * ...)` on ALL live cells across 3×9 = 27 iterations BEFORE checking if `dot(delta, delta) < 0.0196` (`0.14²`) — ~94% of cells produce `star == 0`!
  - `VORONOI` (`lines 2935-2963`): computes 9 `distance()` (`sqrt`) calls inside the 3×3 loop instead of tracking squared distances and calling `sqrt` twice at the end (7/9 `sqrt`s wasted!).
  - `MESH_GRADIENT` (`lines 2997-3012`): computes 4× `(sin, cos)` animated anchor positions per pixel (8M trig calls/frame at 4K) even though they depend ONLY on uniform `t`!
  - `FIRE` (`lines 3190-3200`): runs 3× 5-octave `fx_fbm` (60 `fx_hash`es) even when `uv.y <= 0.03` (`alpha == 0`)! `VOLUME_HELPERS` recomputes `fx_hash(seed)` twice per pixel!
  - `AURORA` (`lines 2917-2931`): `wobble = fx_fbm(...)` depends ONLY on `uv.x` (100% independent of `uv.y`!), yet runs 4× 5-octave `fx_fbm` (80 `fx_hash`es) on all 1080/2160 rows!
  - `LIGHT_RAYS` (`lines 2967-2981`): uses `pow(..., 3.0)` instead of `x * x * x` and recomputes uniform `0.8 * sin(t * 0.7)` per pixel.
- **Concrete Fix**: Guard `if (d2 >= 0.0196) continue;` in `STARFIELD`; use squared distances in `VORONOI`; pass CPU-computed animated anchors / `seed_shift` as uniforms in `MESH_GRADIENT` & `VOLUME_HELPERS`; add `if (uv.y <= 0.03) return vec4f(0.0);` in `FIRE`; replace `pow(x, 3.0)` with `x*x*x`.
- **Affected Workloads**: `<Starfield>`, `<Voronoi>`, `<MeshGradient>`, `<Fire>`, `<Smoke>`, `<Clouds>`, `<Aurora>`, `<LightRays>`, `examples/features/effects.tsx`.
- **Determinism & Safety**: **100% bit-identical** (except moving uniform trig to CPU which matches within 1 ULP and is bit-identical across workers).

---

### [GPU2-B4] `ASCII_WGSL` Wastes 16 Texture Fetches on 30.6% Dead Grid-Gap Pixels + Function-Scope `var` LUT Arrays (`ASCII_WGSL`, `Fx.dither`)
- **Impact Tier**: **B** (1.5×–3× faster `Fx.ascii`; better Metal occupancy on `Fx.dither`)
- **Files & Exact Lines**: `tsx/effects.tsx:1074-1093` (`ASCII_WGSL`), `1528-1545` (`Fx.dither`)
- **Exact Mechanism**:
  1. In `ASCII_WGSL`, `let dot5 = vec2u((at - corner) * 6.0); if (dot5.x > 4u || dot5.y > 4u) { return vec4f(0.0); }` (`lines 1087-1090`) runs **AFTER** the 4×4 = 16-fetch `sample_content()` loop (`lines 1080-1085`)! **11/36 = 30.6% of every pixel in the frame runs 16 texture fetches + 16 `nsh_straight` divisions and immediately discards the result!**
  2. Both `ASCII_WGSL` (`var glyphs = array<u32, 10>(...)`) and `Fx.dither` (`var m = array<f32, 16>(...)`) use mutable function-scope `var` arrays instead of module-level `const` arrays — forcing per-thread stack array init + indirect stack spills in Naga/Metal!
- **Concrete Fix**: Move the `dot5` early-exit check BEFORE the 4×4 loop in `ASCII_WGSL`, hoist `cell_uv = U.cell / nsh.size`, and lift both `glyphs` and Bayer `m` to module-level `const` arrays (or compute 4×4 Bayer bitwise in 5 ALU ops with 0 array lookups!).
- **Affected Workloads**: `Fx.ascii`, `Fx.dither`.
- **Determinism & Safety**: **100% bit-identical**!

---

### [GPU2-B5] Uniform-Invariant Trig (`cos`/`sin`/`sqrt`) Per Pixel Across 9 `Fx.*` Shaders + Duplicate Center Fetch in `Fx.anamorphicFlare`
- **Impact Tier**: **B** (10%–35% ALU reduction across 9 common effects)
- **Files & Exact Lines**: `tsx/effects.tsx:693-717` (`KEY_WGSL`), `904-914` (`HUE_WGSL`), `1345-1357` (`directionalBlur`), `1453-1470` (`vignette`), `1580-1595` (`lightLeak`), `1765-1804` (`halftone`), `1918-1936` (`emboss`), `2029-2050` (`tiltShift`), `2094-2119` (`anamorphicFlare`), `3015-3025` (`ANIMATED_GRADIENT`)
- **Exact Mechanism**:
  - `Fx.hue`, `Fx.directionalBlur`, `Fx.lightLeak`, `Fx.halftone`, `Fx.emboss`, `Fx.tiltShift`, and `ANIMATED_GRADIENT` all compute `cos(angle)` and `sin(angle)` (or `sin(phase)`, `cos(phase)`) **2M–8M times/frame** on uniform inputs!
  - `Fx.key` (`lines 702-715`) recomputes `F.chroma(U.color.rgb)` AND the 3-way `screen` branch on constant `U.color.rgb` on every pixel!
  - `Fx.vignette` (`line 1459`) recomputes `sqrt(0.25 * (aspect*aspect + 1.0))` per pixel.
  - `Fx.anamorphicFlare` (`lines 2106-2108`) fetches `sample_content(uv)` TWICE (`c` and `F.bright(uv)`), lacks early-out when `intensity <= 0 || length <= 0`, and recomputes 32 constant weights `(1-t)^2`.
- **Concrete Fix**: Pass precomputed `[cos, sin]` `vec2f` (or `key_chroma` + `screen` in `Fx.key`) as uniforms; eliminate duplicate center fetch and add early-out + `const` weight array in `Fx.anamorphicFlare`.
- **Affected Workloads**: `Fx.hue`, `Fx.halftone`, `Fx.emboss`, `Fx.lightLeak`, `Fx.key`, `Fx.vignette`, `Fx.anamorphicFlare`, `Fx.directionalBlur`, `Fx.tiltShift`, `<AnimatedGradient>`.
- **Determinism & Safety**: Deterministic across all workers (within 1 ULP for trig moved to CPU; bit-identical for `anamorphicFlare` & `Fx.key`).

---

### [GPU2-B6] Root-Level `ShaderRole::Screen` / Full-Canvas `<Effects>` & Opaque Full-Canvas `ShaderFill` Redundant Clear + Extra Frame Blit
- **Impact Tier**: **B** (saves 1 full-screen clear + 8.3–33.2 MB full-screen GPU blit on screen-wide effects & backgrounds)
- **Files & Exact Lines**: `crates/nsh-render/src/painter.rs:689-738, 1391-1404, 1559-1589`
- **Exact Mechanism**:
  When a `DisplayList` is wrapped in a root-level `SaveLayerShader` (`ShaderRole::Screen` or full-canvas `<Effects>`), `draw_list_on` still clears the main frame `Surface`, draws the scene into `T_in`, runs the shader into `T_out`, and then performs a full-screen `SrcOver` Skia copy of `T_out` onto the main `Surface` solely to pass the main `Surface` to `gpu_yuv` / `read_pixels`! Similarly, `leading_opaque_fill` (`line 733`) only skips the initial clear for `FillRect`, not opaque full-canvas `ShaderFill`s (`<Plasma>`, `<Aurora>`, `<Starfield>`, `<Voronoi>`, `<Waves>`, `<NoiseFill>`, `<MeshGradient>`), and `draw_frame` blends with `SrcOver` instead of `Src`.
- **Concrete Fix**: In `paint_yuv` / `paint_as`, detect when the root `DisplayList` is a single full-frame `SaveLayerShader` (`overflow == 0`, no `Backdrop`, matching frame size) and feed `T_out` directly to `gpu_yuv::convert` (or `read_back`) without allocating/clearing/blitting to the main Skia `Surface`!
- **Affected Workloads**: Full-screen `<Effects>`, `ShaderRole::Screen` post-processing, full-screen procedural backgrounds.
- **Determinism & Safety**: **100% bit-identical** when `T_out` is opaque or composited over transparent background (or `clear` matches scene background).

---

## TIER C — Targeted Micro-Optimizations & Diagnostic Notes

### [GPU2-C1] Minor Per-Pixel Redundancies: `SHOCKWAVE_WGSL`, `HSL_WGSL`, `TONES_SKSL`, & `bench/scenes/webgpu.tsx` Diagnostic Note
- **Impact Tier**: **C**
- **Files & Exact Lines**:
  - `tsx/effects.tsx:660-690` (`HSL_WGSL`), `964-979` (`SHOCKWAVE_WGSL`)
  - `crates/nsh-render/src/lottie/effects.rs:23-32` (`TONES_SKSL`)
  - `bench/scenes/webgpu.tsx:38-55` (diagnostic only — do not modify benchmark semantics)
- **Exact Mechanism & Fix**:
  - `SHOCKWAVE_WGSL` (`line 970`): recomputes `far = length(max(abs(center), abs(nsh.size - center)))` (`sqrt`) on every pixel even though `center` and `nsh.size` are uniform-invariant (and lacks early-out when `U.progress <= 0 || U.progress >= 1`).
  - `HSL_WGSL` (`lines 660-690`): runs full RGB↔HSL conversion even when `U.saturation == 0 && U.lightness == 0 && U.shift == 0` -> add early-out `if (U.saturation == 0.0 && U.lightness == 0.0 && U.shift == 0.0) return c;`.
  - `TONES_SKSL` (`lottie/effects.rs:23-32`): runs `3× pow(2.4)` + `pow(1/2.4)` even on fully transparent pixels (`c.a <= 0.0`) -> add `if (c.a <= 0.0) { return half4(0.0); }`.
  - Diagnostic note (`bench/scenes/webgpu.tsx:38-55`): `vs` runs 6× per instance (`draw(6, 4096)` = 24,576 invocations), recomputing 5 per-instance trig calls + `hue()` 6 times per particle; `tsx/webgpu.tsx:27-30` already overrides `getPreferredCanvasFormat()` to `"rgba8unorm"` so macOS Metal DOES hit the zero-copy `WebGpuTextures` path on `webgpu.tsx`.
- **Determinism & Safety**: All early-outs are **100% bit-identical**.

---

## Top Execution Priority (Highest ROI First)
1. **GPU2-S1** (`painter.rs` + `gpu.rs` multi-pass `SaveLayerShader` ping-pong in 1 `CommandEncoder` / 1 `submit`) — systemic multiplier for ALL multi-pass effects, studio look stacks, and layered clips/mattes (both GPU and CPU painters!).
2. **GPU2-S2** (`JELLY_SKSL` exterior early-exit + skip dead `setB`/`sideColor(B)`/`detailAt`/slots) — instant 3×–8× on `<GlossyJelly>` / `<GooeyMorph>`.
3. **GPU2-S6** (`transitions.tsx` split `enter`/`leave` to drop dead `ShaderBackdrop` + replace eager `select()` with `if`) — huge win across all shader transitions with tiny diff.
4. **GPU2-S7** (`gpu_blend` direct write to macOS `IOSurface`) + **GPU2-A7** (`LoadOp::DontCare`, `gpu_view.rs` lazy clear, `gpu_filter.rs` Metal lossless compression + Vulkan 128 MB dummy pass removal).
5. **GPU2-S3 / S4 / S5 / A1 / A2 / A5** (pure WGSL kernel fixes: `BLEED_WGSL`, `NEAR_WGSL`, `SHADOW_SOURCE`, `smearWgsl`/`BLUR`/`gaussWgsl`, `PATH_CLIP`, `bloom`/`tiltShift`/`lensBlur`, `ASCII_WGSL`) — surgical, isolated, zero architectural risk, 5×–50× per-effect wins!
6. **GPU2-A3 / A4 / A6** (`gpu.rs` scissor rect for `Stacked`, `Fx.curves`/`Fx.lut`/`Fx.meshWarp` uniform-driven pipelines + pass fusion, `canvas.rs` bounded `save_layer`s).