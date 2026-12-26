# Round 5 Audit: QuickJS (`nsh-js`/`nsh-engine`/`nsh-core`) FFI, Reactivity Graph & Mount-Batch Minimization

Workspace audited (strictly read-only): `/Users/hmziq/nsh/motion/.claude/worktrees/speed`
Installed upstream crates audited (read-only, zero upstream edits proposed):
- `nsh-core-0.11.0`, `nsh-engine-0.11.0`, `nsh-js-0.11.0`, `nsh-bundler-0.11.0`
- `quickjs-jit-sys-0.15.3` (`quickjs/quickjs.c`)
  (under `/Users/hmziq/.local/share/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`)

**Non-duplication verified** against `perf_speedups_audit.md` and `scratch/r1_12_tsx_runtime.md` (plus `r1_01_pipeline_driver.md` / `r1_02_resolvers_kit.md`). Already-cataloged items (`TSX-01..23`, `R1-01 S1/A3`, `R1-02 OPT-11`, `layer.tsx:1248` unguarded `onLayout`, `index.tsx` lazy `AnimatedValue` clocks) are excluded; only genuinely new engine-level mechanisms, new `driver.rs` / `kit/*` fixes, and new `tsx/` findings are listed below.

---

## Executive Summary — Top Tier S & A Wins (Ordered by ROI)

| ID | Tier | Dimension | Target File(s) | Engine Mechanism Proven | Impact |
|---|---|---|---|---|---|
| **R5-01** | **S** | 1 (Bridge/Sandbox) | `crates/supermotion/src/driver.rs:503-519` | `EngineConfig::new` defaults to `Limits::default()` → `clock_gettime(CLOCK_THREAD_CPUTIME_ID)` Mach trap on **every** `Host::guarded` entry (5–10×/frame) AND every 10,000 QuickJS ops (`JS_INTERRUPT_COUNTER_INIT`), plus 256 MB OOM cap | Eliminates 100% of CPU-time syscalls & 256 MB cap via `Limits::standalone()` (1-line fix) |
| **R5-02** | **S** | 1 (Bridge/Pump) | `crates/supermotion/src/driver.rs:810-816,930-984` | `Driver` already receives `next_due` from `flush_until_due` (`nsh-engine:4614-4621`) and drops it; calling `control.advance_clock` + `engine.pump()` runs **2 wasted `Driver::turn()`s** + 4 `Host::guarded`s per frame when `next_due > target` | Direct `self.clock.advance_to(target)` skips 1 full `pump()` (~40–60% fewer bridge turns on every frame & all 1,440 `blur16` subframes) |
| **R5-03** | **S** | 2 (Hidden Relayouts) | `tsx/morph.tsx:620-640`, `tsx/text.tsx:888-902,1038-1052,504-516`, `tsx/shapes.tsx:300-324`, `tsx/captions.tsx:497`, `tsx/blocks.tsx:860,1151`, `tsx/transitions.tsx:837-850` | Mutating `left`/`top`/`width`/`height`/`display` flips `needs_layout = true` (`nsh-core/src/core/style.rs:422-426`) → Taffy relayout → `WorkCounts::layouts++` → `Driver::typeset_afresh()` (`driver.rs:902-919`) triggers `fonts_changed()` **re-shaping EVERY `<Text>` in the scene + 2nd Taffy pass** | Converting to paint-only `translate`/`scaleX`/`clipPath`/`opacity` eliminates per-frame Taffy + scene-wide text re-shaping |
| **R5-04** | **S** | 4 (Style/MountBatch) | `tsx/animate.tsx:287-300`, `tsx/transitions.tsx:664-860`, `tsx/text.tsx:468-538,890-1193`, `tsx/text-animator.tsx:235-239`, `tsx/captions.tsx:476-508`, `tsx/camera.tsx:102-119` | `bind_prop_run` (`nsh-js/src/dom.rs:2989`) fast-paths `JS_IsStrictEqual(prev, next)` in O(1); fresh `{...}` objects re-enumerate all keys, re-parse static CSS (`boxShadow`, `transform`, `fontVariant`), and emit redundant `Op::SetStyle` | Returning cached `ViewStyle`/`TextStyle` object references in steady states (`HIDDEN`/`REST`/clamped) cuts style decoding & `Core::set_inline_style` by **~5–10×** |
| **R5-05** | **S** | 6 (`useKit` Marshaling) | `crates/supermotion/src/kit/{audio,bake,three}.rs`, `tsx/{audio-data.tsx,bake.ts,three.tsx}` | `nsh-js/src/host.rs:2164-2170` marshals `JsonValue::Array` via **1M element-by-element `array.set()` FFI calls**; `KitAnswers` (`kit/mod.rs:51`) deep-clones the entire `serde_json::Value` | Base64 binary strings decoded once via built-in Rust `Buffer.from(b64, "base64")` (`nsh-js/src/standard/mod.rs:133`) into `Uint8Array`/`Float32Array`: **1M → 1 FFI call**, **4–16× less JS heap** |
| **R5-06** | **S** | 3 (Reactive Cascades) | `tsx/three.tsx:2049-2065,2679-2723`, `tsx/runtime-shader.tsx:166-209` | Writing `signal.set()` inside `effect()` (`Kind::UserEffect`) forces a full 2nd `complete_updates` round (`nsh-core/src/reactive.rs:1203-1226`) + debug `JS_NewError` stack capture (`nsh-js/src/reactive.rs:230-245`); mounting N 3D children triggers N unbatched `revision.set()`s | Replace `signal + effect` with `computed` (runs in Round 1, 0 Round-2 flush, 0 `UserEffect`) + suppress initial mount `bump()` until after children register |
| **R5-07** | **A** | 2 (Unguarded `onLayout`) | `tsx/player.tsx:605`, `tsx/webgpu.tsx:191-196`, `tsx/native-studio-stage.tsx:133,270` | Unconditional `signal.set({ width, height })` creates fresh object every layout event; `nsh-js/src/reactive.rs` uses `Object.is` equality → triggers downstream reactive cascades (same class as `TSX-06`, 4 additional sites) | Guard with `prev.width === w && prev.height === h` before `.set()` |
| **R5-08** | **A** | 5 (QuickJS GC / Heap) | `tsx/bake.ts:56-79`, `tsx/audio-data.tsx:59-70,554-564`, `tsx/kit.ts:4`, `tsx/math.ts:191`, `tsx/noise.ts:62`, `tsx/code.tsx:304,1098`, `tsx/motion-text.tsx:116` | QuickJS triggers stop-the-world `JS_RunGC` whenever `malloc_size > 1.5 × live_heap` (`quickjs.c:1687-1699,2335`); `nsh-engine:5015-5055` ALSO forces wall-clock `JS_RunGC` every 5s when `nodes_changed_since_gc` is set & frames ≥100ms (`animating() == false`) | Eliminate per-frame `Array.from`/`.slice()` churn in `bake`/`audio-data`, hoist `useKit` out of reactive closures in `motion-text`/`code`, bound caches & avoid node recreate |
| **R5-09** | **A** | 6 (`useKit` Hot Calls) | `tsx/path-tools.tsx:25-54`, `tsx/kit.ts:13,19-21`, `crates/supermotion/src/kit/mod.rs:28-55,169-185` | `useKitLive("path-tool")` triggers full `JSON.stringify` → `HostCall` → async `HostReply` → extra `settle()` round every frame AND is absent from `SHARED_CALLS`; `KitAnswers` formats full JSON key + SipHash + deep `.clone()` | Add `path-tool` to `SHARED_CALLS`, store `Arc<JsonValue>` (zero-copy `KitAnswers` hits) + `FxHashMap`, batch `useKit` promise settlements, hoist `motion-text`/`code` `useKit` calls |

---

## Dimension 1: Exact Cost of `nsh-core` / `nsh-engine` / `nsh-js` Bridge Calls

### Exact Engine Mechanics Verified

1. **Per-frame bridge sequence in `crates/supermotion/src/driver.rs:810-819` (`Driver::step_at` — executed 16×/frame in `blur16` via `render.rs:2822`):**
   - `advance_to(position)` (`driver.rs:930-945`) → `control.advance_clock` + `engine.pump()` (**pump #1**).
   - `host.send(FRAME_EVENT, ...)` (`driver.rs:813`) + `control.frame()` (`driver.rs:814`) + `settle_ready()` (`driver.rs:815` → `control.flush_until_due` + `engine.pump()`, **pump #2**).
   - `typeset_afresh()` (`driver.rs:817,902-928`) → `work_counts()` (`control.work_counts` + `engine.pump()`, **pump #3**). If `before.layouts != self.typeset_layouts`, sends `control.fonts_changed()` + `settle_ready()` (**pump #4**) + `work_counts()` (**pump #5**).
2. **Inside every `LocalEngine::pump()` (`nsh-engine-0.11.0/src/lib.rs:3413-3441`):**
   - Drains `rx.try_iter().take(queued)` calling `self.driver.handle()`, THEN unconditionally runs `self.driver.turn()` (`L3431`) AND `self.driver.collect_if_idle()` (`L3440`).
   - Both `Message::Advance` (`lib.rs:4494` → `advance()` `L4705`) and `Message::Flush` (`lib.rs:4615` → `flush()` `L4734` → `advance(ZERO)` `L4705`) ALREADY call `self.turn()` internally, so `pump()` executes a **second redundant `turn()`** on both!
   - Every `Driver::turn()` (`lib.rs:4800+`) calls `script.run_timers(now)` (`nsh-js/src/host.rs:1165`) and `script.run_system()` (`host.rs:1125`) — **both enter `Host::guarded(Phase::Call, ...)` unconditionally even with 0 timers and 0 pending promise jobs!**
   - Every outer `Host::guarded` (`nsh-js/src/host.rs:341-370`) executes: `self.budget.run(phase)` + `JS_GetGCThreshold` + `JS_SetGCThreshold` + `Instant::now()` + `JS_GetGCThreshold` + `drop(running)`.
   - Thus a normal frame (no relayout) currently executes **3 `pump()` calls = 5 `Driver::turn()` calls = ~12 `Host::guarded()` calls** (plus 2 more `pump()`s if ANY layout prop changed!).

### Findings

#### [R5-01] Tier S — `EngineConfig::new` leaves `Limits::default()` active, paying `CLOCK_THREAD_CPUTIME_ID` kernel traps on every JS entry + every 10,000 opcodes & capping JS heap at 256 MB
- **Engine proof:**
  - `nsh-engine-0.11.0/src/lib.rs:2038`: `EngineConfig::new` initializes `limits: Limits::default()`.
  - `nsh-core-0.11.0/src/js/limits.rs:40-49,65-76`: `Limits::default()` sets `memory_bytes: 256 << 20`, `load_budget: Duration::from_secs(10)`, `call_budget: Duration::from_secs(2)`; `Limits::standalone()` sets `memory_bytes: 0` (unlimited), `load_budget: Duration::MAX`, `call_budget: Duration::MAX`.
  - `nsh-js-0.11.0/src/sandbox.rs:257-262,302-308,320-330`: When `budget != Duration::MAX`, **every** `Host::guarded` call invokes `Budget::begin` → `charged_now()` → `libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, ...)` (a Mach kernel trap on macOS, not vDSO!). Furthermore, QuickJS polls `interrupt_handler` every `JS_INTERRUPT_COUNTER_INIT = 10000` bytecode ops (`quickjs-jit-sys-0.15.3/quickjs/quickjs.c:558,8662`), calling `charged_now()` again (`sandbox.rs:304`)!
  - When `Limits::standalone()` is used: `Budget::begin` (`sandbox.rs:258`) checks `if budget == Duration::MAX { self.deadline.set(None); return; }` — **eliminating 100% of `clock_gettime` syscalls**, and `HeapAllocator::fits` (`sandbox.rs:80`) short-circuits `self.limit == 0` (eliminating the 256 MB OOM crash limit on large `audio-data`/`bake-track`/`three3d` compositions).
- **Our code:** `crates/supermotion/src/driver.rs:503-519` (the sole `EngineConfig::new` site; verified no tests rely on sandbox OOM/call-budget aborts).
- **Concrete fix:** Add `config.limits = nsh_core::js::Limits::standalone();` at `crates/supermotion/src/driver.rs:504` (optionally expose a limit override only if an untrusted-bundle mode is ever added).
- **Determinism proof:** `Budget` only enforces wall/CPU timeouts and OOM aborts; removing artificial abort limits has zero effect on JS semantics, floating-point results, or `MountBatch` output across any worker count.

#### [R5-02] Tier S — Eliminate the redundant `advance_clock` `LocalEngine::pump()` on ~99.9% of frames via direct `self.clock.advance_to(target)`
- **Engine proof:**
  - `nsh-engine-0.11.0/src/lib.rs:4614-4621` (`Message::Flush`): computes and passes to `done(idle, due, reading)` the exact earliest deadline `due = [self.due(), self.clock.next_alarm()].into_iter().flatten().min()`, where `Driver::due()` (`lib.rs:4244-4262`) covers every JS timer, host-channel deadline, scroll/mouse/core/download/window timer, and leftover turn.
  - `nsh-engine-0.11.0/src/lib.rs:4663-4716` (`Driver::advance`): on `Clock::manual()` (created without `.with_frames()` in `driver.rs:480`), `frames_on_the_way() == false`, so `advance()` checks the exact same `[self.due(), self.clock.next_alarm()]`. When neither is `<= to` and `rx` is empty, `advance()` simply calls `self.clock.advance_to(to)` (`L4691`) and then runs **two completely empty `Driver::turn()` passes** (`L4705` + `LocalEngine::pump()` `L3431`).
  - `nsh-core-0.11.0/src/time.rs:177-191,217`: `Clock::advance_to(&self, at: Instant)` and `Clock::next_alarm(&self) -> Option<Instant>` are **`pub fn`** on `nsh_core::time::Clock`, which `Driver` already owns (`driver.rs:480,931`)!
- **Our code:** `crates/supermotion/src/driver.rs:930-984`. `Driver::settle_ready()` (`L979`) already receives `let due = self.settle()?;` and drops it on `L984`!
- **Concrete fix:**
  1. Store `next_due: Option<Instant>` and `events_queued: AtomicBool` on `Driver`.
  2. Save `self.next_due = due;` in `settle_ready()` (`driver.rs:979`). Set `self.events_queued.store(true, Ordering::Release)` inside `report_shader_ready`, `report_gpu_event`, `report_scroll` (`driver.rs:864-884`), and clear/invalidate in `select()` and `advance_clock()`.
  3. In `Driver::advance_to(position)` (`driver.rs:930-935`):
     ```rust
     if !self.events_queued.swap(false, Ordering::AcqRel)
         && self.next_due.is_none_or(|due| due > target)
         && self.clock.next_alarm().is_none_or(|alarm| alarm > target)
     {
         self.clock.advance_to(target);
         return Ok(());
     }
     self.advance_clock(target.saturating_duration_since(self.clock.now()))
     ```
- **Impact:** Removes **1 full `LocalEngine::pump()` = 2 `Driver::turn()`s = 4 `Host::guarded()`s + 1 `collect_if_idle()` + 1 macOS `@autoreleasepool` + 1 `crossbeam` round-trip** on every timer-free frame and every one of the 1,440 `blur16` subframes. Combined with `R1-01 S1` (skipping `work_counts()` when safe), normal frames drop from **3 pumps / 5 turns → 1 pump / 2 turns** (~60% bridge reduction).
- **Determinism proof:** When `events_queued == false`, `next_due > target`, and `clock.next_alarm() > target`, `advance()` executes zero alarms, zero messages, zero timers, and zero JS/core mutations other than `self.clock.advance_to(target)`. State is bit-for-bit identical.
- **CRITICAL GUARDRAIL (verified in `nsh-engine-0.11.0/src/lib.rs:4693,4722`):** Do **NOT** queue `Message::WorkCounts` behind `Message::Flush` in a single `pump()` — `flush()` calls `while let Ok(message) = rx.try_recv() { self.handle(message, rx); }` **before** committing (`L4722`), which would execute `WorkCounts` before `Flush` runs `Core::commit()`!

---

## Dimension 2: Hidden Taffy Relayout Triggers in `tsx/`

### Exact Taffy Relayout vs Paint-Only Mechanism in `nsh-core-0.11.0`
- `nsh-core-0.11.0/src/core/style.rs:422-426` (`install_style`):
  ```rust
  if layout.set_on(&mut self.layout, l) {
      self.needs_layout = true;
  }
  ```
- `nsh-core-0.11.0/src/core/layout_tree.rs:736-814` (`set_style`, `apply_shared_style`):
  - **Paint-only properties** (`transform`, `translate`, `rotate`, `scale`, `transformOrigin`, `opacity`, `backgroundColor`, `backgroundImage`, `borderRadius`, `boxShadow`, `filter`, `clipPath`, `maskImage`, `outline*`, `mixBlendMode`, `overflow`? — note `overflow` IS in `taffy::Style`!): `*n.style == style` → returns `false` → `needs_layout` stays `false`, `WorkCounts::layouts` does **NOT** increment, and `Driver::typeset_afresh()` (`driver.rs:905`) skips `fonts_changed()` completely.
  - **Layout-affecting properties** (`left`, `top`, `right`, `bottom`, `width`, `height`, `min*`, `max*`, `margin*`, `padding*`, `borderWidth`, `display`, `flex*`, `gap`, `overflow`): calls `n.clear_cache()` AND **`self.mark_dirty(parent)`** (`layout_tree.rs:812`) → climbs ancestors until an `is_boundary` node (`layout_tree.rs:943-959,1019-1089`, i.e. `position: absolute/fixed` with definite size/insets) → sets `needs_layout = true` → increments `WorkCounts::layouts` → **`Driver::typeset_afresh()` (`driver.rs:902-919`) calls `control.fonts_changed()` (`nsh-core/src/core/fonts.rs:106-119`), wiping `measure_cache` and forcing EVERY `<Text>` in the ENTIRE scene to re-shape + run a 2nd full Taffy layout!**
- **Text-specific trigger (`nsh-core-0.11.0/src/core/style.rs:487-510`):**
  - Mutating `transform`/`translate`/`scale`/`opacity` on a `<Text>` leaves `text_changed == false` and `needs_layout == false` (**0 Skia paragraph re-shaping, 0 Taffy layout**).
  - Mutating `color` on a `<Text>` OR an ancestor `<View>` sets `text_changed == true` → `mark_text_block` / `mark_inheriting_text` → full Skia paragraph rebuild + Taffy relayout + `typeset_afresh()`.

### Hidden Relayout Triggers Found in `tsx/` (ALL NEW — not in Rounds 1–4)

#### [R5-03a] Tier S — `tsx/morph.tsx:620-640` (`TextMorph` / `GlyphText`) animates `left`/`top` on every glyph `<Text>` per frame
- **Code:** `tsx/morph.tsx:625-637` sets `left: pose.x, top: pose.y` inside a reactive style on every glyph `<Text>`.
- **Engine cost:** Every frame, N glyph `<Text>` nodes mutate `taffy::Style.inset`, dirtying their parent (`layout_tree.rs:812`) → full Taffy layout + `typeset_afresh()` re-shaping every text block in the composition!
- **Fix:** Static `left: 0, top: 0` + paint-only `translate: [pose.x, pose.y]` (note `nsh-core` composes `translate` before `rotate`/`scale`/`transform` per CSS Individual Transforms, or prepend `translate(${pose.x}px, ${pose.y}px)`).
- **Determinism proof:** Identical Skia translation matrix; avoids Taffy pixel-rounding jitter while keeping identical float coordinates across workers.

#### [R5-03b] Tier S — `tsx/shapes.tsx:300-324` (`MotionPath`) animates `left`/`top` per frame
- **Code:** `tsx/shapes.tsx:314-319` computes `left: point.x - size / 2, top: point.y - size / 2` every frame alongside `transform: [{ rotate: `${turn}deg` }]`.
- **Fix:** Static `left: -size / 2, top: -size / 2` + `translate: [point.x, point.y]` (keep `rotate` in `transform` or `rotate: `${turn}deg``). Zero Taffy relayouts, zero `typeset_afresh()`.
- **Determinism proof:** Exact mathematical equivalence (`translate(x, y)` around box center at `(-w/2, -h/2)` + `rotate(turn)` = same 2D affine matrix).

#### [R5-03c] Tier S — `tsx/text.tsx:888-902` (`HighlightText`) & `tsx/text.tsx:1038-1052` (`UnderlineText`) animate `width` per word per frame
- **Code:**
  - `HighlightText` (`tsx/text.tsx:891-900`): `width: (unit.width + pad * 2) * ease` (with `borderRadius: unit.height * 0.2`).
  - `UnderlineText` (`tsx/text.tsx:1042-1049`): `width: unit.width * ease` (with `borderRadius: thickness / 2`).
- **Fix:** Keep static full `width: unit.width + pad * 2` / `unit.width` and animate paint-only `clipPath: `inset(0 ${(1 - ease) * 100}% 0 0 round ${radius}px)`` (or `scaleX` when `borderRadius === 0`). Note: `clipPath` is paint-only (`nsh-core/src/core/style.rs:422`) and preserves exact rounded corners on the leading and trailing edges (unlike `scaleX` which squashes corner radii!).
- **Determinism proof:** Identical clipped rounded rect geometry on Skia; zero layout dirtying.

#### [R5-03d] Tier S — `tsx/captions.tsx:497` (`Captions` karaoke mode) toggles `display: "flex" | "none"` on every word activation
- **Code:** `tsx/captions.tsx:497`: `display: percent > 0 ? "flex" : "none"` on an already `position: "absolute", left: 0, top: 0` overlay `<Text>`.
- **Engine cost:** Every word boundary flips `taffy::Style.display` (`hid_before != hid_after` at `nsh-core/src/core/style.rs:433-444`), dirtying layout + triggering `typeset_afresh()`.
- **Fix:** Replace `display: percent > 0 ? "flex" : "none"` with paint-only `opacity: percent > 0 ? 1 : 0` (paired with `clipPath` already on line 496).
- **Determinism proof:** Overlay is `position: "absolute"` and takes no layout space; `opacity: 0` emits no painted pixels and triggers zero layout changes.

#### [R5-03e] Tier A — `tsx/blocks.tsx:860` (`TitleCard` rule) & `tsx/blocks.tsx:1151` (`ProgressBar`) animate `width` on EVERY frame of the entire video
- **Code:**
  - `tsx/blocks.tsx:1151` (`ProgressBar`): `width: formatPercent(progress)` — active across **100% of frames** in compositions using `<ProgressBar>`, forcing Taffy relayout + `typeset_afresh()` on **every single frame**!
  - `tsx/blocks.tsx:860` (`TitleCard`): `width: px(160) * ramp(...)`.
- **Fix:** Static `width: "100%"` / `px(160)` + `transformOrigin: "0px 0px", scale: [progress, 1]` (exact for square `ProgressBar`; use `clipPath: inset(0 ... round ...)` if rounded).
- **Determinism proof:** Exact horizontal fill bar without any Taffy relayout.

#### [R5-03f] Tier A — `tsx/transitions.tsx:837-850` (`clipBox` for `wipe` with `feather === 0`) animates outer `<View>` `width`/`height` + `overflow: "hidden"`
- **Code:** `tsx/transitions.tsx:837-850` resizes the outer wrapper `<View>`'s `width: width * progress` or `height: height * progress` (plus `left`/`top`) every frame of a hard wipe transition, forcing Taffy to re-layout the wrapper AND triggering `typeset_afresh()` across the entire transitioning scene!
- **Fix:** Keep fixed full-size `FILL` box and emit paint-only `clipPath: inset(top right bottom left)` (matching the exact direction case).
- **Determinism proof:** Identical axis-aligned rectangular clip in Skia; 0 Taffy relayouts.

#### [R5-03g] Tier A — `tsx/text.tsx:504-516` (`Typewriter` `cursorStyle`) & `tsx/layer.tsx:654-687` (`ellipseOuterStyle`) & `tsx/morph.tsx:470-488` (`MagicMove`)
- `tsx/text.tsx:504-516`: `cursorStyle` animates `left`, `top` on every typed character → use static `left: 0, top: 0` + `translate: [left, anchor?.y ?? 0]` (100% paint-only).
- `tsx/layer.tsx:654-687`: `css-ellipse` clip animates `left`/`top`/`width`/`height` on outer/inner views when `cx/cy/rx/ry` animate. When only `cx/cy` animate (constant `rx/ry`), translate paint-only; when `rx/ry` animate and `clipPath: ellipse(...)` is supported by `nsh-core`, prefer `clipPath` to avoid layout.
- `tsx/morph.tsx:470-488`: `MagicMove` animates `left`/`top`/`width`/`height`; when `from.width === to.width && from.height === to.height` (translation-only move), keep static `left: 0, top: 0, width, height` + `translate: [pose.x, pose.y]`.

#### [R5-03h] Tier B — `tsx/shapes.tsx:287-298` (`Path` with animated `d`) triggers DOUBLE `<Canvas>` draw per frame via layout feedback
- **Engine proof:** `nsh-js-0.11.0/src/canvas.rs:1388-1425` (`canvas_layout`) writes the canvas's internal `size` signal whenever its Taffy `Bounds` change, which re-triggers the canvas's `canvas_draw` effect (`canvas.rs:1430-1509`)!
- **Code:** `tsx/shapes.tsx:287-298` binds BOTH `style={styleOf(props.style, box())}` (changing `left/top/width/height` as the path bbox animates) AND `draw={...}` reading the same animated path. On each frame: (1) `draw` runs with old size → `Op::Draw` #1, (2) `SetStyle` changes `width/height` → Taffy relayout → `canvas_layout` updates `size` signal → `draw` runs a **2nd time** → `Op::Draw` #2!
- **Fix:** When `d` is reactive (`typeof props.d === "function"`), size the `<Canvas>` to fixed bounds (composition/explicit container or union bbox if static bounds given) and translate inside `draw` (or via paint-only `translate`), eliminating both Taffy relayout and double `Op::Draw`.

#### [R5-07] Tier A — Four additional unguarded `onLayout` signal writes (extending `TSX-06`)
- **Engine proof:** `nsh-js-0.11.0/src/reactive.rs` checks `Object.is(prev, next)`; writing a freshly allocated `{ width, height }` object on every `onLayout` ALWAYS triggers downstream reactive subscribers and `Op::SetStyle`.
- **Newly found sites (not in `TSX-06`):**
  1. `tsx/player.tsx:605`: `onLayout={({ bounds }) => box.set({ width: bounds.size.width, height: bounds.size.height })}` — feeds reactive `fit()` → `<View style={{ left: fit().left, top: fit().top, ... }}>`!
  2. `tsx/webgpu.tsx:191-196`: `size.set({ width: event.bounds.size.width, height: event.bounds.size.height })`.
  3. `tsx/native-studio-stage.tsx:133` (`room.set({ width, height })`) & `tsx/native-studio-stage.tsx:270` (`settings.box.set({ width, height })`).
- **Fix:** Guard each with `const prev = untracked(sig); if (prev.width === w && prev.height === h) return; sig.set({ width: w, height: h });`. 100% deterministic.

---

## Dimension 3: Missing `batch()` & Redundant Reactive Cascades in `tsx/`

### Exact Reactive Flush Mechanics Verified
- `nsh-js-0.11.0/src/host_channel.rs:341-350` (`dispatch`): invokes `host.on(...)` listeners via raw `js::call` **WITHOUT `handler_batch()`** (unlike DOM events in `dom.rs` which wrap handlers in `begin_handler_batch`). Therefore any `host.on(...)` handler that writes ≥2 signals triggers N sequential full reactive flushes unless it explicitly calls `batch(...)`.
- `nsh-core-0.11.0/src/reactive.rs:1203-1226` (`complete_updates`): drains render effects (`Kind::Effect`) first, then runs user effects (`Kind::UserEffect` = JS `effect(...)`). Any `signal.set()` inside `effect()` forces a **complete 2nd `complete_updates` loop iteration** (`exec += 1`), and in debug builds `nsh-js-0.11.0/src/reactive.rs:230-245` (`write_site()`) allocates a `JS_NewError` + stack string on every effect-driven write!
- Note on `tsx/index.tsx` frame tick (`host.ts:104-112`): `host.on(FRAME_EVENT, (n) => currentFrame.set(n))` writes only 1 signal (`currentFrame`), so `<Sequence>`, `<Loop>`, `<Camera>`, `<TransitionSeries>`, `useFrame` all derive from one `currentFrame` write (single topological wave via `nsh-core`'s push-pull DAG). The real cascades are in `effect() → signal.set()` loops and multi-signal mounts/settlements below:

### Findings

#### [R5-06] Tier S — `tsx/three.tsx:2679-2723` (`Scene3D`) & `tsx/runtime-shader.tsx:166-209` (`RuntimeShader`) force Round-2 reactive flushes every frame + O(N) unbatched mount bumps
- **Engine proof:** `nsh-core-0.11.0/src/reactive.rs:1203-1226` (UserEffect → signal write → 2nd flush pass) + `nsh-js-0.11.0/src/dom.rs:2974-3005` (`bindProp` runs in render-effect pass).
- **Our code:**
  - `tsx/three.tsx:2679-2723` (`Scene3D`): creates `const source = signal("")` and `effect(() => { ... send(THREE_SCENE_EVENT, ...); source.set(\`asset:/.supermotion-3d/...\`); })` feeding `<Image src={source()} />`. Every frame runs Round 1 → `UserEffect` → `source.set()` → Round 2 (`bindProp` on `<Image src>`).
  - `tsx/three.tsx:2049-2065,2681-2684` (`collector.add` → `bump()` → `revision.set(generation)`): mounting N children (`<Mesh>`, `<Light>`, `<Group>`, etc.) inside `<Scene3D>` calls `revision.set()` N times unbatched during mount!
  - `tsx/runtime-shader.tsx:166-209` (`RuntimeShader`): identical `const source = signal("")` + `effect(() => { send(SKSL_SHADER_EVENT, ...); source.set(...); })` → `<Image src={source()} />` pattern causing a Round-2 flush every frame.
- **Concrete fix:**
  1. Replace `signal("")` + `effect(...)` with a `computed(() => { ... send(...); return url; })` read directly by `<Image src={source()} />` (runs inline in Round 1 when `bindProp` evaluates, eliminating the `UserEffect` node, the `signal` node, Round 2 of `complete_updates`, and debug `write_site()` stack allocations).
  2. In `Scene3D`, track `let mounted = false;` (set `true` right before returning `<Image>`): during initial synchronous child construction, `collector.add()` records items without calling `revision.set()` N times; subsequent dynamic mounts/unmounts still bump `revision`.
- **Determinism proof:** `send(THREE_SCENE_EVENT / SKSL_SHADER_EVENT)` still executes synchronously during the same `FRAME_EVENT` turn before `Core::commit()` produces the `<Image src>` `MountItem`. Bit-identical output.

#### [R5-06b] Tier A — Unbatched multi-signal updates in `three.tsx` preview, `host.ts` sequence registry, and `kit.ts` promise settlements
- **`tsx/three.tsx:2577-2612` (`Scene3D` preview):** calls `error.set(...)` and `imageUrl.set(...)` sequentially without `batch()`, triggering 2 reactive flushes per preview frame → wrap in `batch(() => { ... })`.
- **`tsx/host.ts:220-226,256` (`registerSequence`/`unregisterSequence`):** in preview mode (`isHeadless` false), mounting N `<Sequence>`s copies the array N times (`[...untracked(() => sequences()), entry]`, O(N²)) and fires N unbatched signal writes. In headless mode it is already guarded, so batch/coalesce preview updates via a microtask flush (1 O(N) write instead of N O(N²) writes).
- **`tsx/kit.ts:19-21` (`useKit` async `.then`):** when M `useKit` calls resolve on frame 0 in the same microtask drain (e.g. 10 `<Text>`/`<FitText>`/`<AudioData>` calls), each `.then((answer) => value.set(answer))` triggers a separate unbatched reactive flush (M flushes!). Queue resolved `(signal, answer)` pairs into a microtask-flushed array and apply all of them inside a single `batch(() => { ... })`!
- **Determinism proof:** All `useKit` replies from one `HostReply` burst settle inside the same JS microtask drain (`Host::run_jobs`, `nsh-js/src/host.rs:1199`) before `Core::commit()`. Batching them into one reactive flush produces identical final signal values and identical `MountBatch`es.
- **GUARDRAIL (`tsx/host.ts:116`):** Do **NOT** wrap `audio-sweep`'s `for (let frame = start; frame < end; frame++) currentFrame.set(frame);` in `batch()` — each iteration intentionally flushes synchronously so `<Sequence>`s mount/unmount and emit `supermotion:audio` clips at intermediate frames.

---

## Dimension 4: Excessive `MountItem` & Style-Prop Emission from `tsx/`

### Exact Style Diffing & CSS Re-Parse Mechanism Verified in `nsh-bundler` / `nsh-js` / `nsh-core`

1. **JSX compilation (`nsh-bundler-0.11.0/src/jsx.rs:1233-1244`):** Every `<View style={expr}>` containing a call or member access compiles to `bindProp(node, "style", () => expr)`.
2. **JS→Rust fast path (`nsh-js-0.11.0/src/dom.rs:2974-3005`, `bind_prop_run`):**
   ```rust
   if unsafe { qjs::JS_IsStrictEqual(cx.as_raw().as_ptr(), prev.as_raw(), next.as_raw()) } {
       return Ok(());
   }
   ```
   - **Same JS object reference (`prev === next`):** **O(1) immediate return! Zero property enumeration, zero Rust allocations, zero `Op::SetStyle`, zero `Core::apply`!**
   - **Fresh object literal `{ ... }` (`prev !== next`):** Calls `set_prop` (`dom.rs:2543`) → `decode_style_prop` (`nsh-js-0.11.0/src/protocol.rs:731-750`) → `JS_GetOwnPropertyNames` over **ALL own keys** (even static unchanged ones and `undefined` keys!) → allocates `Box<Style>` + `StylePatch(Vec<StyleDecl>)` → converts every non-`undefined` key `Atom → JSString → CString → &str` → runs `StyleKey::parse` + full CSS parser (`Color::parse`, gradients, shadows, filters, transforms) on **every static key too** → queues `Op::SetStyle` → `Core::set_inline_style` (`nsh-core/src/core/style.rs:88-104`) → `prepare_layout` + `prepare_borders` + `install_style` (full `ViewStyle`/`TextStyle`/`taffy::Style` equality diff).
3. **Worst-case decoding multipliers verified in `nsh-js-0.11.0/src/protocol.rs`:**
   - **`boxShadow` / `textShadow` arrays (`protocol.rs:823-838,932-991`):** Rust formats every shadow JS object back into a CSS string (`format!("{x}px {y}px {blur}px ...")`) and **immediately re-parses** that CSS string inside `patch.set`!
   - **`transform: [{ translateX: x }, ...]` (`protocol.rs:1066-1114`):** Allocates JS sub-objects + `Object::props::<String, Value>()` heap `String` per key + `"__av"` AnimatedValue lookup per step. By contrast, individual **`translate: [x, y]` / `scale: [sx, sy]`** (`protocol.rs:1007-1060`) read raw `f64`s directly with zero sub-objects, zero heap `String`s, and zero CSS parsing!
   - **`fontVariant: [...]` / `transformOrigin: [...]` (`protocol.rs:880-896`):** allocates `Vec<String>` + `format!` + `.join(" ")` + re-parses!
   - **`currentColor` or `class` + reactive `style` (`nsh-core/src/core/style.rs:95-98`):** discards the freshly-decoded `Box<Style>` and runs `self.restyle(key)`, re-applying every `StyleDecl` a **second time**!
   - **`undefined` keys (`protocol.rs:782-795,814`):** skipped before parsing (`if value.is_undefined() { continue; }`), but still enumerated by `JS_GetOwnPropertyNames` and pushed into `StyleEntries.list`.

### Findings

#### [R5-04a] Tier S — Exploit `bind_prop_run`'s `JS_IsStrictEqual` fast path (`dom.rs:2989`) via steady-state object-reference caching across `tsx/`
Currently, almost every animation wrapper in `tsx/` allocates a brand-new `{ ...base, opacity, transform }` object on **every single frame**, even when the element is clamped at rest (before delay / after settle / middle steady frames — typically **70–95% of frames** for staggered text, transitions, and cards!):
- **`tsx/animate.tsx:287-300` (`Animate`):** When `visual === REST` (after enter, before exit), still constructs `{ ...props.style, opacity: 1, ... }` every frame. **Fix:** Cache `const restStyle = ...` (and `hiddenStyle`) and return the exact same reference whenever `visual === REST` or `opacity === 0`!
- **`tsx/transitions.tsx:664-665,742-860` (`Window` `outerStyle`/`innerStyle`):** Outside active enter/leave transition windows (80–90% of frames), allocates fresh `{ ...FILL }` objects every frame! **Fix:** Return module-level `FILL` / cached `staticInner` references whenever neither entering nor leaving.
- **`tsx/text.tsx:468-478` (`AnimatedText`), `tsx/text.tsx:538` (`Typewriter`), `tsx/text.tsx:1060-1076` (`RollingText`), `tsx/text.tsx:1178-1193` (`TextPath`), `tsx/text-animator.tsx:235-239` (`TextAnimator`), `tsx/captions.tsx:476-508` (`Captions`):**
  - On a 40-character `<AnimatedText>`, `<Typewriter>`, `<TextPath>`, or `<TextAnimator>`, ~85–95% of characters on any given frame are either not yet started (`HIDDEN`) or already finished (`REST`).
  - Worst offender: **`tsx/text.tsx:1178-1193` (`TextPath`)** — every character's `left`, `top`, `width`, `height`, `transform`, and `...textStyle` are **100% static**, and only `opacity` toggles ONCE from `0` to `1`; yet every frame re-allocates the full object and re-decodes every prop for all N characters!
  - **Fix:** Pre-build `const hiddenStyle = { ...base, opacity: 0 }` and `const shownStyle = { ...base, opacity: 1 }` once per character/word and return `shown ? shownStyle : hiddenStyle` (or memoize last `(poseKey) → styleRef` per item). Hits `JS_IsStrictEqual` (`dom.rs:2989`) on ~90% of characters/words per frame (**~10× reduction in `Op::SetStyle` & `decode_style_prop`**)!
- **`tsx/camera.tsx:102-119` (`CameraLayer`):** Memoize `(x, y, zoom, rotation) → cachedStyle` so static/held camera segments return the identical object reference (zero `Op::SetStyle`).
- **`tsx/layer.tsx:1206-1244` (`Layer` `outerStyle`):** In addition to `TSX-06`'s `splitInnerStyle`, shallow-memoize `outerStyle` when `clip`/`filters` are static or clamped so `blur16` (1,440 subframes) skips redundant outer `Op::SetStyle` emissions whenever outer properties didn't change.
- **Determinism proof:** Returning an immutable, identical `ViewStyle`/`TextStyle` object reference produces the exact same style state as re-emitting identical declarations; bit-identical frames guaranteed.

#### [R5-04b] Tier A — Avoid re-emitting static heavy CSS props inside animated `style` & prefer `translate`/`scale` tuples over `transform: [{...}]`
- **Code:**
  - `tsx/text.tsx:314-322` (`poseStyle`), `tsx/text-animator.tsx:194-216` (`posed`), `tsx/animate.tsx:287-300`, `tsx/layer.tsx:669,686`: emit `transform: [{ translateX }, { translateY }, { scaleX }, { scaleY }, { rotate }]` (allocating 3–5 JS objects + 3–5 Rust heap `String`s in `protocol.rs:1066-1114` every frame).
  - Where a component only translates/scales/rotates in standard CSS order (`translate` → `rotate` → `scale`), emit `translate: [x, y]`, `scale: [sx, sy]`, `rotate: `${deg}deg`` (`protocol.rs:1007-1060` — zero sub-objects, zero `String` allocations).
  - Where a component mixes heavy static paint props (`boxShadow`, `backgroundImage`, `borderRadius`, `fontVariant` array) with an animated `opacity`/`transform` (e.g. `tsx/blocks.tsx` cards/badges, `tsx/layer.tsx` when `props.style` has `boxShadow`), avoid passing `fontVariant` as an array (pass pre-joined string to avoid `protocol.rs:880` `Vec<String>` + `.join(" ")` + re-parse) and split animated wrapper `<View>` from static styled inner `<View>` where layout allows.
- **Determinism proof:** CSS Individual Transform order (`translate` then `rotate` then `scale`) matches `[{ translateX }, { translateY }, { rotate }, { scale }]` identically in `nsh-core`.

#### [R5-04c] Tier A — Guard `<Canvas>` `draw` callbacks from re-recording identical `Drawing`s on clamped/static frames
- **Engine proof:** `nsh-core-0.11.0/src/core/apply.rs:212-219` deduplicates identical `Op::Draw` via `changed_drawing(id, drawing)`, **ONLY AFTER** `nsh-js-0.11.0/src/canvas.rs:1430-1509` has already allocated a fresh `CanvasRenderingContext2D`, executed the entire JS `draw()` closure, recorded `Vec<Rec>`, decoded every path/command (`nsh_core::js::canvas::decode`), wrapped it in `Arc`, and queued `Op::Draw`!
- **Our code:**
  - `tsx/text.tsx:822-867` (`GradientText`): reads `frame()` inside `<Canvas draw>` even when `shift === 0` (static gradient!) or clamped — re-recording and re-decoding the canvas every single frame!
  - `tsx/audio-data.tsx:464-472` (`Waveform`): redraws the entire waveform canvas whenever `frame()` ticks even on frames where the quantized highlight bar index hasn't moved.
  - `tsx/shapes.tsx:287-298` (`Path`): redraws static/clamped `d` or `progress` whenever a parent reactive reads `frame()`.
- **Fix:** Compute a scalar/value `computed()` memo for the effective draw parameters (e.g., `const offset = computed(() => shift === 0 ? 0 : ...)`), and read ONLY that memo inside `draw` — because `nsh-core` memoizes `computed()` by value equality, `canvas_draw` does **not** re-run at all when the effective value is unchanged!
- **Determinism proof:** Identical inputs to pure `draw()` produce identical `Drawing`; skipping redundant re-recording is bit-identical.

---

## Dimension 5: QuickJS GC & Memory Pressure on Long / Motion-Blur Renders

### Exact QuickJS & `nsh-engine` GC Mechanics Verified
1. **QuickJS automatic mark-sweep GC (`quickjs-jit-sys-0.15.3/quickjs/quickjs.c:1687-1699,2335`):**
   - Initial `rt->malloc_gc_threshold = 256 * 1024` (256 KiB).
   - QuickJS frees acyclic objects immediately via refcounting, **HOWEVER** on EVERY `js_malloc` where `malloc_size + size > malloc_gc_threshold`, QuickJS triggers a synchronous stop-the-world `JS_RunGC(rt)` (full heap cycle walk) and resets `malloc_gc_threshold = malloc_size + (malloc_size >> 1)` (**1.5× live heap**).
   - Thus `JS_RunGC` pauses fire whenever: (a) **module-level caches grow** and ratchet up live heap, (b) **single-frame peak transient allocations** exceed `0.5×` live heap (e.g. `three.tsx` `motionBlur` holding 16× full scene JSON strings alive in `payload: string[]` simultaneously!), or (c) **cyclic closures / detached DOM nodes** leak until collected.
2. **`nsh-engine` forced idle GC (`nsh-engine-0.11.0/src/lib.rs:77,142-175,4983-5055,7310-7315`):**
   - `Instant::now()` in `nsh-engine` is **`std::time::Instant::now()`** (real wall clock — verified via `nsh-core-0.11.0/src/time.rs:17`), NOT the manual clock!
   - Whenever any commit contains `Op::Create | CreateText | CreateTemplate | Remove` (`changes_nodes`, `lib.rs:7310-7315`), `state.nodes_changed_since_gc = true`.
   - When wall-clock frame time is `< 100ms` (`ANIMATING_GAP`) and `control.frame()` ran, `animating() == true` → `IDLE_GC_LONGEST_ANIMATING = 30s` (skips GC unless `heap_bytes() > floor + max(1 MiB, floor / 8)`).
   - **CRITICAL INTERACTION:** On heavy renders (`blur16`, `three3d`, `4k`, shaders) where a frame takes `>= 100ms` wall time — **OR** once `R1-01 A3` skips `control.frame()` on non-rAF scenes — `animating()` becomes **`false`**! That drops `gc_longest()` from 30s to **`IDLE_GC_LONGEST = 5s`** (`lib.rs:156`), forcing a full-heap `JS_RunGC()` every 5s of wall time whenever `nodes_changed_since_gc == true` (even if heap didn't grow)!

### Findings

#### [R5-08a] Tier A — Massive per-frame array/object allocation churn in `bake.ts`, `audio-data.tsx`, and `three.tsx` motionBlur
- **`tsx/bake.ts:56-79` (`rowsAt`):** On every frame (and every `blur16` subframe!), executes `Array.from({ length: items })` + `values.slice(from, from + channels)` + `row.slice(3).reduce(...)` per physics body. For 500 bodies × 1,440 subframes = **1.44 million short-lived JS arrays**, repeatedly spiking QuickJS allocator traffic and triggering `JS_RunGC`.
  - **Fix:** Read channels by index directly from the flat `Float32Array` (paired with R5-05!) without `.slice()`, and reuse or emit flat typed outputs (or avoid `row.slice(3).reduce` with a 3-line index loop).
- **`tsx/audio-data.tsx:59-70` (`sampleAt`) & `tsx/audio-data.tsx:554-564` (`releasedBands`):** Allocates `new Array(bands)` + `.slice().map(...)` up to 20× per frame (for smoothing/release lookback window = **72,000+ array allocations/min**!).
  - **Fix:** Compute band smoothing/release directly into a single pre-allocated output `Float32Array(bands)` (or single `number[]`) by indexing `data.spectrum[frameIdx * bands + b]` directly — **0 intermediate arrays per lookback frame**!
- **`tsx/three.tsx:2685-2720` (`Scene3D` with `motionBlur`):** Holds all `samples` (up to 16) full scene JSON strings alive simultaneously in a JS array before joining into the outer payload, spiking single-frame peak `malloc_size` well over QuickJS's `1.5×` `malloc_gc_threshold`!
  - **Fix:** Stream/encode directly or deduplicate static geometry/materials across subsamples (complementing `TSX-03`), keeping transient peak JS string memory bounded.

#### [R5-08b] Tier A — Unbounded module-level Maps & per-frame node tear-down (`nodes_changed_since_gc`)
- **`tsx/kit.ts:4` (`entries = new Map<string, () => unknown>()`):** Never evicted; retains every `useKit` response (multi-MB `audio-data`, `bake-track`, `cast-frames`, `read-csv`, `text-units`) plus its stringified key for the entire VM lifetime, inflating `live_heap` so every `JS_RunGC` walks megabytes of permanently pinned JS objects! (Paired with R5-05 `Uint8Array`/`Float32Array`, the backing store moves out of QuickJS JS-object slots into a single `ArrayBuffer`, cutting GC-walked object count by **~100,000×**!)
- **`tsx/math.ts:191` (`settleCache`) & `tsx/noise.ts:62` (`permutations`):** Unbounded `Map`s — if a scene animates spring `stiffness`/`damping`/`velocity` or varies `seed` per frame, `settleCache` / `permutations` grow linearly with frame count (`3,600` entries), continuously tripping `heap_bytes() > floor + growth` and QuickJS `1.5×` GC! **Fix:** Cap both caches (e.g. FIFO/LRU cap of 256–512 entries) AND avoid `[omega, zeta, threshold, velocity].join(":")` array allocation (`math.ts:194`) via template literal `` `${omega}:${zeta}:${threshold}:${velocity}` ``.
- **Continuous `Op::Create`/`Op::Remove` flipping `nodes_changed_since_gc = true` (`nsh-engine:7310-7315`):**
  - `tsx/code.tsx` (`CodeTyping`/`CodeMorph`/`TerminalReplay`) and `tsx/shapes.tsx:433` (`<Svg>` reactive child) recreate/destroy `<Text>`/`<View>` children as frames advance, setting `nodes_changed_since_gc = true` and arming `collect_if_idle()`'s 5s wall-clock GC pause on heavy renders. Keeping pooled/stable children with `opacity` where feasible avoids both native node churn and forced `JS_RunGC`.

---

## Dimension 6: `useKit` / `host.ts` JS↔Rust Marshaling

### Exact Marshaling Path Verified in `nsh-js-0.11.0` & `supermotion`
- **JS → Rust (`tsx/kit.ts:16` → `host.call("supermotion:kit", { name, args })` → `nsh-js-0.11.0/src/host_channel.rs:236`):** converts JS object to `serde_json::Value` via `protocol::to_json`, sends async `HostCall` across channel to `Driver` (`crates/supermotion/src/driver.rs`), calls `Kit::answer` (`crates/supermotion/src/kit/mod.rs:167-186`).
- **Rust cache (`crates/supermotion/src/kit/mod.rs:51-85,169-185`):** formats `format!("{name}\n{args}")` (full JSON serialization of `args` into a `String`!), hashes with `std::collections::HashMap` (SipHash), and **deep-clones the entire `serde_json::Value` (`Ok(value.clone())`)** on every hit!
- **Rust → JS (`nsh-js-0.11.0/src/host.rs:2157-2179`, `json_value`):**
  ```rust
  JsonValue::Array(items) => {
      let array = Array::new(cx.clone())?;
      for (index, item) in items.iter().enumerate() {
          array.set(index, json_value(cx, item)?)?;
      }
      Ok(array.into_value())
  }
  ```
  Every element in a `JsonValue::Array` performs a separate QuickJS `JS_SetPropertyUint32` FFI call and allocates a 16-byte `JSValue` slot inside a JS `Array`!

### Findings

#### [R5-05] Tier S — Base64 binary transport + built-in Rust `Buffer.from(b64, "base64")` for bulk numeric `useKit` arrays
- **Engine proof:**
  - `nsh-js-0.11.0/src/host.rs:2164-2170`: 1,000,000 `JsonValue::Number`s = **1,000,000 `array.set()` FFI calls** + 24 MB `serde_json::Value` (deep-cloned in `KitAnswers`) + 16 MB QuickJS `Array` (walked by every `JS_RunGC`!).
  - `nsh-js-0.11.0/src/standard/mod.rs:84-86,133`: `nsh-js` ALREADY installs LLRT's Rust-backed global `Buffer` (`quickjs_jit_stdlib::buffer::init(cx)`) in every VM at startup! So `Buffer.from(b64, "base64")` decodes base64 natively in Rust directly into a `Uint8Array` (subclass of `TypedArray`) with zero JS loop overhead and zero polyfills!
- **Affected endpoints in our repo:**
  1. `crates/supermotion/src/kit/bake.rs:36-43` (`bake-track`, up to `MAX_NUMBERS = 1_000_000` `f32`s) → `tsx/bake.ts:15-79`.
  2. `crates/supermotion/src/kit/audio.rs:51-57` (`audio-data`, up to `frames × bands` ≈ 475,200 `u8`s for 120s@60fps×64 bands) → `tsx/audio-data.tsx:35-70`.
  3. `crates/supermotion/src/kit/audio.rs:64` (`audio-waveform`, up to 8,192 `u8`s) → `tsx/audio-data.tsx:86-97` (also currently does `.map()` copy in JS!).
  4. `crates/supermotion/src/kit/three.rs:68-71` (`scatter`, `N × 19` floats across `2N` nested arrays — 20,000 JS Arrays + 190,000 `array.set` calls for 10k instances!) → `tsx/three.tsx:3446`.
- **Concrete fix:**
  - In Rust `kit/{audio,bake,three}.rs`, pack `u8` arrays or little-endian `f32` slices into a single base64 `Value::String` (e.g. `spectrumB64`, `valuesB64`, `peaksB64`, `transformsB64` — keeping the public TS return type compatible via `Uint8Array` / `Float32Array` or helper accessors).
  - In JS, decode once on receipt:
    - `u8`s: `const bytes = Buffer.from(raw.spectrumB64, "base64");` (`Uint8Array` view directly usable!)
    - `f32`s: `const buf = Buffer.from(raw.valuesB64, "base64"); const floats = new Float32Array(buf.buffer, buf.byteOffset, buf.byteLength >> 2);` (verify 4-byte alignment via `buf.byteOffset % 4 === 0 ? ... : new Float32Array(buf.slice().buffer)`).
- **Impact:** **1,000,000 → 1** `json_value` FFI call; **~6–20×** lower Rust `KitAnswers` RAM; **4–16×** smaller QuickJS heap; **~100,000×** fewer GC-scanned JS objects!
- **Determinism proof:** Exact IEEE-754 little-endian `f32` bytes and exact `u8` bytes; zero rounding or decimal formatting loss across platforms/workers (actually *more* exact than decimal JSON floats).

#### [R5-09a] Tier A — Eliminate hot per-frame `useKit` / `useKitLive` calls & redundant `JSON.stringify`
- **`tsx/motion-text.tsx:116` (`layoutOf` inside reactive render):** Calls `useKit("text-units", kitArgs(...), null)()` inside a reactive expression re-evaluated on every frame → allocates `kitArgs`, runs `JSON.stringify`, probes `entries` Map, and creates a new closure on EVERY frame!
  - **Fix:** Hoist `const measured = useKit(...)` outside the reactive frame closure (or memoize by reactive text/style props only, decoupled from `frame()`).
- **`tsx/code.tsx:304` (`codeTokens`) & `tsx/code.tsx:1098` (`TerminalReplay`):** Calls `useKit("code-tokenize", { source, lang })()` inside reactive closures — re-stringifying the entire source-code string via `JSON.stringify(["code-tokenize", { source, lang }])` on every frame!
  - **Fix:** Hoist `useKit` outside the frame-dependent closure; for `CodeTyping`, tokenize the full `source` once and slice tokens by character count instead of re-keying `useKit` on prefixes.
- **`tsx/path-tools.tsx:25-54` (`useKitLive("path-tool", ...)`):** On every animated frame, runs `JSON.stringify(payload)` (serializing full cubic-bezier `PathData` arrays!), sends an async `HostCall` → Rust `kit/path.rs` → `Message::HostReply` → `value.set(answer)`, **forcing an extra `settle()` round + extra `Core::commit()` per frame**! AND `"path-tool"` is **missing from `SHARED_CALLS`** (`crates/supermotion/src/kit/mod.rs:28-45`), so segment workers recompute identical path ops!
  - **Fix:** Add `"path-tool"` to `SHARED_CALLS` (`kit/mod.rs:28`), memoize `args()` so static frames don't re-stringify, and consider moving simple deterministic path ops (`offset`/`reverse`/`length`) or caching per key in JS.
- **`tsx/kit.ts:13`:** For single-string `{ src }` kit calls (`useMediaInfo`, `useTextFile`, `useCsv`, `useGzipText`, `useBeats`, `useModelInfo`), a fast-path key `typeof singleStr === "string" ? name + "\0" + singleStr : JSON.stringify([name, args])` avoids `JSON.stringify` allocation/escaping.

#### [R5-09b] Tier B — `crates/supermotion/src/kit/mod.rs:51-85,169-185`: Zero-copy `Arc<JsonValue>` + `FxHashMap` in `KitAnswers`
- **Code:** `KitAnswers` stores `HashMap<String, Answer>` (SipHash) and clones `serde_json::Value` deeply (`Ok(value.clone())`) on every cache hit across workers, plus runs linear `.contains(&name)` on `SHARED_CALLS`/`FONT_SHARED_CALLS` and `format!("{name}\n{args}")` (allocating a JSON string of all args).
- **Fix:** Change cached value to `Arc<JsonValue>` (O(1) refcount bump instead of deep tree clone on multi-worker cache hits — `host.reply` only borrows `&JsonValue` or clones once if needed, or even better pairs directly with R5-05's single-string base64 payload), switch `HashMap` → `FxHashMap`, and use `matches!(name, ...)` jump table instead of slice linear scan.
- **Determinism proof:** Pure cache lookup optimization; identical `JsonValue` delivered to every worker.

---

## Summary of Verified Non-Issues / Guardrails for Implementation
1. **Do NOT batch `tsx/host.ts:116` (`audio-sweep`):** Intentional unbatched loop so `<Sequence>`s mount/unmount at each frame to post audio clips.
2. **Do NOT queue `Message::WorkCounts` behind `Message::Flush` in one `pump()`:** `nsh-engine/src/lib.rs:4722` drains `rx` BEFORE `flush()` commits, which would return pre-commit `WorkCounts`.
3. **`undefined` style keys are NOT a crash or double-parse bug:** `nsh-js/src/protocol.rs:814` skips `value.is_undefined()` before CSS parsing; the real cost is fresh object references defeating `JS_IsStrictEqual` (`dom.rs:2989`) and re-parsing static non-undefined keys (`R5-04`).
4. **Wall-clock GC interaction with `R1-01 A3`:** Skipping `control.frame()` makes `nsh-engine::Driver::animating()` return `false` (`lib.rs:5000`), lowering `collect_if_idle()`'s forced wall-clock `JS_RunGC` interval from 30s to 5s whenever `nodes_changed_since_gc` is true (`lib.rs:5015-5055`). Pairing `R1-01 A3` with `R5-05` (TypedArrays) and `R5-08` (less heap churn & node recreation) ensures any 5s cycle walk stays sub-millisecond.