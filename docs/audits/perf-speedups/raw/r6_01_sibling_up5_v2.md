# Round 6 — Sibling Opus `up5` v2 + Live Delta Audit (`UP5V2-*`)

**Scope Audited (Pure Read-Only — Zero Builds/Tests/Edits):**
- Strict **v1 -> v2 -> LIVE delta** across all 7 lanes (`sibling_up5/*.diff` -> `sibling_up5_v2/*.diff` -> live `.claude/worktrees/fix-*` + `int`), now at **39/42 snaps** (+ active live WIP on `fix-output` #7 and `fix-physics` #15; `int` still clean at `9a40875c`).
- Zero duplication of `UP5-S1..S6`, `UP5-A1..A8`, `UP5-B1..B5` from `r5_01_sibling_up5.md`.

---

## 1. Verdict on Every Predicted Trap from `r5_01` Part 3

| Trap # | Item | Status | Verdict |
|---|---|---|---|
| **#1** (`fix-physics.json` #15) | More segments make cloth/jelly weaker (`soft.rs` LIVE) | **LIVE WIP** | **AVOIDED (SAFE O(1) DESIGN!)** — Scaled `SpringCoefficients` analytically via `firmer(along, finer)` (`soft.rs:34-36, 265-271`). Confirmed in `rapier3d-0.36.1/src/dynamics/soft_body/soft_body_builder/soft_body_build.rs:120-143`: `SoftBodyBuilder::cuboid` already auto-generated the exact same deduplicated cell edges, and `SoftBodyEdge.softness` is stored inline. **Zero extra substeps, zero extra springs, zero per-substep cost.** *(Only cleanup needed: remove live debug env vars `PGS`/`SUB` + `probe_tests.rs` — see `UP5V2-B2`.)* |
| **#2** (`fix-fx.json` #4) | Dissolve loses outgoing scene in `opacity`/`filter`/`blend`/`mask` parents (`661ef7a2` SNAPPED) | **LANDED** | **HIT HARD (WORSE THAN PREDICTED -> `UP5V2-S1` + `UP5V2-A1`)** — Did NOT switch to `sample_from`. Added `fn sm_outgoing(uv)` wrapper + `transition_group()` (`O(D×N)` scan on EVERY `SaveLayer*` in EVERY composition!) + `draw_apart()` (**DOUBLE full-viewport offscreen surfaces** + bypasses `bounded()`/`cached_layer()`). |
| **#3** (`fix-output.json` #42 & #5) | `check` doesn't see `LayeredText` (`3ee02fe9` SNAPPED) + `position` (`4a60d56c` SNAPPED) | **LANDED** | **HIT 100% (`UP5V2-A2`)** — `tsx/text.tsx:782` mounted `<Text style={{ ...textStyle(font), ...canvasPlacement(layout(), 0), color: "transparent" }}>{text}</Text>`! Triggers **2× HarfBuzz shaping**, defeats `R1-01 S1` (`typeset_afresh` skip), AND because it uses `color: "transparent"` instead of `opacity: 0`, `painter.rs::draw_text:1599` **does NOT skip painting** — it builds/paints invisible Skia `Paragraph`s every frame! (`4a60d56c` position fix itself is zero-cost.) |
| **#4** (`fix-output.json` #7) | `check` reports `TextAnimator` letters overlapping (`3ee02fe9 -> LIVE`) | **LIVE WIP** | **PARTIALLY HIT (`UP5V2-B1`, Tier B)** — Added `DisplayList.named: Vec<NamedNode>` (non-`Arc`, populated even on normal `render` across 11 TSX components!) and in `review.rs` runs `O(T×N)` `holders_of()` + clones `Vec<Holder>` (with `Arc<str>`) twice + `O(T²×H²)` string/prefix checks in `overlaps()`. Not Tier S (only `review.rs` runs hot checks, `DisplayList::hash()` untouched), easy to clean up. |
| **#5** (`fix-look.json` #35) | `motionBlur` + `equirect` accepted when static (`d41efc31` SNAPPED) | **LANDED** | **AVOIDED!** — `allEqual` static-subframe deduplication in `tsx/three.tsx:2538-2548` is **100% INTACT** (zero 16× slowdown!). Passes `"motionBlur":${JSON.stringify(mb)},` on the deduplicated scene so Rust validates it via `equirect.rs:30` / `blur.check()` (`render.rs:193`, `gpu/mod.rs:1818`). *(Tiny nit: `UP5V2-C1`.)* |
| **#6** (`fix-output.json` #45) | `init.rs` missing `"entry"` | Not yet landed | Zero performance impact expected. |

---

## 2. Strictly NEW Findings (`UP5V2-*`)

### Tier S — Severe Regression

#### `UP5V2-S1` (`fix-fx`, snap `661ef7a2`) — `draw_apart()` Allocates **DOUBLE Full-Viewport Offscreen Surfaces** (16.6–66 MB CPU / 2× GPU Targets), Bypasses `bounded()` & `cached_layer()`, and Scales `2×D` Under Nested Parents
- **Files:** `crates/nsh-render/src/painter.rs:954-988, 1446-1455`; `tsx/transitions.tsx:159-304, 410-411`
- **Problem:**
  1. `draw_apart()` (`painter.rs:966-986`) calls `save_layer(canvas, &paint, None)` (**unbounded** offscreen layer #1 — skipping `self.bounded()`!), THEN allocates a **SECOND** full-clip surface (`lane.surface(size)` via `gpu::surfaces::render_target` on GPU, or brand-new unpooled **8.3 MB @ 1080p / 33 MB @ 4K** `raster_n32_premul(size)` on CPU!), renders `content` into surface #2, takes `surface.image_snapshot()`, blits surface #2 into layer #1, and `canvas.restore()` composites layer #1 onto `canvas`!
  2. For `SaveLayerAlpha` and `SaveLayerBlend`, the outer `save_layer(canvas, &paint, None)` is **100% redundant**: `surface` ALREADY isolates `content`, so drawing `surface.image_snapshot()` directly onto `canvas` with `Some(&paint)` produces identical pixels in **1 surface instead of 2** (50% less VRAM, 50% less fill-rate, 50% less CPU RAM)!
  3. Under nested `opacity`/`filter`/`blend` parents (e.g. `<View style={{ opacity }}><View style={{ filter }}><Transition>`), `transition_group()` matches EVERY ancestor layer -> `2 × D` full-viewport offscreen surfaces allocated and composited per frame!
  4. Intercepting before `match item` (`painter.rs:834`) bypasses `cached_layer()`, `alpha_cached_layer()`, and `unwrap_redundant_normal_layer()` on any parent filter/opacity layer containing a transition.
  5. Because `transitions.tsx` still shares `OUTGOING` (`fn sm_outgoing(...)`) on BOTH leaving and entering clips (`UP5-A2`), **leaving-clip frames also satisfy `reads_outgoing()`**, triggering `draw_apart` even when `uniforms.leaving > 0.5` never samples the backdrop!
- **Concrete Fix:**
  - Drop outer `save_layer` + `restore` in `draw_apart()` for `SaveLayerAlpha` and `SaveLayerBlend` (apply `&paint` directly on `canvas.draw_image(..., Some(&paint))`).
  - Pool the CPU scratch `Surface` on `Painter` (or `lane.shared_texture` on GPU) instead of allocating a fresh 8.3–33 MB raster buffer per call.
  - Split leaving-clip WGSL (`GPU2-S6` / `UP5-A2`) so leaving clips omit `sm_outgoing` -> cuts `draw_apart` invocations + backdrop snapshots in half!
  - Better long-term: switch built-in transitions to `sample_from` (`ShaderItem.from`), eliminating `draw_apart` entirely for built-in transitions.
- **Determinism:** 100% bit-identical (`draw_image` with `alpha`/`blend` paint is mathematically identical to `save_layer` + `draw_image(None)` + `restore` on an isolated transparent surface).

---

### Tier A — High-Impact Regressions

#### `UP5V2-A1` (`fix-fx`, snap `661ef7a2`) — `transition_group()` Runs an `O(D×N)` Display-List Scan + WGSL Substring Search on **EVERY** `SaveLayer*` in **EVERY** Composition (Even With Zero Transitions!)
- **File:** `crates/nsh-render/src/painter.rs:834-838, 1448, 2506-2535`
- **Problem:**
  - `draw_items()` (`line 834`) calls `transition_group(item, after)` on **every** `SaveLayerAlpha { alpha < 1.0 }`, `SaveLayerFilter`, and `SaveLayerBlend` in **every frame of every composition** — even compositions with zero shaders or transitions!
  - `transition_group()` linearly walks `after` to the matching `Restore`, turning nested opacity/filter/blend trees (e.g. staggered cards, Lottie layers, text animators) into **`O(D × N)` (worst-case `O(N²)`)** scans per frame.
  - On any `ShaderBackdrop` encountered (including non-transition `Fx.blur`/`Fx.lut`), `reads_outgoing()` runs `item.shader.source().contains("fn sm_outgoing(")` (full WGSL string search!) at every nesting level AND again in `push_backdrop()` (`line 1448`).
- **Concrete Fix:**
  - Precompute a single `has_outgoing_transition: bool` flag once when building `DisplayList` (or once at the top of `draw_list` in O(N) — checking a `bool` field on `ShaderItem` instead of `.contains("fn sm_outgoing(")`). When `false` (99.9% of frames), `draw_items` skips `transition_group()` in **1 branch (0 ns)**!
- **Determinism:** 100% bit-identical.

#### `UP5V2-A2` (`fix-output`, snap `3ee02fe9`) — `LayeredText` Hidden `<Text color="transparent">` Triggers **2× HarfBuzz Shaping**, Defeats `typeset_afresh` Skip (`R1-01 S1`), and Still Paints Invisible Skia `Paragraph`s Every Frame!
- **Files:** `tsx/text.tsx:782`; `crates/nsh-render/src/painter.rs:1597-1632`; `crates/supermotion/src/driver.rs:818, 902`
- **Problem:**
  1. `LayeredText` mounts `<Text style={{ ...textStyle(font), ...canvasPlacement(layout(), 0), color: "transparent" }}>{text}</Text>` alongside `<Canvas>` (which already shaped the text via `kit/text.rs` `geometry(font, text, "char", {})`).
  2. That sibling `<Text>` runs full HarfBuzz + Taffy/Skia text shaping a **2nd time** and forces `Driver::typeset_afresh()` (`driver.rs:902`) on compositions whose only text is `<LayeredText>` (defeating `R1-01 S1`).
  3. **Crucial painter miss:** `painter.rs::draw_text` (`line 1599`) ONLY early-returns on `opacity <= 0.0` — NOT on `color.a == 0`! Because `LayeredText` uses `color: "transparent"` (`opacity: 1.0`, so `review.rs` sees it), **every `<LayeredText>` on every frame still executes `ParagraphSpec::from_attributed`, `self.paragraph()`, `paint_text()`, and `paragraph.paint()`**, rasterizing invisible glyphs on CPU & GPU!
- **Concrete Fix:**
  - **Immediate (zero-risk, 100% bit-identical):** In `painter.rs::draw_text`, early-return BEFORE `self.paragraph()` when `item.fill.is_none() && item.outline.is_none()` and every run has `color.a == 0`, no background color, and no visible decoration (keeping `DisplayItem::Text` intact for `review.rs`!).
  - **Follow-up (for `R1-01 S1`):** Emit a lightweight review-only text box (or skip `nsh-core` shaping on transparent-only `<Text>`) so `LayeredText` avoids the 2nd HarfBuzz pass and doesn't trigger `typeset_afresh`.
- **Determinism:** 100% bit-identical (alpha=0 premultiplied text is a strict no-op under `SrcOver`).

---

### Tier B — Medium Regressions & Live Cleanup

#### `UP5V2-B1` (`fix-output` LIVE, `3ee02fe9 -> LIVE`) — `DisplayList.named: Vec<NamedNode>` Allocates on Normal Renders + `review.rs` `holders_of()`/`overlaps()` Does `O(T×N)` + `O(T²×H²)` String Checks
- **Files:** `crates/nsh-scene/src/display.rs:648-663, 718-724`; `crates/nsh-scene/src/tree.rs:138, 939-943, 1426-1428`; `crates/supermotion/src/review.rs:1116-1309, 1841-1863`; `tsx/{text,text-animator,motion-text,code,glossy,morph,transitions}.tsx`
- **Problem:**
  1. `DisplayList.named` is a plain `Vec<NamedNode>` (unlike `items: Arc<Vec<DisplayItem>>`) populated on **every frame of normal `render`** whenever any of 11 TSX components (`AnimatedText`, `Typewriter`, `HighlightText`, `TextBox`, `UnderlineText`, `RollingText`, `TextPath`, `MotionText`, `CueLine`, `TextAnimator`, `Code`, `BlurRevealText`, `TextMorph`, `transitionSeries` `<Window>`) are mounted — allocating a `Vec` per frame and making any `DisplayList::clone()` heap-clone `named` + `Arc<str>`s. *(Good: `DisplayList::hash()` ignores `named`, so determinism is preserved.)*
  2. In `review.rs`, `holders_of()` (`line 1841`) scans all `list.named()` linearly for every `DisplayItem::Text` (`O(T × N)`), allocating `Vec<Holder>` with `Arc<str>` clones per `TextPlace`, cloning it again into `Visible.holders` (`line 1181`), and executing `O(T² × H²)` `self.name == other.name` + `starts_with("supermotion:scene:")` inside `overlaps()` (`line 1307`).
- **Concrete Fix:**
  - Store `named: Option<Arc<[NamedNode]>>` (or gate populating `named` behind a `Scene::record_names: bool` enabled only in `review.rs`!).
  - Maintain an active-holder stack inside `review::placed()` (O(1) per text item) and replace `Holder.name: Arc<str>` with a `Copy` `enum Group { OneText(u32), Scene(u32) }` (zero string comparisons or `Arc<str>` clones inside `overlaps()`).

#### `UP5V2-B2` (`fix-physics` LIVE, `23a37d93 -> cca3c801 -> LIVE`) — Live Debug Code Still Present (`PGS`/`SUB` Env Vars + `probe_tests.rs` `catch_unwind`) + Minor `soft.rs` Setup Waste
- **Files:** `crates/supermotion/src/bake/physics/soft.rs:265-278`; `crates/supermotion/src/bake/physics.rs:22-23`; untracked `probe_tests.rs`
- **Status Update vs `r5_01`:**
  - **FIXED in `23a37d93`/`cca3c801`:** Temporary `if false &&` on `sim.rs:153` is GONE, duplicate `multibody.damping_mut().fill(0.0)` in `arm.rs:146` is GONE, `stand_in.rs` is clean (33 lines, no `follow()`/`env()`). `UP5-A5` (unconditional `stand_in` whenever `!self.scene.soft.is_empty()`) and `UP5-B1` (`O(L²)` `arm::launch` loop) remain.
  - **STILL PRESENT in LIVE `fix-physics` (MUST DELETE before snap/merge):**
    - `soft.rs:277-278`: `std::env::var("PGS")` and `std::env::var("SUB")` experimental solver overrides.
    - `physics.rs:22-23` + untracked `probe_tests.rs` (adds a 4th `catch_unwind` — violates Guardrail #10 cleanup).
  - **Tier C setup nit (`soft.rs:265-271`):** Hoist `let inv_turn = grid.turn.inverse();` outside the per-edge `.map()`, and for uniform grids (`Rope`, `Balloon`, square `Cloth`, cube `Jelly`), set `SoftBodyMaterial.edge_softness` directly instead of building up to 60k `builder.edge_softness` tuples + `cell_edges` `HashSet`.

---

### Tier C — Minor Delta Observations

- **`UP5V2-C1` (`fix-look`, snap `d41efc31`):** `tsx/three.tsx:2530` (`const blurred = (): string => buildScene(\`"motionBlur":${JSON.stringify(mb)},\`);`) calls `JSON.stringify(mb)` `1 + samples` (17×) per frame instead of hoisting `const mbField = ...` once outside the closure. Fold into `TSX-01`.
- **`UP5V2-C2` (`fix-fx`, snap `06cef0da` v2 tweak):** `at_device_scale()` (`painter.rs:2125`) now clones `item` BEFORE checking `if !zoom.is_finite() || width == 0 || height == 0`, and `Place.zoom` changed from `f32` -> `(f32, f32)` (anisotropic scale — same `FromPicture` cache bust `UP5-A1`).
- **`fix-look` (`2a407871`):** Final transparent DoF snap is unchanged from live `fix-look` audited in `r5_01` — `UP5-S1`, `UP5-S2`, `UP5-A3` all remain open at full severity.
- **`fix-output` (`436bd927`, `84f44e60`):** `436bd927` adds `silence_until(duration_s)` to `encode_audio`; no new costs beyond `UP5-S3` (duplicate `apad` + `aresample=192000`) & `UP5-A6` (`span_loudness` double `audio_inputs`/mix).
- **`fix-blur` (`71074129`, `8092db4b`):** `wholeNumber()` applied to 7 integer-validation sites in `tsx/three.tsx` (hits O(1) `Number.isInteger` on whole frames; `UP5-B5` applies on subframes); `8092db4b` (`model_panorama`) is a 1-branch O(1) check.
- **`fix-nest` (7/7 DONE) & `fix-path` (7/7 DONE):** Zero new hot-path delta in v2/live (`fix-nest` added error-path-only `schemaProblem` + `matteBranchOf` keys error + 1 doc line; `fix-path` changed 1 test assertion).

---

## 3. Required Updates & Guardrails for `perf_speedups_audit.md`

1. **Add `UP5V2-S1` & `UP5V2-A1` (Tier S/A) to Post-`up5` Triage & Amplify `GPU2-S6`:**
   - `GPU2-S6` (splitting leaving-clip WGSL in `tsx/transitions.tsx`) is now **even higher ROI**: omitting `sm_outgoing` from leaving clips cuts both backdrop snapshots AND `draw_apart()` double-surface passes in half!
   - Guardrail for `GPU2-S1` (`Gpu::render_chain`): must respect `self.page` / `draw_apart` isolation when chaining backdrop shaders inside `SaveLayer*` parents.
2. **Add `UP5V2-A2` Guardrail to `R1-01 S1` (`typeset_afresh`) & `painter.rs::draw_text`:**
   - `R1-01 S1` cannot assume `<LayeredText>` scenes have zero `<Text>` nodes (until `LayeredText`'s hidden `<Text>` is replaced or excluded); add transparent-only early-return in `painter.rs::draw_text` immediately.
3. **Add `UP5V2-B1` to `R2-01` (`review::check`):**
   - Gate `DisplayList.named` to `check`-only (or `Option<Arc<[NamedNode]>>`), track active holders on a stack in `placed()`, and use a `Copy` `Group` enum in `review.rs`.
4. **Update `TSX-01` (`three.tsx` motionBlur):**
   - Preserve `allEqual` dedup AND the `"motionBlur"` JSON field (required for `d41efc31`'s `a_360_scene_refuses_motion_blur_on_a_frame_where_nothing_moves` test), while hoisting `JSON.stringify(mb)` outside the subframe loop (`UP5V2-C1`).
5. **Reinforce `Guardrail #10` (`panic = "abort"` forbidden) & Pre-Merge Hygiene:**
   - Verify `fix-physics` deletes `probe_tests.rs` (4th `catch_unwind`), `physics.rs:22-23`, and `soft.rs:277-278` (`PGS`/`SUB` env vars) before merge.
6. **3-Way Merge Overlap Notice (`tsx/transitions.tsx`):**
   - `fix-fx` (`OUTGOING` / `sm_outgoing`), `fix-nest` (`visibleFrom` in `Window`), AND live `fix-output` (`seriesCount` + `nativeID="supermotion:scene:..."` in `Window`) all edit `tsx/transitions.tsx` (lines 566–660) — also overlapping `TSX-07` (`nonAffine`).