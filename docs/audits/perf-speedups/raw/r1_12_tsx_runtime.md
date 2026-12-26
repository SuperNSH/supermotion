# TSX / TypeScript Runtime & Component Performance Audit

Pure read-only audit of `/Users/hmziq/nsh/motion/.claude/worktrees/speed/tsx/`, `/Users/hmziq/nsh/motion/.claude/worktrees/speed/bench/scenes/`, and the corresponding Rust IPC/bundler consumers (`bundle.rs`, `driver.rs`, `lottie.rs`, `supermotion-3d/src/json.rs`).

All items below run on QuickJS-JIT's single serial engine thread on every frame (and **16x/frame** under `motionBlur: { samples: 16 }`).

---

## Benchmark & Workload Map

| Workload / Bench Scene | Primary Bottleneck IDs | Dominant Per-Frame TSX Work Verified |
|---|---|---|
| `bench/scenes/simple.tsx` | **TSX-05, TSX-16** | 5 `spring(..., { durationInFrames })` calls/frame hitting `springSettleSeconds` array+join key alloc + `springRate`; eager `AnimatedValue` clock |
| `bench/scenes/kinetic.tsx` | **TSX-04, TSX-05, TSX-16** | **58 `spring()`** + **46 `interpolateColors(..., { space: "oklab" })`** calls/frame (each doing 2 key joins, 2 Map lookups, 3-4 array allocs, 2 range loops, `Math.pow`) |
| `bench/scenes/hold.tsx` | **TSX-05, TSX-16** | `Sequence` eager `AnimatedNode` clock chains on 5 slides; `interpolate` options alloc |
| `bench/scenes/blur16.tsx` | **TSX-06, TSX-16** | **16x/frame** (1440 evals) through two `<Layer>`s with animated `clip`, `filters`, `outline`, `matte`, `left` → `splitOuterStyle`/`splitInnerStyle`/double spread/`resolveCssFilterString` 8-alloc pipeline + unguarded `onLayout` `measured.set` |
| `bench/scenes/4k.tsx` | **TSX-04, TSX-05, TSX-16** | 10 `spring()` + **8 `interpolateColors(..., { space: "oklch" })`** calls/frame (all 8 with identical `progress`!) |
| `bench/scenes/webgpu.tsx` | **TSX-04, TSX-05, TSX-16, TSX-23** | 12 `spring()` + 4 `interpolateColors(..., { space: "oklab" })` + per-frame `new Float32Array` in `effect` |
| `bench/scenes/three3d.tsx` | **TSX-01, TSX-02, TSX-03, TSX-04, TSX-19** | Re-serializing 15 static `Scene3D` fields via `Proxy` + **51-key (~48 `null`) `materialJson`** per mesh + full-scene JSON concat & IPC every frame |
| `<Lottie>` (any `<Composition>`) | **TSX-07** | Rust `AffineFrame` fast path is **100% dead** inside `<Composition>` due to `info.animated === undefined` check |
| Studio live playback | **TSX-08** | `OverlayFrame.look` returns new object on every tick + per-tick `JSON.stringify` + `SYNC_PLAYBACK` full reducer/projection churn |
| Shaders / Effects / Shapes / Morph / Charts / Geo | **TSX-09 .. TSX-15, TSX-17 .. TSX-21** | 16 KB SkSL re-stringified/frame; 4x `ClipTo` tessellation; 63 `spring()`/digit/frame in `CountFlip`; uncached chart text measurement; uncached `parseColor`; 64-sample straight lines |

---

## TIER S — Critical Per-Frame Hot-Path Optimizations

### TSX-01: `three.tsx` — Strip ~48 `null` Fields from `materialJson` & Memoize Static `Scene3D` Header Settings
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/three.tsx:1726-1807` (`materialJson`), `tsx/three.tsx:2481-2526` (`createSceneDescriptor` `buildScene`)
  - Verified Rust consumer: `crates/supermotion-3d/src/json.rs:106-163` (`parse_scene`), `crates/supermotion-3d/src/json.rs:1532-1745` (`material_over`)
- **Exact Mechanism**:
  1. `materialJson` unconditionally emits an object with **~51 properties** (of which ~45-48 are `null` for typical PBR materials like `three3d.tsx`, which only sets `color`, `metalness`, `roughness`). That emits ~1.2 KB of `"clearcoat":null,"clearcoatRoughness":null,...` JSON **per mesh**, serialized in JS, concatenated into every frame's scene JSON, copied across QuickJS→Rust IPC, and parsed into `serde_json::Map` on Rust every frame.
  2. In `buildScene()` (`L2482-2525`), ~15 static `Scene3D` settings (`environment`, `shadows`, `antialias`, `toneMapping`, `background`, `envIntensity`, `exposure`, `fog`, `bloom`, `ssao`, `dof`, `godRays`, `lens`, `post`, `output`, `quality`) are NOT wrapped in `reactive()` memos. On every frame of `three3d.tsx` (where only `camera` and 4 meshes move), `buildScene()` re-validates every prop, re-parses `background` via regexes (`parseColor`), and calls `JSON.stringify` ~10+ times for unchanged settings.
- **Concrete Fix**:
  1. In `materialJson`, build `const out: Record<string, unknown> = {}` and only assign properties when the resolved value is `!== null` (and return `null` if empty). Confirmed in `crates/supermotion-3d/src/json.rs:1532-1745`: EVERY field in `material_over` uses `fields.get("...").filter(|v| !v.is_null())` or `unit_or`/`flag` with default fallback — missing keys and `null` are 100% semantically identical in Rust. Same for `fog: null`, `bloom: null`, `ssao: null`, `background: null` in `parse_scene` (`json.rs:106-159`), which all default identically when omitted.
  2. Wrap static/semi-static `Scene3D` header fragments in `reactive()` computeds inside `createSceneDescriptor` (split into `cameraPart` vs `settingsPart` + optional `dofPart`/`postPart`, etc.), so moving only `camera` or meshes skips all `backgroundValue`/`environmentValue`/`JSON.stringify` work for static settings.
- **Affected Workloads**: `bench/scenes/three3d.tsx` and every `<Scene3D>` composition.
- **Determinism & Safety Notes**: 100% bit-identical. Verified against `crates/supermotion-3d/src/json.rs:106-163, 1532-1745` (even `material_over` for glTF overrides treats `None` and `Some(Value::Null)` identically for every single field).

### TSX-02: `three.tsx` — Fix `Scene3D motionBlur` Discarded `buildScene()` + Frame-0 Full-Scene Memo Bypass
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/three.tsx:804-819` (`reactive`), `tsx/three.tsx:2528-2548` (`createSceneDescriptor` motionBlur loop)
- **Exact Mechanism**:
  1. When `motionBlur` is enabled on `<Scene3D>`, `L2531` executes `buildScene()` once and **discards the entire serialized JSON string**, purely to register reactive dependencies, before looping `mb.samples` times (up to 16x) to call `withSubframe(offset, buildScene)` — paying `(samples + 1)` full builds.
  2. Worse: `reactive()` (`L804-819`) stores `const builtAt = untracked(rootFrame.frame)` and checks `if (sampledFrame !== null && builtAt === sampledFrame) return compute()` to bypass the `computed()` cache. Because EVERY static mesh, light, material, `Text3D` outline, `CustomMesh3D` vertex buffer, and `instances` array is initially evaluated on frame 0 (`builtAt === 0`), on frame 0 `sampledFrame === 0` matches **ALL** static nodes in the scene — bypassing every single memo and re-serializing the entire static scene `mb.samples` (up to 16) times!
- **Concrete Fix**:
  1. Track a per-`reactive()` boolean `dependsOnFrame` (set if `rootFrame.frame` or a reactive prop function was actually read during `compute()`, or check whether `props` contains any function/accessor before wrapping) instead of comparing `builtAt === sampledFrame`. Static `reactive()` nodes never bypass their `computed` cache during subframe sampling, eliminating the Frame-0 16x explosion.
  2. Eliminate the wasted pre-loop `buildScene()` at `L2531`: instead, track whether the first subframe read `rootFrame.frame` via a normal tracked `buildScene()` OR register a lightweight `rootFrame.frame()` read (which `L2530` ALREADY does: `const frame = rootFrame.frame()`!) and let dynamic `reactive()` computeds evaluate directly inside `withSubframe` only when they actually read a function prop / frame signal.
- **Affected Workloads**: Any `<Scene3D motionBlur={...}>` (especially heavy 3D scenes with `Text3D`, `CustomMesh3D`, or `instances`).
- **Determinism & Safety Notes**: 100% bit-identical if dynamic props (any function prop or signal read) are re-evaluated at each subframe offset `((i + 0.5) / mb.samples - 0.5) * shutter`. Must ensure computeds depending on a non-frame signal that itself reads `frame()` still re-evaluate under `withSubframe` (e.g., flag any `reactive()` whose `compute` invokes a function prop or reads `rootFrame.frame()`).

### TSX-03: `three.tsx` — Remove Per-Access `Proxy` Traps, Redundant 8-Signal Mesh Allocations, & Full Static JSON Re-Assembly
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/three.tsx:821-823` (`current(props)` Proxy), `tsx/three.tsx:2653-2680` (`Scene3D` effect posting full JSON), `tsx/three.tsx:2696-2745` (`addObject`)
- **Exact Mechanism**:
  1. `current(props)` (`L821-823`) wraps every 3D component's `props` in `new Proxy({}, { get: (_, key) => read(props[key]) })`. Every property access in `buildScene` (25+/frame), `localMatrix`, `materialPart`, `lightPart`, etc. hits a QuickJS `Proxy` trap instead of direct property lookup.
  2. `addObject` (`L2696-2745`) creates **8 `computed()` signals per `<Mesh>`** (`readLocal`, `readId`, 5 `readParts` for `shape`/`pose`/`instances`/`material`/`shadow`, plus `readBody`). When a single mesh's transform changes (`matrix`), `L2740` rebuilds `{${body},"matrix":${matrix}}` (copying the entire `body` string), and `Scene3D`'s `effect` (`L2663`) re-joins and posts the **entire scene JSON** (all static lights, static meshes, `Text3D` outlines, up to 10k static `instances` matrices) over IPC to Rust `serde_json::from_str` on every frame.
- **Concrete Fix**:
  1. Replace `current(props)` Proxy with direct `read(props.foo)` helper calls (or bind direct getters only for function-valued keys once at mount; static non-function keys don't even need `reactive()` wrappers!).
  2. In `addObject`, skip allocating `computed()` for static parts (check at mount if `props.material`, `props.geometry`, `props.castShadow`, `props.receiveShadow`, etc. are functions; if static, serialize once into a constant string).
  3. (Optional JS+Rust protocol win, high leverage on large scenes): Add incremental/patch messages on `THREE_SCENE_POST` (or separate static asset/body table + per-frame `{ camera, transforms }` overrides) so static meshes/lights/instances are sent & parsed once instead of every frame. Even JS-only (steps 1-2 + TSX-01) cuts `three3d.tsx` JS serialization & JSON payload dramatically.
- **Affected Workloads**: `bench/scenes/three3d.tsx` and all `<Scene3D>` scenes (scales linearly with mesh/instance count).
- **Determinism & Safety Notes**: 100% bit-identical. Wait: remember Solid/NSH JSX props can be compiled as getters on `props` (`Object.getOwnPropertyDescriptor(props, key)?.get !== undefined`)! Before treating a prop as "static", check BOTH `typeof value !== "function"` AND `!Object.getOwnPropertyDescriptor(props, key)?.get`!

### TSX-04: `color.ts` & `color-parse.ts` — Eliminate Per-Frame Color Allocation Churn, Regex Re-Parsing, and 4x RGB `interpolate()`
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/color.ts:41-64` (`interpolatePremultiplied`), `tsx/color.ts:98-107` (`oklabToSrgb`), `tsx/color.ts:157-179` (`fromSpace`, `hueSweep`), `tsx/color.ts:181-281` (`interpolateInSpace`, `interpolateColors`)
  - `tsx/color-parse.ts:7-27` (`parseColor`)
- **Exact Mechanism**:
  1. **`kinetic.tsx` calls `interpolateColors(..., { space: "oklab" })` 46x/frame; `4k.tsx` calls `interpolateColors(..., { space: "oklch" })` 8x/frame (all 8 with identical args!).**
  2. On **every single call**, `interpolateColors`:
     - Allocates `{}` for default `options = {}` (`L264`).
     - Linear-scans `COLOR_SPACES.includes(space)` (`L270`).
     - Concatenates **two** string keys (`colorsKey(colors)` AND `space + "\0" + key`) and performs **two** `Map.get` lookups (`parsedStops` + `spacedStops`) (`L273-280`).
  3. **`interpolatePremultiplied` (default `"rgb"`, `L41-64`)**: Allocates 3 fresh arrays (`rs`, `gs`, `bs`) and recomputes `c[i] * a` on EVERY call, then calls `interpolate()` **4 separate times** (re-validating `inputRange`, finding the segment, and evaluating `easing(progress)` 4x instead of 1x!).
  4. **`interpolateInSpace` (`L181-256`)**:
     - Runs two validation loops over `inputRange` on every call (`L194-199`).
     - Allocates `[v0, v1, v2]` (`L251`), destructures in `fromSpace` → allocates `[l, a, b]` again for `oklch` (`L162`) → allocates `[r, g, b]` in `oklabToSrgb`/`hslToSrgb` (`L102`/`L146`) → allocates `[start, sweep]` in `hueSweep` (`L171-179`) = **3-4 transient arrays per call**.
     - Calls `Math.pow(x, 3)` 3x in `oklabToSrgb` (`L99-101`) and `Math.pow(linear, 1 / 2.4)` 3x in `encode` (`L82`).
  5. **`parseColor` (`tsx/color-parse.ts:7-27`)** has **NO cache**: every call from `three.tsx`, `glossy.tsx`, `runtime-shader.tsx`, `code.tsx`, `morph.tsx`, `wgsl.ts`, `tex.tsx` runs up to 3 regexes (`HEX_COLOR`, `FUNCTION_COLOR`, `NUMBER_TEXT`), `[...hex[1]].map(...).join("")`, `.split(",").map(trim)`, `.slice(0,3).map(Number)`, `.every(...)`.
- **Concrete Fix**:
  1. Cache `parseColor(text)` in a bounded `Map<string, Rgba>` (e.g., 512 entries, returning a frozen/readonly tuple — callers must not mutate) plus a charCode fast-path for 7-char `#rrggbb` avoiding regex entirely.
  2. Attach lazily-populated `oklab?: Triple[]`, `oklch?: Triple[]`, `hsl?: Triple[]`, AND precomputed premultiplied `pr`, `pg`, `pb` arrays directly onto the single `ParsedStops` object — eliminating the second string concat (`space + "\0" + key`) and second `Map` lookup. Also fast-path `colors.length === 2` / WeakMap-keyed by `colors` array identity if frozen/reused, and use a module-level `EMPTY_OPTS` constant instead of `options = {}`.
  3. In `interpolatePremultiplied`, compute `segment` + `progress` ONCE and interpolate `alpha`, `r`, `g`, `b` inline with zero array allocations.
  4. In `interpolateInSpace`, inline `fromSpace`/`oklabToSrgb`/`hslToSrgb`/`hueSweep` using scalar local variables (zero array allocations!), merge the two `inputRange` validation loops into one (with a 2-element fast path), and for identical repeated calls (like `4k.tsx`'s 8x identical `glowColor()` or `kinetic.tsx`'s 2x identical `accent()` per card), keep a tiny 1-4 slot last-call result cache or small bounded LRU keyed on `(parsed, space, input, range/opts)` when `easing === undefined`.
- **Affected Workloads**: `bench/scenes/kinetic.tsx` (46x/frame), `bench/scenes/4k.tsx` (8x/frame), `bench/scenes/webgpu.tsx` (4x/frame), `three.tsx`, `glossy.tsx`, `charts.tsx`, `audio-data.tsx`, `morph.tsx`.
- **Determinism & Safety Notes**:
  - Scalar inlining, single-pass `ParsedStops` caching, and `parseColor` caching are **100% bit-identical**.
  - **CAUTION on `Math.pow(x, 3)` vs `x * x * x`**: On some libm implementations `pow(x, 3.0)` can differ by 1 ULP from `x * x * x` (which after `encode` + `Math.round(v * 255)` could theoretically flip an exact `.5` boundary pixel). Verify bit-identity across tests before changing `Math.pow(x, 3)` (or keep `Math.pow` if any test differs; the array/cache/duplicate-call wins already capture the bulk of the JS overhead with zero ULP change).

### TSX-05: `math.ts` — Optimize `spring()` (`springRate`, `springSettleSeconds`, `local <= 0`) & `interpolate()`
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/math.ts:99-119` (`interpolate`), `tsx/math.ts:173-270` (`springValue`, `springSettleSeconds`, `springRate`, `spring`)
- **Exact Mechanism**:
  1. **`springRate(config)` (`L208-219`)** runs `Math.sqrt` and allocates `{ omega, zeta }` on **every single `spring()` call** (58x/frame in `kinetic.tsx`, 12x/frame in `webgpu.tsx`, 10x/frame in `4k.tsx`, 5x/frame in `simple.tsx`), even when `config` is a constant preset like `springPresets.snappy` or omitted (`EMPTY_SPRING`).
  2. **`springValue` (`L173-188`)** recomputes `omega * Math.sqrt(1 - zeta * zeta)`, `zeta * omega`, and `(omega * omega) / r2` on every call.
  3. **`springSettleSeconds` (`L193-204`)**:
     - On EVERY `spring({ ..., durationInFrames })` or `reverse: true` call (e.g., `simple.tsx` 5x/frame, `morph.tsx` everywhere), allocates `[omega, zeta, threshold, velocity].join(":")` (1 array + 4 float-to-string conversions + joined string) just to probe `settleCache`!
     - On cache miss (startup / first frame for each unique spring config), ALWAYS loops all **14,400 iterations** (`for (let t = 0; t < 60; t += 1/240)`) evaluating `Math.exp`/`cos`/`sin` up to 60s even when the spring settles in 0.6s!
  4. **No `local <= 0` fast path (`L262-269`)**: Staggered elements before their `delay` (`local <= 0`, e.g. `kinetic.tsx` cards with delays up to 28 frames) still call `springSettleSeconds` and `springValue(zeta, omega, 0, velocity)` (`Math.exp(0)`, `Math.cos(0)`, `Math.sin(0)`, `Math.sqrt`).
  5. **`interpolate()` (`L99-119`)**: Default arg `options = {}` allocates `{}` on every call without options; runs two separate loops over `inputRange`/`outputRange` instead of one + a 2-element fast path (`inputRange.length === 2` covers >95% of calls).
- **Concrete Fix**:
  1. Cache precomputed `SpringParams` (`{ omega, zeta, decay, damped, invDamped, r1, r2, invDiff }`) in a `WeakMap<SpringConfig, SpringParams>` (with a small numeric-key fallback map for inline `{ stiffness, damping }` literals, and a direct constant for `EMPTY_SPRING`). Note: guard WeakMap caching against mutated config objects by checking `cached.m === mass && cached.s === stiffness && cached.d === damping` (3 numeric compares, zero alloc).
  2. In `springSettleSeconds`, avoid array/string allocation on cache hits by storing default-threshold/zero-velocity `settle` directly on the cached `SpringParams` object! On cache miss, compute the exact analytical decay envelope upper bound:
     - For `0 < zeta < 1`: `|1 - springValue(t)| <= exp(-zeta*omega*t) * hypot(1, (zeta*omega - velocity)/damped)`. Once `t` exceeds the `t_bound` where this envelope `<= threshold` (using strict `<` with safety margin, e.g., `+ 1/240`), NO subsequent step can ever exceed `threshold` — so break immediately instead of running all 14,400 steps! (Same exact envelope for `zeta === 1` and `zeta > 1`.)
  3. Fast-path `local <= 0` (when `!options.reverse`): skip `springSettleSeconds` and `springValue` completely; return `config.overshootClamping && to < from ? to : from`.
  4. In `interpolate()`, use module-level `const EMPTY_INTERP: InterpolateOptions = {}`, merge the two validation loops, and inline a zero-alloc fast path for `inputRange.length === 2`.
- **Affected Workloads**: ALL 7 bench scenes (`kinetic.tsx` 58x/frame, `webgpu.tsx` 12x/frame, `4k.tsx` 10x/frame, `simple.tsx` 5x/frame, `hold.tsx`), `morph.tsx`, `transitions.tsx`, `blocks.tsx`.
- **Determinism & Safety Notes**:
  - **100% bit-identical** when formulas retain the exact operation order in `springValue` (especially keeping `zeta * omega` / `damped` computed identically).
  - **CRITICAL edge case caught**: At `L268`, when `config.overshootClamping` is `true` and `to < from`, `Math.max(0, 1)` evaluates to `1` (returning `to` instead of `from` at `local <= 0`). The `local <= 0` fast-path MUST preserve `config.overshootClamping && to < from ? to : from`!
  - Analytical upper-bound early-exit in `springSettleSeconds` guarantees the EXACT same `settle` float because the skipped tail has `|1 - springValue(t)| <= envelope(t) < threshold` for all `t >= t_stop`.

### TSX-06: `layer.tsx` — Eliminate Per-Subframe Style/Filter Allocation Storm & Unguarded `onLayout` Signal Loops
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/layer.tsx:688-717` (`ellipseOuterStyle`/`ellipseInnerStyle`), `tsx/layer.tsx:772-811` (`pathShaderUniforms`), `tsx/layer.tsx:1089-1135` (`resolveCssFilterString`, `normalizeFilterSteps`, `filterObjectToCssList`), `tsx/layer.tsx:1185-1257` (`Layer`)
- **Exact Mechanism**:
  Under `blur16.tsx` (`motionBlur: { samples: 16 }`), BOTH `<Layer>`s re-evaluate **16x per frame (1440x over 90 frames)**:
  1. `outerStyle()` (`L1242`) calls `splitOuterStyle(props.style, fillByDefault)` (`Object.keys` + allocates object) → `applyCompositing` (`L1185`) immediately spreads `{ ...base }` copying the entire object a **2nd time** → `resolveOutline` (`L1101`) allocates yet another object + `Object.assign`.
  2. `useInnerView` (`L1206`) runs `splitInnerStyle(props.style)` on EVERY subframe whenever ANY outer property changes (like `left: 160 + progress() * 220` in `blur16.tsx`), re-copying all inner keys and emitting a brand-new `style` object to the inner `<View>` even though inner properties (`backgroundColor`, `borderRadius`, etc.) never changed!
  3. **`onLayout` (`L1247-1255`)**: `measured.set({ width, height })` sets a **brand-new object** on every layout callback with NO equality guard! That spuriously notifies every `currentBox()` consumer (`resolveInsetClipPath`, `ellipseOuterStyle`, `ellipseInnerStyle`, `ellipseShaderUniforms`) even when `{ width, height }` is unchanged.
  4. **`resolveCssFilterString` (`L1089-1097`)** calls `normalizeFilterSteps` → allocates `list`, `steps[]`, `{ kind: "css", filter }` wrapper objects, `filterObjectToCssList` (`Object.keys` + `out[]`), `.some()`, `.map()`, `.join(" ")` — **~8 temporary objects/arrays per subframe** just to format `"blur(...) drop-shadow(...) brightness(...) saturate(...)"`!
  5. `ellipseOuterStyle` & `ellipseInnerStyle` (`L688-717`) both compute `ellipseParams(clip, box)` redundantly (2x per frame). `pathShaderUniforms` (`L772-811`) re-flattens cubic Beziers (`pathSegmentsOf`) on every reactive update without memoizing by `clip.d`.
- **Concrete Fix**:
  1. Guard `onLayout`: `const prev = untracked(measured); if (prev !== null && prev.width === width && prev.height === height) return; measured.set({ width, height });`.
  2. In `applyCompositing`, mutate the fresh object already returned by `splitOuterStyle` (avoid `{ ...base }` second copy) and inline outline properties directly without allocating an intermediate `resolveOutline` object.
  3. Cache `splitInnerStyle` output in a `computed` with shallow equality so outer-only motion (`left`, `transform`) doesn't re-emit a new inner `style` object to NSH on every subframe!
  4. Add a direct `resolveCssFilterString` fast-path (when `filters` is a single object or array of objects/strings, write CSS tokens directly into one `parts: string[]` without allocating `{ kind: "css", filter }` step objects, `normalizeFilterSteps`, `.some()`, or `.map()`).
  5. Memoize `ellipseParams` in one `computed` shared by `ellipseOuterStyle` & `ellipseInnerStyle`, and memoize `pathSegmentsOf` by `d` string.
- **Affected Workloads**: `bench/scenes/blur16.tsx` (16x/frame!), and every `<Layer>` composition.
- **Determinism & Safety Notes**: 100% bit-identical. Preserve exact CSS filter token ordering and `hadOutline` reset behavior when `props.outline` transitions from defined to `undefined`.

### TSX-07: `lottie.tsx` & `index.tsx` — Fix Broken `Lottie` `affine` Fast Path (Currently 100% Dead Inside `<Composition>`)
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/lottie.tsx:238-266` (`Lottie`)
  - `tsx/index.tsx:373` (`mountComposition` sets `animated: clock`), `tsx/index.tsx:494-505` (`Sequence`), `tsx/index.tsx:644-662` (`Freeze`)
  - Verified Rust consumer: `crates/supermotion/src/lottie.rs:103, 335-339, 367-390` (`AffineFrame`)
- **Exact Mechanism**:
  `crates/supermotion/src/lottie.rs` implements a zero-IPC `AffineFrame` fast path where Rust directly computes `local_frame = affine.trim_before + (position - affine.start) * affine.rate` without JS sending per-frame `supermotion:lottie` IPC messages.
  **However, `tsx/lottie.tsx:245` checks `info.animated === undefined`:**
  ```ts
  const affine = !info.looped && info.loop === undefined && info.animated === undefined && ...
  ```
  Inside EVERY `<Composition>`, `tsx/index.tsx:373` ALWAYS provides `{ ...rootFrame, animated: clock }`, and `Sequence`/`TransitionSeries`/`Camera` ALWAYS propagate `animated`! Therefore `info.animated === undefined` is **ALWAYS `false`**, permanently disabling `affine` and forcing every `<Lottie>` into `DYNAMIC_SLOTS` + per-frame `supermotion:lottie` IPC batches!
- **Concrete Fix**:
  1. Add an explicit `nonAffine?: boolean` (or `affine?: boolean`) flag on `FrameInfo` (`tsx/host.ts:8`): default `false` on `rootFrame`/`Composition`, inherited by `Sequence`/`TransitionSeries`/`Camera`, and set to `true` ONLY when time mapping is genuinely non-affine: `<Freeze>` (`index.tsx:656`), `<Loop>`/`<SeamlessLoop>` (`index.tsx:578, 618`), held `<Sequence>` (`premountFor > 0 || postmountFor > 0`, `index.tsx:494`), and `player.tsx` if non-affine.
  2. In `tsx/lottie.tsx:242-248`, replace `info.animated === undefined` with `!info.nonAffine`.
- **Affected Workloads**: Every composition using `<Lottie>` (eliminates 100% of per-frame JS frame-listener work & IPC round-trips for standard/sequenced `<Lottie>` playback).
- **Determinism & Safety Notes**: 100% bit-identical — verify `affine.trim_before + (position - affine.start) * affine.rate` matches `Sequence`'s `trimBefore + (parent.frame() - offset) * playbackRate` for nested sequences (note: in `Sequence`, `start = parent.toAbsolute(offset)` and `rate = parent.rate * playbackRate`, so check nested `trimBefore` composition carefully: when nested `Sequence` has `parent.trimBefore !== 0`, `start = parent.start + (offset - parent.trimBefore) / parent.rate`, so `(abs - start) * rate + trimBefore = (abs - parent.start) * parent.rate * playbackRate - (offset - parent.trimBefore) * playbackRate + trimBefore` — verify that matches nested `raw()` when `parent.trimBefore !== 0`; if not, also set `nonAffine: true` on nested `trimBefore` sequences!).

### TSX-08: Studio Playback Frame-Tick Bottlenecks (`native-studio-stage-layers.tsx`, `native-studio-store.ts`, `native-studio-reducer.ts`, `native-studio-eval.ts`)
- **Impact Tier**: **S** (for Studio interactive playback)
- **Files & Exact Lines**:
  - `tsx/native-studio-stage-layers.tsx:203-206` (`samePlace`), `tsx/native-studio-stage-layers.tsx:338-344, 376-408` (`OverlayFrame` `look` computed & `p()` repeated calls)
  - `tsx/native-studio-store.ts:340-419` (`samePaused`, `project`, `ui` computed, `dispatch`)
  - `tsx/native-studio-reducer.ts:1833-1906` (`payloadProblem`, `isStudioAction`, `apply`)
  - `tsx/native-studio-eval.ts:186` (`evalLayerAtFrame`), `tsx/native-studio-eval.ts:346-354` (`placedMatrix`)
- **Exact Mechanism**:
  1. **Critical memo-invalidation bug in `OverlayFrame` (`native-studio-stage-layers.tsx:341`)**:
     ```ts
     if (shown === layer()) return { source: shown, layer: shown, key: "" };
     ```
     On EVERY playback frame tick, even for static layers with ZERO style/color keyframes, `look` returns a **brand-new object** instead of `previous` (`if (previous && previous.source === shown && previous.key === "") return previous`)! This invalidates ALL downstream computeds (`shadowless`, `boxed`, `looked`, `OverlayBody`, `DropShadows`, `LookBox`) on EVERY frame tick for EVERY visible layer!
  2. **Per-tick `JSON.stringify` (`native-studio-stage-layers.tsx:343`)**: Whenever a layer has any style/color keyframe, `look` executes `JSON.stringify([shown.text, shown.box, shown.framing, shown.filters, shown.mask, shown.blur, shown.backdropBlur, shown.width, shown.height, shown.padding])` on every frame tick.
  3. `p()` (`L338, L376-408`) is called 9x inside `<View style={{ ... }}>` (and allocates `{ ...RESTING, ... }` 9x when `placed` is null); `samePlace` (`L203-206`) allocates `Object.keys(b)` (14 keys) + `.every(...)` per active layer per frame.
  4. On EVERY playback frame tick, `SYNC_PLAYBACK` flows through `isStudioAction` → `payloadProblem` (`[...fields.required, ...fields.optional]` alloc) → `apply` (`Object.entries` + `.filter` + `Object.fromEntries` + `Object.keys` + `{ ...state }`) → `state.set(next)` → `project()` → `samePaused` (`Object.keys(b)` 28 keys + `.every`).
  5. `evalLayerAtFrame` (`L186`) allocates `[[layer.transitionIn, false], [layer.transitionOut, true]]` (3 arrays) per layer per frame even when both are `null`; `placedMatrix` (`L346-354`) allocates 3 temporary 6-element arrays per call.
- **Concrete Fix**:
  1. Fix `native-studio-stage-layers.tsx:341`: `if (shown === layer()) return previous !== undefined && previous.source === shown && previous.key === "" ? previous : { source: shown, layer: shown, key: "" };`.
  2. Replace `JSON.stringify([...])` at `L343` with a direct shallow/structural equality check against `previous.layer` (or compare only fields actually targeted by `style`/`color` keyframes!).
  3. Replace `Object.keys(b).every(...)` in `samePlace` and `samePaused` with explicit field-by-field comparisons; bind `const cur = p()` once in `OverlayFrame` style; fast-path `SYNC_PLAYBACK` frame-only ticks in `native-studio-store.ts` (avoiding `Object.entries`/`fromEntries` reducer clone when only `playback.frame` advances); guard `layer.transitionIn`/`transitionOut` before allocating arrays and compute `placedMatrix` directly in 1 array.
- **Affected Workloads**: Native Studio interactive preview & timeline scrubbing/playback.
- **Determinism & Safety Notes**: 100% identical visual output and state transitions.

---

## TIER A — High-Impact Subsystem Optimizations

### TSX-09: `runtime-shader.tsx` & `glossy.tsx` — Stop Re-Stringifying 16 KB `JELLY_SKSL` Every Frame & Hoist `BlurRevealText`
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/runtime-shader.tsx:148-205` (`RuntimeShader`)
  - `tsx/glossy.tsx:1060-1122` (`jellyUniforms`, `GooeyMorph`), `tsx/glossy.tsx:1353-1384` (`BlurRevealText`)
  - Rust consumer: `crates/supermotion/src/driver.rs:452-469` (`RUNTIME_SHADER_POST`)
- **Exact Mechanism**:
  1. Every frame, `RuntimeShader` (`L174-184`) sorts `Object.keys(rawUniforms)` (48 keys in `GooeyMorph`), runs `JSON.stringify({ source, uniforms, images })` — re-escaping and serializing the **entire ~16 KB `JELLY_SKSL` shader source** (plus any inline SVG images) — builds `${w}x${h}:${json}`, and sends the full 16 KB JSON over IPC even though `source` and `images` never change!
  2. `GooeyMorph` (`L1092-1122`): `build()` re-parses `paletteOf` (up to 8 colors via uncached `parseColor` regexes) and `slotsOf` on every frame even when `from`/`to`/`fromColors`/`toColors` are static, and `jellyUniforms` allocates 5 intermediate objects + spreads 48 keys.
  3. `BlurRevealText` (`L1353-1384`): `poseOf(index)` calls `inked()` (`measured().units.filter(...)`) and `read(props.progress)` **N times per frame** (once per word/character).
- **Concrete Fix**:
  1. In `runtime-shader.tsx`, cache the JSON-escaped `"source":${JSON.stringify(source)}` and `"images":${JSON.stringify(images)}` fragments keyed by identity so per-frame serialization only formats numeric `uniforms` (and optionally extend `RUNTIME_SHADER_POST` to allow `{ id, uniforms }` incremental updates without re-sending `source` at all). Also cache the sorted uniform key list when key count/order hasn't changed.
  2. In `GooeyMorph`, memoize `paletteOf` and `slotsOf` in `computed`s separate from `progress`, and write all 48 keys directly into a single uniform object in `jellyUniforms`.
  3. In `BlurRevealText`, hoist `inked` into a `computed` and compute progress once per frame (or in a shared `computed`) instead of inside per-unit `poseOf(index)`.
- **Affected Workloads**: `<RuntimeShader>`, `<GooeyMorph>`, `<BlurRevealText>`, glossy presets.
- **Determinism & Safety Notes**: 100% bit-identical. Keep uniform key ordering deterministic if Rust hashes the payload string.

### TSX-10: `effects.tsx` — Eliminate 4x `ClipTo` Tessellation, Multi-Pass Re-Flattening, Per-Call WGSL Rebuilds, & Particle Loop Waste
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/effects.tsx:2860-2898` (`ClipTo`)
  - `tsx/effects.tsx:1318-2360` (`Fx.*`, `stepsAt`, `Effects`)
  - `tsx/effects.tsx:3586-3936` (`confettiPainter`, `rainPainter`, `sparksPainter`, `fireworksPainter`, `emitterPainter`)
- **Exact Mechanism**:
  1. **`ClipTo` (`L2860-2898`)**: `rings()` (which runs full `walkPath` + cubic Bezier tessellation) is NOT a `computed`, and is invoked up to **4 times per frame** (`isOneRing()` in `source`, `outline = rings().flat()`, `isOneRing()` in `uniforms`, `followingCorners(rings())`).
  2. **Multi-pass `Effects` (`L2300-2380`)**: Calls `stepsAt(props.chain, ...)` (`chain.flatMap(...)`) once per pass per frame instead of sharing one `computed`.
  3. **Inline `Fx.*` factories (`L1318-2260`)**: Calling `Fx.blur`, `Fx.bloom`, `Fx.gradientMap`, `Fx.meshWarp`, `Fx.curves` inside reactive functions rebuilds large WGSL template strings (`gaussWgsl`, `.replace(...)`, `gradientMapSource`) on every frame, defeating string-identity short-circuiting (`keyOf(step) !== slot.functions` at `L2347`). `Fx.blur` allocates 4 `ShaderStep` objects + 2 `gaussWgsl` strings even when `linear === false`; `Fx.curves` recomputes a 256-sample `monotoneCubic` + WGSL array string on every call.
  4. **Particle painters (`L3586-3936`)** (up to 5,000 particles/frame):
     - `rainPainter` (`L3660`): computes `Math.sin(slant)` and `Math.cos(slant)` **inside the per-raindrop loop** for constant `slant`.
     - `fireworksPainter` (`L3785-3793`): calls `drift(..., 2.4, tailAge)` 2x and `drift(..., 2.4, age)` 2x (**4 `Math.exp` per spark = 224 `Math.exp`/burst**) even though `age` and `tailAge` are constant across all sparks in a burst!
     - `confettiPainter` (`L3598-3599`), `sparksPainter` (`L3711-3714`), `emitterPainter` (`L3900-3901`): call `drift(v, damping, age)` twice with the same `(damping, age)` (2x `Math.exp`/particle); `cycleAge` allocates `{ cycle, age }` per particle; `emitterPainter` allocates an `at` closure + `{ x, y }` + calls `pointOf("origin", ...)` per particle!
- **Concrete Fix**:
  1. Wrap `rings` in `computed(() => ...)` in `ClipTo` (4x → 1x tessellation/frame).
  2. Share one `computed(() => stepsAt(...))` across all passes in `Effects`.
  3. Cache generated WGSL strings in small `Map`s keyed by structural params (`radius`/`linear` for `gaussWgsl`, stop count for `gradientMapSource`, etc.); skip allocating dead linear-transfer steps when `linear === false`; memoize `Fx.curves` LUT by control points.
  4. Hoist `Math.sin(slant)`/`Math.cos(slant)` out of `rainPainter` loop; precompute `drag = (1 - Math.exp(-d * age)) / d` ONCE per burst in `fireworksPainter` and ONCE per particle in `confetti`/`sparks`/`emitter`; inline `cycleAge` scalars and hoist `origin`/`at` out of `emitterPainter` loop.
- **Affected Workloads**: `<ClipTo>`, `<Effects>`, `<Fx.*>`, `<Particles>`, `<Emitter>`, `<Fireworks>`, `<Rain>`, `<Confetti>`, `<Sparks>`.
- **Determinism & Safety Notes**: 100% bit-identical (`v * ((1 - Math.exp(-d * age)) / d)` has the exact same multiplication order as `drift` when `drift` is rewritten as `v * factor` — verify `drift`'s exact formula `((1 - Math.exp(-damping * age)) / damping) * velocity` to keep exact float rounding!).

### TSX-11: `shapes.tsx`, `path.ts`, `stroke.ts` — Eliminate Double/Triple `Path` Work, 64-Sample Straight Lines, & `parsePath` Cache Thrashing
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/shapes.tsx:286-298` (`Path`), `tsx/shapes.tsx:468-669` (`makeRect`, `makeCircle`, `makeEllipse`, `makePolygon`, `makeStar`, `makePie`, `makeArrow`, `makeLine`, `makeGrid`, `makeCross`)
  - `tsx/path.ts:125-153` (`measureData`), `tsx/path.ts:197-218` (`tangentAtLength`)
  - `tsx/stroke.ts:13-36` (`ribbonOf`)
- **Exact Mechanism**:
  1. **`Path` (`tsx/shapes.tsx:286-298`)**: Both `box()` (inside `style`) and `draw` independently invoke `dataOf(props.d)` (re-executing `Morph` / `HatchFill` twice per frame!), `resolvePaint` (2x), and `boxOf` (2x, computing `ribbonOf` 2x — and `paintStroke` computes `ribbonOf` a **3rd time**!).
  2. **Shape generators (`shapes.tsx:468-669`)**: Build SVG path strings (`M ${x} ${y} L ... A ...`) and pass them to `parsePath()`, which thrashes the 256-entry `parsedCache` (clearing the whole cache every 256 animated frames!) instead of constructing `PathData` curves directly.
  3. **`measureData` (`path.ts:125-153`)**: Runs a `SAMPLES = 64` cubic Bezier subdivision loop + 64 `Math.hypot` calls on **EVERY** curve — including straight `lineCurve` segments (polygons, polylines, grids, morphed paths, Voronoi, contours)!
  4. **`tangentAtLength` (`path.ts:197-218`)**: Allocates `span.points.map(Math.abs)` + spreads into `Math.max(...)` on every call. Paired `pointAtLength` + `tangentAtLength` calls (`TextPath`, `MotionPath`, `pathPlaces`, `emitArrowHead`, `stampsAlong`) execute TWO binary searches instead of one combined `sampleAtLength`.
  5. **`ribbonOf` (`stroke.ts:13-36`)**: Wraps every single `curve` in a brand-new `piece: PathData = [curve]` array and calls `pathLength(piece)` + `pointAtLength(piece, ...)` — triggering a fresh 64-sample `measureData` + WeakMap entry per curve!
- **Concrete Fix**:
  1. In `Path`, unify `dataOf`, `resolvePaint`, `boxOf`, and `ribbonOf` into a single `computed` shared by `style` and `draw`.
  2. Have shape generators (`makeRect`, `makePolygon`, `makeStar`, `makeLine`, `makeGrid`, `makeCross`, etc.) construct `PathData` (`lineCurve`/`cubicCurve`) directly without round-tripping through string formatting + regex `parsePath`.
  3. In `measureData`, detect collinear/straight `lineCurve` segments (e.g., tag `lineCurve` with a `linear: true` flag or check control points `(c1 - p0) == (p1 - p0)/3 && (c2 - p0) == 2*(p1 - p0)/3`) and compute length with a single `Math.hypot(x3 - x0, y3 - y0)` (64x faster for polygonal paths!).
  4. In `tangentAtLength`, replace `Math.max(...span.points.map(Math.abs))` with a scalar loop; add a combined `sampleAtLength(data, dist)` returning `{ point, tangent }` in one binary search.
  5. In `ribbonOf`, sample curves directly from the already-measured parent `PathData` (using its cumulative length table) instead of wrapping each curve in a fresh `[curve]` array.
- **Affected Workloads**: `<Path>`, `<Morph>`, `<HatchFill>`, `<TextPath>`, `<MotionPath>`, `<Rect>`/`<Circle>`/`<Polygon>`/`<Star>`/`<Arrow>`/`<Beam>`/`<Limb>`, tapered/variable-width strokes.
- **Determinism & Safety Notes**:
  - `Path` memoization, direct `PathData` construction, `tangentAtLength` scalar max, `sampleAtLength`, and `ribbonOf` reuse are **100% bit-identical**.
  - **CAUTION on `measureData` straight-line shortcut**: Summing 64 `Math.hypot(dx/64, dy/64)` steps vs 1 `Math.hypot(dx, dy)` can differ by a few ULPs (at `~1e-13`). For `draw`/`dash` progress or `pointAtLength`, this is visually sub-pixel-invisible, but verify existing snapshot tests; if strict bit-exactness on `pathLength()` unit tests is required, verify tolerance or apply to `linear` curves created internally.

### TSX-12: `transitions.tsx` & `animate.tsx` — Memoize `Window` `phaseAt` & Stop Eager Dual Transform Computation
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/transitions.tsx:649-716` (`Window`)
  - `tsx/animate.tsx:290-301` (`Animate`), `tsx/animate.tsx:330-358` (`Idle`)
- **Exact Mechanism**:
  1. **`Window` (`transitions.tsx:649-716`)**: Calls `phaseAt(props, local())` (which executes `spring()` when using `springTiming`!) **5-6 times per frame per active window**. Worse, during the 80-90% steady-state middle frames (outside enter/exit transitions), `Window` still rebuilds fresh `outerStyle`/`innerStyle` objects every frame because `phase` is not memoized in a `computed` with equality short-circuiting.
  2. **`Animate` (`animate.tsx:290-301`)** & **`Idle` (`animate.tsx:330-358`)**: Calls `joinTransform(own, transformOf(visual), transformSteps(visual))` — eagerly computing BOTH the CSS transform string (`transformOf`) AND an 8-object `TransformStep[]` array (`transformSteps`) on **every frame**, then discarding one of them! Also runs on steady-state `REST` frames.
- **Concrete Fix**:
  1. Wrap `phaseAt(props, local())` in a `computed` with value equality (`previous` returned unchanged during steady-state `{ state: "idle", progress: 1 }` frames), eliminating both the 5-6x redundant `spring()` calls during transitions and all per-frame style rebuilds during middle frames.
  2. Make `joinTransform` lazy (check whether `own` is an array/AnimatedNode first, then call ONLY `transformSteps(visual)` OR `transformOf(visual)` — never both!) and return a static constant when `visual === REST`.
- **Affected Workloads**: `<TransitionSeries>`, `<Animate>`, `<Idle>`.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-13: `morph.tsx` — Eliminate Massive Redundant `spring()` Evaluations (`CountFlip` ~63x/digit, `CrossMorph` ~24x)
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/morph.tsx:649-731` (`TextMorph`), `tsx/morph.tsx:740-792` (`CrossMorph`/`CrossLayer`), `tsx/morph.tsx:802-847` (`Flip`/`FlipFace`), `tsx/morph.tsx:926-967, 1052-1097` (`CountFlip`/`DigitCard`), `tsx/morph.tsx:1515-1535` (`LogoGrid`/`LogoCell`)
- **Exact Mechanism**:
  1. **`CountFlip` / `DigitCard`**: Unmemoized `view()` is called 5x + `shown()` 2x = 7x `flapAt` × up to 9 `textAt` evaluations = **~63 `spring()` + string-formatting calls per digit per frame**!
  2. **`CrossMorph` / `CrossLayer`**: Unmemoized `progress()` is called ~12x per layer = **~24 `spring()` calls per frame**!
  3. **`Flip` / `FlipFace`**: Unmemoized `spin()` is called **6x per frame**!
  4. **`LogoGrid` / `LogoCell`**: `reveal()` is called 2x per cell per frame.
  5. **`TextMorph`**: `glyphStyle` calls `textStyleOf(font)` + double object spread per glyph per frame.
- **Concrete Fix**:
  Wrap `view`, `shown`, `progress`, `spin`, and `reveal` in `computed()` signals (1 evaluation per frame instead of 6-63x!), and hoist static `baseTextStyle = textStyleOf(font)` out of per-glyph `TextMorph` loops.
- **Affected Workloads**: `<CountFlip>`, `<CrossMorph>`, `<Flip>`, `<LogoGrid>`, `<TextMorph>`.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-14: `charts.tsx` — Cache Layout & Skia Text Measurements Across All Chart Types
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/charts.tsx:1076-1235` (`paintBars`), `tsx/charts.tsx:1327-1441` (`paintLines`), `tsx/charts.tsx:1471-1517` (`Sparkline`), `tsx/charts.tsx:1594-1748` (`PieChart`), `tsx/charts.tsx:1756-1880` (`RaceChart`), `tsx/charts.tsx:1889-1970` (`Gauge`), `tsx/charts.tsx:2790-2860` (`AnimatedTable`)
- **Exact Mechanism**:
  1. **`RaceChart` (`L1756-1880`), `Sparkline` (`L1471-1517`), `Gauge` (`L1889+`), `AnimatedTable` (`L2790-2860`)** do **NOT** use `layoutCache`! `RaceChart` re-scans ALL `keyframes`, rebuilds `names[]`, validates every value, ranks every keyframe, builds palette colors, and runs `widestOf(cx, names)` (Skia `measureText` IPC!) on **every single frame**! `AnimatedTable` re-runs `fitText` (binary-search `measureText`) for every column header and every string cell on **every single frame**!
  2. Even charts WITH `layoutCache` (`BarChart`, `LineChart`, `AreaChart`, `PieChart`) leave expensive layout + `measureText` work inside the per-frame `paint*` function:
     - `paintBars` (`L1076-1235`): Re-runs `widestOf`, `fitTicks`, `widestNumberOf`, `strideFor` (`lineCountOf` measuring every category label!), `fitText`, and `wrapText` on **every frame**!
     - `paintLines` (`L1327-1441`): Re-runs `ticksFittingHeight`, `widestNumberOf`, `cumulativeOf`, `smoothRun` (monotone cubic spline subdivision), `strideFor` (looping `lineCountOf`!), and `wrapText` on **every frame**!
     - `PieChart` (`L1626-1748`): Re-runs `formatNumber`, `widestNumberOf`, `widestOf`, and `fitText` on **every frame**!
- **Concrete Fix**:
  1. Wrap `RaceChart`, `Sparkline`, `Gauge`, and `AnimatedTable` static model + column widths + pre-fitted header/cell text strings in `layoutCache(box, (cx, box) => ...)`.
  2. Move static box-dependent geometry (ticks, plot `Rect`, `cumulativeOf`, `smoothRun` points, `stride`, `shown`, wrapped/fitted category & legend strings) inside `layoutCache(box, (cx, box) => ...)` for `BarChart`, `LineChart`, `AreaChart`, and `PieChart` — since `layoutCache` already receives `(cx, box)`!
- **Affected Workloads**: All data-visualization compositions (`BarChart`, `LineChart`, `AreaChart`, `PieChart`, `RaceChart`, `Sparkline`, `Gauge`, `AnimatedTable`).
- **Determinism & Safety Notes**: 100% bit-identical (`layoutCache` is scoped to the component instance and constant `box`; ensure `chartFont = ink.font` is set before measuring inside `layoutCache`).

### TSX-15: `noise.ts` & `math.ts:noise` — Eliminate Per-Call Closures, Map Lookups, & Boxed Arrays in Noise Functions
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/noise.ts:44-167` (`permutation`, `noise2D`, `noise3D`), `tsx/noise.ts:185-235` (`curlNoise2D`, `fbm`), `tsx/noise.ts:285-350` (`worley2D`, `noise4D`)
  - `tsx/math.ts:342-348` (`noise`)
- **Exact Mechanism**:
  1. **`math.ts:346` (`noise(x, seed)`)**: `return at(floor) + (at(floor + 1) - at(floor)) * smooth` calls `at(floor)` **TWICE**! Every single call allocates **3 strings** (`${seed}:${i}`) + **3 `mulberry32` closures** and hashes `floor` twice!
  2. **`noise.ts`**:
     - `permutations` stores boxed `number[]` instead of `Uint8Array(512)` and does a `Map.get(seed)` on every `noise2D`/`noise3D` call.
     - `noise2D` (`L97-116`) allocates a `gradient` closure on every call and computes `fade(xf)` twice; `noise3D` (`L128-167`) allocates a `gradient` closure on every call.
     - `curlNoise2D` (called up to 5,000x/frame in `Emitter`!) calls `noise3D` 4x with 4x redundant arg checks, 4x `Map.get`, and 4x closure allocations.
     - `worley2D` (`L285-312`) allocates **25 `mulberry32` closures** and runs **25 `Math.sqrt`s** (could compare squared distances and run 1 `Math.sqrt` at the end!) per call.
     - `noise4D` allocates ~45 arrays/closures per call.
- **Concrete Fix**:
  1. In `math.ts:noise`: compute `const a = at(floor); const b = at(floor + 1);`, inline `mulberry32` step (zero closure), and hash `(seed, i)` directly via FNV-1a over ASCII digits without building a template string (producing the exact same 32-bit FNV-1a hash as `${seed}:${i}`).
  2. In `noise.ts`: store permutations in `Uint8Array(512)` with a 1-entry `lastSeed`/`lastPerm` cache before `Map.get`; hoist `grad2`/`grad3` to module-level scalar functions (zero closures!); compute `fade(xf)` once in `noise2D`; share `perm` and inline an internal `rawNoise3D(perm, x, y, z)` for `curlNoise2D` and `fbm`; in `worley2D`, inline `mulberry32` step and track `minDistSq` with 1 `Math.sqrt` at the end!
- **Affected Workloads**: `<Emitter>` / `<Particles>` with turbulence (`curlNoise2D`), procedural motion, `<Noise>`/`noise2D`/`noise3D`/`worley2D`/`noise4D`/`fbm`.
- **Determinism & Safety Notes**:
  - `math.ts:noise` (exact FNV-1a digit-by-digit), `Uint8Array(512)`, hoisted `grad2`/`grad3`, `lastPerm` cache, and `rawNoise3D` are **100% bit-identical**.
  - For `worley2D`: `Math.sqrt(minDistSq)` vs `Math.min(best, Math.sqrt(dx*dx + dy*dy))` is bit-identical because `Math.sqrt` is monotonically non-decreasing (preserving IEEE-754 rounding of the winning distance).

### TSX-16: `index.tsx` — Lazy `AnimatedValue` Clock Creation in `<Composition>`, `<Sequence>`, `<Loop>`, `<Freeze>`
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/index.tsx:339-345` (`mountComposition` eager `clock = createAnimatedValue(0)` + `clock.timing(...)`)
  - `tsx/index.tsx:501` (`Sequence` eager `holdClock(localClock(...))`), `tsx/index.tsx:585` (`Loop`), `tsx/index.tsx:617` (`SeamlessLoop`), `tsx/index.tsx:650-651` (`Freeze` eager `createAnimatedValue(0)` + `effect`), `tsx/transitions.tsx:595`, `tsx/camera.tsx:210`
- **Exact Mechanism**:
  Every `<Composition>` unconditionally allocates an NSH `AnimatedValue` and registers a running linear `clock.timing(...)` animation in NSH's native animator, and every `<Sequence>`/`<Loop>`/`<SeamlessLoop>`/`<TransitionSeries>`/`<Camera>` eagerly builds native `AnimatedNode` operator chains (`sub`/`mul`/`add`/`interpolate`/`mod`), even when the composition **NEVER calls `useAnimatedFrame()`** (true for all 7 benchmark scenes: `simple`, `kinetic`, `hold`, `blur16`, `4k`, `webgpu`, `three3d`)! `<Freeze>` even mounts an active `effect(() => animated.set(frame()))` on every frame.
- **Concrete Fix**:
  Replace the eager `animated?: AnimatedNode` value on `FrameInfo` with a lazy getter (or `getAnimated?: () => AnimatedNode` backing a memoized getter property `get animated()`) so `createAnimatedValue` + `clock.timing(...)` + derived `sub`/`mul`/`add`/`interpolate`/`mod` nodes + `Freeze`'s `effect` are ONLY created if `useAnimatedFrame()` (or `timeline.animated()`, `Effects` animated uniform, etc.) actually reads `FrameContext().animated`.
- **Affected Workloads**: **All 7 benchmark scenes** and every composition not using NSH native `AnimatedNode` clocks (especially deep `<Sequence>`/`<TransitionSeries>`/`<Freeze>` trees like `hold.tsx`).
- **Determinism & Safety Notes**: Check whether `clock.timing` needs to start at composition mount time (`t = 0` on the pinned clock): if a child inside a later `<Sequence from={30}>` first reads `useAnimatedFrame()` at frame 30, lazily starting `clock.timing(duration, ...)` at frame 30 would start from `0` instead of `30`! Fix: when lazily instantiating the root clock at current `rootFrame.frame()`, start `createAnimatedValue(now)` and run `clock.timing(durationInFrames, { duration: ((durationInFrames - now) / fps) * 1000, easing: NshEasing.linear })` (or check if `now === 0` at mount, which covers >99% of cases, and compute exact remaining duration otherwise).

---

## TIER B — Significant Component & Secondary Hot-Path Wins

### TSX-17: `captions.tsx`, `text.tsx`, `text-animator.tsx`, `motion-text.tsx` — Memoize Per-Word/Per-Glyph Reactive Computations
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `tsx/captions.tsx:286-494` (`wordFrame`, `accentAlpha`, `boxed`, `renderWord`, `shownIndex`)
  - `tsx/text.tsx:398-406` (`AnimatedText`), `tsx/text.tsx:697-708` (`Scramble`), `tsx/text.tsx:1179` (`TextPath`)
  - `tsx/text-animator.tsx:117-133` (`rangeSelector`, `wigglySelector`), `tsx/text-animator.tsx:214-241` (`TextAnimator`)
  - `tsx/motion-text.tsx:358-420` (`MotionText` `look`, `text`, `pose`)
- **Exact Mechanism**:
  1. `captions.tsx`: `wordFrame` calls `captionWordAt` + `accentAlpha` (which calls `captionWordAt` a 2nd time!), `boxed` calls `accentAlpha` a 3rd time, `renderWord` calls `wordFrame` 4-5x per word per frame; `resting()`/`activeWord()` re-spread full `TextStyle` objects per word/frame; `shownIndex()` runs binary search 4x/frame.
  2. `text.tsx`: `AnimatedText` allocates 5+ style/transform objects per char/word per frame; `Scramble` allocates template string + `mulberry32` closure per char per frame; `TextPath` rebuilds full `TextStyle` + `rotate(...)` string per char when only `opacity` changes.
  3. `text-animator.tsx`: `rangeSelector` re-evaluates reactive `start()`/`end()`/`smoothness()` N times (once per char instead of once per frame); `wigglySelector` allocates `${seed}:${index}` per char/frame; `TextAnimator` calls `inked()` 2x + `painted()` + `placedStyle()` per char/frame.
  4. `motion-text.tsx`: `look()` (runs `resolveFont` + regex `fontVariantOf`) and `text()` are unmemoized functions called ~10x/frame; `pose()` is called 2x per piece when `outline !== null` with 6+ object allocs per piece.
- **Concrete Fix**:
  Wrap `shownIndex`, per-word `wordFrame`, `inked`, `look`, `text`, and per-piece `pose` in `computed()`s; hoist base `TextStyle` and `rangeSelector` frame-level reads out of per-character loops; inline integer-hashed `mulberry32` in `Scramble` and `wigglySelector`.
- **Affected Workloads**: `<Captions>`, `<AnimatedText>`, `<Scramble>`, `<TextPath>`, `<TextAnimator>`, `<MotionText>`.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-18: `code.tsx` & `tex.tsx` — Stop Full `<Text>` Tree Remounting Per Frame & Precompute `TexMorph` Matching
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `tsx/code.tsx:804-839` (`CodeMorph`), `tsx/code.tsx:850-879` (`CodeTyping`), `tsx/code.tsx:965-991` (`Terminal`), `tsx/code.tsx:1091-1114` (`TerminalReplay`)
  - `tsx/tex.tsx:314-354` (`TexMorph` `between`)
- **Exact Mechanism**:
  1. `TerminalReplay`, `CodeTyping`, `CodeMorph`, and `Terminal` return reactive closures that tear down and **re-mount the entire `<Text>` span tree on every frame** — even `TerminalReplay` when `screenAt(time)` returns the **exact same `CastScreen` object reference** (most frames of a terminal recording!).
  2. `TexMorph` (`tex.tsx:314-354`) rebuilds two `Map`s and `${char}\0${count}` strings inside `between()` on every frame instead of matching `from` and `to` glyphs once per transition.
- **Concrete Fix**:
  1. Memoize the active `screen` / visible char count in a `computed` with reference/value equality so `TerminalReplay`, `CodeTyping`, and `Terminal` ONLY re-render when the visible text/screen actually changes (not on every unchanged frame).
  2. Precompute `TexMorph`'s matched glyph pairs once per `(from, to)` transition outside the per-frame interpolation function.
- **Affected Workloads**: `<TerminalReplay>`, `<CodeTyping>`, `<CodeMorph>`, `<Terminal>`, `<TexMorph>`.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-19: `three.tsx` (Secondary Hotspots) — `Text3D` `useKit` Keying, `LensFlare3D` 14x Projection, `pointOnPath3`, & Vertex Array Allocations
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `tsx/three.tsx:3956, 3972` (`Text3D` `shape`/`glyphs` calling `useKit` inside `reactive()`), `tsx/three.tsx:3827-3865` (`LensFlare3D`), `tsx/three.tsx:4490-4495` (`pointOnPath3`), `tsx/three.tsx:3253-3269, 3715, 3783` (`CustomMesh3D`, `Points3D`, `Line3D`)
- **Exact Mechanism**:
  1. `Text3D`: `useKit("three-text", args, null)` runs `JSON.stringify(["three-text", args])` inside `reactive()` whenever any reactive prop in `Text3D` triggers (including animated `letter` or `pathOffset`).
  2. `LensFlare3D`: Calls `place()` **twice** per ghost (7 ghosts = **14x `projectToScreen` + `inPicture`** per frame instead of 1 shared projection!).
  3. `pointOnPath3`: Rebuilds `pathFrames(component, path, false)` (O(N) cross products & normalizations) on every frame for the same `path` array.
  4. `CustomMesh3D`, `Points3D`, `Line3D`: Allocate large intermediate arrays via `.map(check)` / `.flatMap(vec3)` right before `JSON.stringify`, instead of direct numeric string assembly (as `instancesJsonString` already does at `L1328`).
- **Concrete Fix**:
  Separate `Text3D` static outline lookup (`text`/`font`/`size`) from animated per-glyph transforms; wrap `place()` in a single `computed` in `LensFlare3D`; `WeakMap`-cache `pathFrames` by `path` array reference (validating length/immutability); format vertex/point/line arrays directly into JSON strings.
- **Affected Workloads**: `<Text3D>`, `<LensFlare3D>`, `pointOnPath3`, `<CustomMesh3D>`, `<Points3D>`, `<Line3D>`.
- **Determinism & Safety Notes**: 100% bit-identical (for `pointOnPath3` WeakMap, only cache if `path` isn't mutated in-place, or key by array + cheap length/endpoints check).

### TSX-20: `keyframes.ts` & `camera.tsx` — Pre-Parse Style Keyframes & Memoize Camera State
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `tsx/keyframes.ts:93-119` (`interpolateKeyframes`, `interpolateStyle`)
  - `tsx/camera.tsx:88-96` (`KenBurns`), `tsx/camera.tsx:190-200` (`Camera`)
- **Exact Mechanism**:
  1. `keyframes.ts`: Every frame linearly scans keyframes, allocates `[from.at, to.at]`, `span`, `[a, b]`; `interpolateStyle` re-executes `STYLE_VALUE` regex `.exec()` on already-validated keyframe strings every frame; array keyframes call `interpolate()` per element (re-running validation + easing N times).
  2. `camera.tsx`: `KenBurns` calls `state()` **4x/frame** (`x`, `y`, `zoom`, `rotation`); `Camera` does not wrap its resolved state in a `computed` shared across multiple `<CameraLayer>` children.
- **Concrete Fix**:
  1. Cache parsed style-value `{ number, unit }` pairs per keyframe array in a `WeakMap` (or small Map); interpolate directly on the active segment without allocating `[from.at, to.at]`/`[a, b]` arrays, computing segment progress once for array keyframes.
  2. Wrap `state` in a `computed` in both `KenBurns` and `Camera`.
- **Affected Workloads**: `interpolateKeyframes`, `interpolateStyle`, `<KenBurns>`, `<Camera>`/`<CameraLayer>`.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-21: `geo.tsx`, `audio-data.tsx`, `video.tsx`, `rig.tsx`, `rope.ts`, `beam.tsx` — Targeted Per-Frame Allocations
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `tsx/geo.tsx:1138-1200` (`paintGlobe` per-frame `mix()`/`withAlpha()`/radial gradients), `tsx/geo.tsx:2835-2870` (`Sankey` rebuilding ribbon paths per frame), `tsx/geo.tsx:2179` (`JSON.stringify(labels)` cache key)
  - `tsx/audio-data.tsx:56-70, 554-564` (`releasedBands`, `drawSpectrum`, `drawMeter`)
  - `tsx/video.tsx:256-260` (`escapeSource(src)`)
  - `tsx/rig.tsx:59-99` (`hose`, `Limb`)
  - `tsx/rope.ts:75-96` (`catenary`, `ropePath`)
  - `tsx/beam.tsx:29-48` (`Beam` `level()` called 2x/frame)
- **Exact Mechanism**:
  1. `geo.tsx`: `paintGlobe` recomputes `withAlpha`/`mix` color strings (regex parsing!) on every frame; `Sankey` walks all 64 ribbon points with `cx.lineTo` per link per frame instead of caching `Path2D` per ribbon.
  2. `audio-data.tsx`: `releasedBands` calls `data.at(frame - ago)` ~15x/frame, each doing `.slice().map()` (**30 array + 15 object allocations/frame**); `drawSpectrum`/`drawMeter` call `interpolateColors` inside the bar draw loop every frame even for fixed bar indices.
  3. `video.tsx:256-260`: `escapeSource(src)` runs `encodeURIComponent` + 2 regex `.replace()` calls every frame for static `src`.
  4. `rig.tsx:59-99`: `Limb` calls `shape()` once at mount solely for validation (throwing away the whole 25-circle+24-quad SVG string!), then `Path` evaluates `shape()` **twice per frame** (see TSX-11) and parses 49 SVG subpaths through `parsePath` every frame!
  5. `rope.ts:75-96`: `catenary` allocates 3 arrays per segment (`delta`, `point`, `.map`) + calls `hang()` binary search every frame even when endpoints & length are static and only `swing.time` changes.
  6. `beam.tsx:29-40`: `level()` calls `random(\`beam:${seed}:${frame()}\`)` twice per frame (once per `glow()` layer) instead of sharing one `computed`.
- **Concrete Fix**:
  Cache `paintGlobe` color stops; build `Sankey` ribbon `Path2D`s once at mount; add raw band-read helper in `audio-data.tsx` avoiding `.slice().map()` + precompute bar colors; hoist `escapeSource` when `typeof props.src === "string"`; validate `Limb` props without calling `hose()` and emit `PathData` directly; cache `hang()` in `catenary` and use scalar math per segment; wrap `level` in `computed` in `Beam`.
- **Affected Workloads**: `<Globe>`, `<Sankey>`, `<AudioSpectrum>`/`<AudioMeter>`/`releasedBands`, `<Video>`, `<Limb>`, `catenary`, `<Beam>`.
- **Determinism & Safety Notes**: 100% bit-identical.

---

## TIER C — Startup / Bundle Overhead & Benchmark Hygiene Notes

### TSX-22: Eager Top-Level Computation in Imported Modules & Bundler Fallback Paths
- **Impact Tier**: **C** (Startup latency, especially when `tailored_index` falls back to full `index.tsx` or when large modules are imported for one helper)
- **Files & Exact Lines**:
  - Verified bundler: `crates/supermotion/src/bundle.rs:214, 974-1007` (`tailored_index` already strips unreferenced `tsx/index.tsx` re-exports for clean named ESM imports, **BUT** falls back to the ENTIRE `tsx/index.tsx` on `import * as ...`, unknown symbols, external packages, CJS `require`, or JSX apostrophe lexer bailouts — `bundle.rs:1530-1585`!)
  - `tsx/graphemes.ts:5-11` (eager massive Unicode `\p{Extended_Pictographic}` / `Regional_Indicator` regex `CLUSTER` compiled at module load even for pure-ASCII text!)
  - `tsx/effects.tsx` (eager `ASCII_GLYPHS` table + 13 fill shader strings + `CLIP_RING`/`CLIP_RINGS` compiled at load)
  - `tsx/transitions.tsx` (eager `stackedProgram` regex processing on `MATTE_WIPE` at load)
  - `tsx/glossy.tsx` (eager 16 KB `JELLY_SKSL` template assembly at load)
  - `tsx/blocks.tsx` (eager `GALOIS` 512+256 QR tables built at load even if `QrCode` is unused)
  - `tsx/noise.ts` (eager `GRADIENTS_4D` table built at load)
  - `tsx/three.tsx:3816-3825` (eager `FLARE_GLOW`/`FLARE_GHOSTS` arrays built at load)
  - `tsx/geo.tsx:621-627` (eager `MICROSTATE_BY_CODE`, `countryCodes`, `CODE_SET` built at load even if only `FlowChart`/`Sankey` is used!)
- **Concrete Fix**:
  1. Lazily initialize heavy tables/shaders (`GALOIS`, `GRADIENTS_4D`, `ASCII_GLYPHS`, `JELLY_SKSL`, `MATTE_WIPE` stacked program, `FLARE_GHOSTS`, `countryCodes`/`CODE_SET` helpers) inside first-use getters.
  2. In `tsx/graphemes.ts`, add an ASCII fast-path (`!/[^\x20-\x7e]/.test(text)` or charCode loop `< 128`) before compiling/running the heavy Unicode `CLUSTER` regex — speeds up both startup AND every `splitGraphemes` call on ASCII text!
- **Affected Workloads**: Startup/cold-render time for every composition (dramatically higher impact when `tailored_index` falls back to full `index.tsx`, or when importing a single symbol from `effects.tsx`/`blocks.tsx`/`geo.tsx`/`glossy.tsx`/`three.tsx`).
- **Determinism & Safety Notes**: 100% bit-identical (note: ASCII fast-path in `graphemes.ts` must handle `\r\n` as a single grapheme cluster — so restrict ASCII fast-path to `code >= 0x20 && code <= 0x7e` or handle `\r\n` explicitly!).

### TSX-23: Redundant Per-Frame Recomputation Inside Benchmark Scenes (Diagnostic Note — Do Not Alter Bench Semantics)
- **Impact Tier**: **C** (Informational / explains WHY **TSX-04**, **TSX-05**, **TSX-06**, **TSX-01..03** matter so much on the existing benches)
- **Files & Exact Lines**:
  - `bench/scenes/simple.tsx`: calls `badgeEnter()` 2x, `titleEnter()` 3x, `subEnter()` 2x, `angle()` 2x, `drift()` 3x per frame inside reactive `style` functions.
  - `bench/scenes/kinetic.tsx`: calls `enter()` 3x/word + 2x/card (**58 `spring()`/frame**) and `accent()` 2x/card (**46 `interpolateColors(..., "oklab")`/frame**).
  - `bench/scenes/4k.tsx`: calls `enter()` 2x/panel and `glowColor()` 2x/panel (**8 identical `interpolateColors(..., "oklch")`/frame**).
  - `bench/scenes/webgpu.tsx:114`: allocates `new Float32Array([now / fps, ...])` every frame inside `effect` instead of reusing a single 4-element `Float32Array` buffer.
- **Concrete Fix**:
  Keep benchmark scenes unchanged for apples-to-apples comparisons; instead, **runtime-side caching/fast-paths in `math.ts` (TSX-05) and `color.ts` (TSX-04)** directly accelerate this exact idiomatic user authoring pattern (calling `const enter = () => spring(...)` multiple times in a JSX `style` object) across ALL user compositions automatically! (A tiny 4-entry per-frame/last-args result cache inside `spring()` and `interpolateColors()` immediately turns `kinetic.tsx`'s 58→26 `spring()` calls and 46→26 `interpolateColors()` calls, and `4k.tsx`'s 8→1 `oklch` conversions, with 100% bit-identical output!)
- **Affected Workloads**: `simple.tsx`, `kinetic.tsx`, `4k.tsx`, `webgpu.tsx`, and real-world user TSX compositions written in the same idiomatic style.
- **Determinism & Safety Notes**: A tiny bounded last-call memo (comparing primitive args + `config`/`inputRange`/`colors` ref or key) in `spring()` and `interpolateColors()` is pure, stateless-equivalent, and **100% bit-identical** (zero floating-point change).

---

## Recommended Implementation Order (Maximum ROI First)
1. **TSX-05** (`math.ts` `spring` + `interpolate` + `noise` + last-call memo) + **TSX-04** (`color.ts` + `color-parse.ts` cache & scalar path + last-call memo) — immediately hits `simple`, `kinetic`, `hold`, `4k`, `webgpu`, and nearly every user scene.
2. **TSX-01 + TSX-02 + TSX-03** (`three.tsx` strip null material/scene fields, memoize static header, fix motionBlur frame-0 bypass, remove Proxy traps) — massive win on `three3d.tsx` and all 3D renders.
3. **TSX-06** (`layer.tsx` `onLayout` guard, single-copy styles, cached inner style, zero-wrapper CSS filter builder) — massive 16x/frame win on `blur16.tsx`.
4. **TSX-07** (`lottie.tsx` restore dead `affine` fast path) + **TSX-16** (`index.tsx` lazy `AnimatedValue` clocks) — eliminates wasted native/IPC work across all compositions.
5. **TSX-08** (Studio `OverlayFrame.look` bug + `SYNC_PLAYBACK` fast path) — major interactive Studio smoothness win.
6. **TSX-09 .. TSX-15** (`runtime-shader`, `effects`, `shapes`/`path`/`stroke`, `transitions`/`animate`, `morph`, `charts`, `noise`) — deep subsystem speedups.
7. **TSX-17 .. TSX-22** (secondary components + lazy module init).