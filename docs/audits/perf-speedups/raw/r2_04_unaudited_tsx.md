# Round 2 Deep Performance Audit — Unaudited Heavy `tsx/` Modules

Pure read-only line audit of `/Users/hmziq/nsh/motion/.claude/worktrees/speed/tsx/` covering `geo.tsx`, `blocks.tsx`, `charts.tsx` (remaining 2,500+ lines + shared helpers), `code.tsx`, `motion.ts`, `text.tsx` (+ `text-layout.ts`), `svg.ts` (+ `svg-css.ts`/`svg-paint.ts`), `timeline.ts`, `styles.ts`, `player.tsx`, and `native-studio-*` (sidecar, timeline, stage, inspector, graph, model, edits).

IDs continue from Round 1 (`TSX-24`..`TSX-46`) with **zero duplication** of `TSX-01`..`TSX-23`.

---

## TIER S — Critical Per-Frame, Algorithmic & Interactive Hotspots

### TSX-24: `geo.tsx` — Spinning `<Globe>` & Animated `<WorldMap>`/`<MapZoom>` Geometry Rebuild, Missing Culling, & Duplicate `Path2D`
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/geo.tsx:557-616` (`decodeCountry`), `tsx/geo.tsx:702-763` (`fillsOf`), `tsx/geo.tsx:860-965` (`horizonArc`, `crossing`, `sphereRuns`, `openRuns`), `tsx/geo.tsx:1010-1190` (`paintFlat`, `globeCountrySlot`, `buildGlobeStroke`, `paintGlobe`), `tsx/geo.tsx:1299, 1354` (`WorldMap`, `Globe`)
- **Exact Mechanism**:
  1. **Duplicate `Path2D` for 98% of countries (`L1035-1054`, `L1069-1097`)**: Both `paintFlat` and `globeCountrySlot` construct a `fill` `Path2D` and then build a **second** `stroke` `Path2D` by re-projecting/re-appending every ring — even though ~172 of 177 countries have `ring.chains.length === 0` on every ring (no antimeridian cut), where `slot.stroke` is **100% identical** to `slot.fill`.
  2. **Zero spherical bounding-cap culling on spinning `<Globe>` (`L888-918`, `L1069-1085`, `L1165-1184`)**: When `spin`/`tilt` animates, `globeProjectionKey(setup)` misses `GLOBE_GEO_CACHE` on 100% of frames. Every frame evaluates `sphereDepth()` for all ~5,000–10,000 vertices across all 177 countries (even back-hemisphere countries!).
  3. **Allocation storm in `sphereRuns` (`L860-955`)**: Allocates `run: number[]`, `runs: number[][]`, `{ point: [x,y,z], kind }[]` objects + 3-element point tuples per visible vertex, `mixed = [...]` arrays in `horizonArc`, and `[x,y,z]` arrays in `crossing` — only to immediately pass them to `appendRunsToPath` and discard them (~1,000+ allocations/frame).
  4. **Zero viewport culling in `paintFlat` during `<MapZoom>` (`L1026-1064`)**: Zooming into one country still projects and strokes all 177 countries outside `[0, width] × [0, height]` every zoom frame.
  5. **Per-frame `fillsOf()` + `fillsCacheKey()` (`L702-763`, `L1299`, `L1354`)**: Inside `WorldMap` and `Globe`'s `draw(cx)`, `fillsOf()` runs `Object.entries(values)` + `Object.entries(highlight)` + string key join + LRU lookup on every frame even for static props; `cx.strokeStyle`/`lineWidth`/`lineJoin` are also re-assigned 177× inside the country loop.
- **Concrete Fix**:
  1. Precompute per-`Country` & per-`Ring` unit bounding sphere `(cx, cy, cz, sinR)` and `hasAntimeridian: boolean` once inside `decodeCountry()`. In `globeCountrySlot`: reject entire back-hemisphere countries/rings with **1 dot product** (`dot < -sinR`, cutting ~50% of countries immediately), and fast-path fully visible front-hemisphere rings (`dot > sinR`) directly into `Path2D` without writing `depthScratch`.
  2. When `!country.hasAntimeridian`, share `slot.stroke = slot.fill` in both `paintFlat` and `globeCountrySlot` (2× fewer `Path2D` builds and vertex projections).
  3. Emit directly into `Path2D` inside `sphereRuns` (using module-level flat `Float64Array` scratch for horizon-crossing polygons) — zero intermediate `number[][]`, `{ point, kind }`, or `[x, y, z]` allocations.
  4. In `paintFlat`, compute each country's flat projected AABB (or skip when `minLon/maxLon/minLat/maxLat` mapped to screen falls completely outside `[0, width] × [0, height]`).
  5. Memoize `fillsOf` in a `computed` (or WeakMap/identity check on `highlight`/`values`/`domain`) and hoist constant `cx.strokeStyle`/`lineWidth`/`lineJoin` outside the country loop.
- **Affected Workloads**: Every spinning `<Globe>`, `<WorldMap>` with `<MapZoom>`, choropleth maps.
- **Determinism & Safety Notes**: 100% bit-identical. Ensure bounding cap uses conservative `sinR + 1e-6` margin so horizon-straddling polygons are never misclassified.

### TSX-25: `charts.tsx` — Systemic Per-Frame `drawChrome`/`drawLegend` Skia `measureText` IPC + 11 Unaudited Charts Missing `layoutCache` Work
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/charts.tsx:562-630` (`drawLegend`, `drawChrome`)
  - `tsx/charts.tsx:1545-1589` (`ScatterChart`), `tsx/charts.tsx:1972-2013` (`ProgressRing`), `tsx/charts.tsx:2048-2092` (`RadarChart`), `tsx/charts.tsx:2189-2279` (`Heatmap`), `tsx/charts.tsx:2298-2377` (`Treemap` + `squarify`/`worstRatio`), `tsx/charts.tsx:2660-2682` (`BubbleChart`), `tsx/charts.tsx:2719-2777` (`Funnel`), `tsx/charts.tsx:2978-2995` (`Axes`), `tsx/charts.tsx:3185-3201` (`VectorField`), `tsx/charts.tsx:3212-3282` (`NumberLine`), `tsx/charts.tsx:3291-3365` (`Matrix`), `tsx/charts.tsx:3594-3638` (`FlowDiagram`)
- **Exact Mechanism**:
  1. **Every single chart in `charts.tsx` (`L562-630`)**: `drawChrome` runs inside the per-frame `draw` callback and invokes `fitText(cx, ...)` on `title`, `subtitle`, `caption`, and `drawLegend` (which calls `fitText` + `measure` **2× per legend item**) on **every single frame** — issuing 4–20 synchronous Skia `measureText` IPC calls per chart per frame for completely static chrome!
  2. **`Treemap` (`L2298-2377`)**: Runs `squarify()` (which calls O(K) `worstRatio()` twice per step + `row.concat(...)` = O(K²)) AND `fitText` + `inkOnFill` + `formatNumber` on **every single frame** outside `layoutCache`!
  3. **`Heatmap` (`L2189-2279`)**: Runs `widestOf(cx, rows)`, `strideFor` (measuring every column label in a loop), `fitText` on all row/column labels, `colorOfCell(value)` (`mixColor` + `hexRgb`/`rgbHex` for every `R×C` cell + 24 legend steps!), `inkOnFill`, and `formatNumber` on **every single frame** outside `layoutCache`!
  4. **`ScatterChart` (`L1548-1565`)**: Runs `widestNumberOf` + `fitTicks` (looping `n = 6..2` recomputing `autoTicks(xs)` over all points + measuring every tick) on **every frame** outside `layoutCache`!
  5. **`RadarChart` (`L2048-2092`)**: Recomputes `Math.cos`/`Math.sin`, `fitText` for every axis, and tick ring polygons on **every frame**.
  6. **`Funnel` (`L2719-2777`)** & **`BubbleChart` (`L2660-2682`)**: Recompute `widestNumberOf`, `fitText`, `rampColor`/`inkOnFill`, and `formatNumber` on **every frame**.
  7. **`Axes` (`L2978-2995`)**, **`NumberLine` (`L3212-3282`)**, **`Matrix` (`L3291-3365`)**, **`ProgressRing` (`L1972-2013`)**: Have **no `layoutCache` at all** — `Axes` and `NumberLine` re-run `planeOf`/`fitTicks` (up to 14 rounds of `widestNumberOf` Skia IPC!) every frame; `Matrix` re-runs `fitText`/`formatNumber` per cell every frame.
  8. **`FlowDiagram` (`L3594-3638`)** & **`VectorField` (`L3185-3201`)**: `FlowDiagram` re-runs `fitText` (edges), `wrapText` (nodes), and `hexOf` regex every frame; `VectorField` re-runs `rampColor` (`mixColor`), `Math.atan2`, and normalization per arrow every frame.
- **Concrete Fix**:
  1. Add `layoutChrome(cx, box, ink, chrome, m)` inside `layoutCache` returning `{ header: Range, title?, subtitle?, caption?, legendItems: { x, y, color, label }[] }`, and have `paintChrome(cx, ink, chromeLayout, m)` draw pre-fitted strings with zero `measureText` calls.
  2. Move static box-dependent geometry, colors, formatted strings, and fitted labels into `layoutCache` for all 11 charts above (`squarify` with O(1) incremental `sum`/`min`/`max` in `Treemap`; precomputed cell color/ink/label matrices + strides in `Heatmap`; unit trig tables + fitted axes in `RadarChart`; `xTicks`/`toX`/`toY` in `ScatterChart`; `planeOf`/ticks in `Axes`/`NumberLine`; cell strings in `Matrix`; `heading`/`color`/`ux`/`uy` in `VectorField`; wrapped labels in `FlowDiagram`; fitted labels/values in `Funnel`/`BubbleChart`).
- **Affected Workloads**: All compositions using `Treemap`, `Heatmap`, `RadarChart`, `ScatterChart`, `Funnel`, `BubbleChart`, `Axes`, `NumberLine`, `Matrix`, `ProgressRing`, `FlowDiagram`, `VectorField`, and every chart with a title/subtitle/legend/caption.
- **Determinism & Safety Notes**: 100% bit-identical (`layoutCache` uses `OffscreenCanvas(1,1)` which shares the exact Skia text shaper; ensure `chartFont = ink.font` is set before measuring).

### TSX-26: `blocks.tsx` — Systemic `leave(parent.frame(), duration)` Reactivity Leak, Per-Call `Easing.out(Easing.cubic)` Closures in `ramp()`, & Per-Frame `surface()`/`tint()` Regex Churn
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/blocks.tsx:95-115` (`rgbaOf`, `tint`), `tsx/blocks.tsx:152-192` (`ramp`, `rise`, `pop`, `leave`, `surface`, `textStyle`, `numericStyle`)
  - Applied across 20+ components: `LowerThird` (`L765-797`), `TitleCard` (`L820-862`), `QuoteCard` (`L880-910`), `ListReveal` (`L924-964`), `Countdown` (`L993-1025`), `CallToAction` (`L1044-1081`), `BrowserFrame` (`L1150-1200`), `DeviceShell` (`L1242-1275`), `LaptopFrame` (`L1372-1415`), `Watermark` (`L1678-1695`), `Badge` (`L1740-1765`), `Milestones` (`L1805-1865`), `Comparison` (`L1970-2025`), `StatCard` (`L2095-2150`), `Testimonial` (`L2172-2205`), `SocialPost` (`L2230-2265`), `Chat` (`L2300-2355`), `Notification` (`L2380-2410`), `EndScreen` (`L2435-2490`), `LogoReveal` (`L2515-2560`), `SplitScreen` (`L2585-2625`), `PictureInPicture` (`L2650-2675`), `Marquee` (`L2700`), `Spotlight` (`L2750`), `QrCode` (`L2785`)
- **Exact Mechanism**:
  1. **Unconditional `parent.frame()` subscription on static styles (`L173-176`)**: Nearly every component writes `opacity: leave(parent.frame(), duration)` inside its root `<View>`/`<Canvas>`/`<Image>` `style` object. Even when `durationInFrames` is `undefined` (the default!) — where `leave()` ALWAYS returns `1` — evaluating `parent.frame()` as an argument subscribes the entire reactive `style` object to `parent.frame()`, forcing it to re-run on **every single frame**! This hits static `<Icon>` stars/locks/checks, `TitleCard`, `QuoteCard`, `ListReveal`, `EndScreen`, `LogoReveal`, `SplitScreen`, `Marquee`, `Chat`, `Comparison`, `Cursor`, `Connector`, etc.
  2. **Per-call closure allocation in `ramp()` & `leave()` (`L152-154`, `L173-176`, `L1542`)**:
     ```ts
     function ramp(frame: number, start: number, length: number): number {
       return Easing.out(Easing.cubic)(clamp01((frame - start) / length));
     }
     ```
     `Easing.out(Easing.cubic)` and `Easing.inOut(Easing.cubic)` allocate a **new closure function on every single call** (hundreds of times per frame across `WordFlow`, `ListReveal`, `Milestones`, `TitleCard`, `QuoteCard`, `Chat`, `EndScreen`, etc.)!
  3. **Per-frame `surface()` / `tint()` / `rgbaOf()` regex parsing & `textStyle()` allocations**: Because `style={{ ...surface(theme, ...), opacity: presence(parent.frame(), duration) }}` is compiled into a reactive getter, EVERY frame re-executes `surface()` → `tint()` → `rgbaOf()` (running `HEX`/`RGB` regexes + `Array.from` + `Number.parseInt` + string formatting!) AND `textStyle()` / `numericStyle()` on components whose theme/colors never change!
- **Concrete Fix**:
  1. Hoist `const EASE_OUT_CUBIC = Easing.out(Easing.cubic)` and `const EASE_IN_OUT_CUBIC = Easing.inOut(Easing.cubic)` (or inline `const u = 1 - t; return 1 - u * u * u;`) once at module scope.
  2. Never evaluate `parent.frame()` when `duration === undefined`: use `opacity: duration === undefined ? 1 : leave(parent.frame(), duration)` (or helper `leaveOf(parent.frame, duration)` that checks `duration === undefined` *before* calling `frame()`).
  3. Hoist static `surface(theme, ...)`, `tint(...)`, and `textStyle(...)` objects to `const` locals outside the JSX `return (...)` in every block component so per-frame reactive style updates only compute the 1–2 animated properties (`opacity`/`transform`) with zero regex parsing!
  4. Memoize `rgbaOf` / `tint` in a small bounded Map (or reuse cached `parseColor` from TSX-04).
- **Affected Workloads**: Every composition using any UI block (`TitleCard`, `LowerThird`, `StatCard`, `ListReveal`, `BrowserFrame`, `PhoneFrame`, `Chat`, `Milestones`, `Testimonial`, `SocialPost`, `EndScreen`, `LogoReveal`, `Icon`, etc.).
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-27: `code.tsx` — `CodeTyping` Per-Frame `JSON.stringify(source)` + 7× `graphemes()` Storm, `CodeWindow` Unmemoized `palette()`/`accent()`, & `glyphNodes` Double Width Pass
- **Impact Tier**: **S**
- **Files & Exact Lines**:
  - `tsx/code.tsx:354-396` (`token`, `glyphNodes`), `tsx/code.tsx:850-879` (`CodeTyping`), `tsx/code.tsx:1138-1314` (`CodeWindow`)
- **Exact Mechanism**:
  1. **`CodeTyping` (`L856-879`)**: Reads `frame.frame()` directly inside the outer reactive child closure. On **every single frame** (including idle blinking frames after typing finishes!), it re-runs:
     - `layoutOf("CodeTyping", props)`
     - `codeTokens(source, lang)` → `useKit("code-tokenize", { source, lang }, null)()` which executes **`JSON.stringify(["code-tokenize", { source, lang }])` over the entire source code string on every frame!**
     - **7 separate full `graphemes()` passes** over the source code per frame (`charCount`, `cursorLine`, `clipLines`, `Listing`'s `columnsOf(lineText)`, `wordsOf`, `glyphNodes`, and `token`'s `columnsOf`)!
  2. **`CodeWindow` (`L1138-1314`)**: `palette()`, `accent()`, `windowChrome()`, and `badgeInk()` are unmemoized plain functions. `palette()` (which in `theme="auto"` calls `autoPaletteOf(useTheme())` → 4× `contrastRatio` + `readableInk` + `withAlpha` regex!) is called **4+ times** per mount/update AND `accent()` is called on **every single frame** inside the pulsing status dot `<View style={{ backgroundColor: accent(), opacity: dotPulse() }} />` (`L1293-1294`)!
  3. **`glyphNodes` → `token` double width scan (`L354-395`)**: `glyphNodes` iterates `graphemes(text)` computing exact column widths (`column - runColumn` and `slot`), then calls `token(...)` which calls `columnsOf(text)` — re-running `graphemes(text)` + `columnOf` on every single run/glyph!
- **Concrete Fix**:
  1. In `CodeTyping`, hoist `source`, `layout`, `all = codeTokens(...)`, pre-split token graphemes, and `total` into `computed`s OUTSIDE the frame-reading closure. Compute `state = computed(() => ({ typed, cursor }))` with value equality so unchanged frames (and post-typing non-blink frames) do zero work, and clip directly from pre-split token graphemes.
  2. In `CodeWindow`, wrap `palette`, `accent`, `badgeInk`, and `windowChrome` in `computed()`s; separate static `backgroundColor` from `opacity: dotPulse()` (or memoize `accent` so `dotPulse` does only 1 `Math.sin`).
  3. Pass the already-computed `columns` count from `glyphNodes` directly into `token(layout, left, top, text, columns, color, alpha)` — eliminating the second `graphemes()` pass across `Code`, `CodeMorph`, `CodeTyping`, `Terminal`, and `TerminalReplay`.
- **Affected Workloads**: `<CodeTyping>`, `<CodeWindow>`, `<Code>`, `<CodeMorph>`, `<Terminal>`, `<TerminalReplay>`.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-28: Studio Stage — Double `hover()` Hit-Test Feedback Loop on Every Mousemove, Full-Scene `invert()` Matrix Storm in `hitsAt`, & Unguarded `onLayout` `box.set`
- **Impact Tier**: **S** (Studio interactive stage responsiveness)
- **Files & Exact Lines**:
  - `tsx/native-studio-stage.tsx:167-170` (feedback `effect`), `tsx/native-studio-stage.tsx:188` (`mouseMove`), `tsx/native-studio-stage.tsx:249` (`onLayout`)
  - `tsx/native-studio-stage-gestures.ts:681-738` (`hover`)
  - `tsx/native-studio-stage-geometry.ts:255-295` (`insideOf`, `maskHides`, `hitsAt`, `targetsAt`)
- **Exact Mechanism**:
  1. **Double `hover()` execution on every mousemove (`native-studio-stage.tsx:167-170, 188` + `native-studio-stage-gestures.ts:682`)**: `mouseMove` calls `gestures.hover(locate(e))`, which calls `pointer.set(at)` (new `{ x, y }` object) and runs the full hit-test pipeline. Immediately, the `effect` at `L167` reacts to `gestures.pointer()` changing and calls `untracked(() => gestures.hover(gestures.pointer()))` — **running the entire `hover()` hit-test a second time on every single mousemove**!
  2. **No AABB reject, double `invert(matrix)`, & no early-out in `hitsAt` (`native-studio-stage-geometry.ts:255-295`)**:
     - `hitsAt` allocates `const byId = new Map(drawn.map(...))` on every call (even with 0 groups/masks!).
     - `insideOf` calls `invert(item.matrix)` + 2× `Math.hypot` on every single layer with no cheap AABB reject; when `item.layer.mask !== null`, `maskHides` calls `invert(item.matrix)` a **2nd time** on the same matrix!
     - `hover()` (`L735-737`) calls `targetsAt(drawn(), point, scope())` which hit-tests **every** layer behind the cursor, deduplicates via `new Set`, spreads `[...new Set]`, and then **discards everything except `ids[0]`**!
  3. **Unguarded `onLayout` (`native-studio-stage.tsx:249`)**: `settings.box.set({ width, height })` allocates a new object on every layout callback without checking if `width`/`height` changed, invalidating `placed`, `Checkerboard`, `GridMarks`, `GuideMarks`, `Rulers`, and `SelectionMarks`.
- **Concrete Fix**:
  1. Remove the redundant `gestures.pointer()` feedback loop in `native-studio-stage.tsx:167-170` (or only re-run `hover` on layout/layer/frame/zoom changes, NOT on `pointer()` changes caused by `hover` itself!).
  2. Guard `settings.box.set`: skip if `prev.width === width && prev.height === height`.
  3. Add a fast `topTargetAt(drawn, point, scope)` helper for `hover()` that walks top-to-bottom and returns on the **first** hit (no `hitsAt` array, no `Set`), lazily builds `byId` only when `item.groups.length > 0`, caches/passes `local` from `insideOf` into `maskHides` (eliminating duplicate `invert(matrix)`), and caches inverse/bounds on `StageLayer` inside `stageLayers()`.
- **Affected Workloads**: Native Studio interactive mouse movement, hovering, and selection on multi-layer stages.
- **Determinism & Safety Notes**: 100% identical hover/cursor/selection behavior.

### TSX-29: `player.tsx` — `<Player>`/`<Thumbnail>` Per-Frame `[playerEntry(...)]` Allocation Storm, Eager `CompositionStage` Clock Effect, & `StageView` `onLayout` Churn
- **Impact Tier**: **S** (Interactive `<Player>` / Studio preview playback)
- **Files & Exact Lines**:
  - `tsx/player.tsx:120-128, 255, 276` (`createPlayer` unmemoized `current`/`duration`/`fps`/`span`/`audioState`)
  - `tsx/player.tsx:588-590` (`CompositionStage` eager `createAnimatedValue` + `effect`)
  - `tsx/player.tsx:621-650` (`StageView`), `tsx/player.tsx:761-771` (`Transport`), `tsx/player.tsx:855, 932` (`Player`, `Thumbnail`)
- **Exact Mechanism**:
  1. **Per-frame `[playerEntry(...)]` allocation storm (`L855`, `L932`, `L120-128`)**: `<Player>` and `<Thumbnail>` pass `entries: () => [playerEntry(...)]`, while `current` is an unmemoized plain function called by `duration()`, `fps()`, `span()`, `resolvedSrc()`, `hasAudio()`, `audioState()`, and `StageView` (6×!). Every single playback tick calls `fps()`, `span()` → `duration()` → `current()`, and `Transport` reads `s.duration()`, `s.fps()`, `s.audioState()` — allocating **4–8 fresh `[playerEntry(...)]` arrays & `CompositionEntry` objects on every single frame**!
  2. **Eager `AnimatedValue` + per-frame `effect` in `CompositionStage` (`L588-590`)**: Unconditionally creates a native `AnimatedValue` and registers `effect(() => clock.set(props.frame()))` (which fires on every playback/scrub frame) even when the composition never calls `useAnimatedFrame()` (same gap as TSX-16, but in `player.tsx`!).
  3. **Unguarded `StageView` `onLayout` & 3× `fit()` (`L624-640`)**: `box.set({ width, height })` has no equality guard; `fit()` is unmemoized and called 3× in style (`left`, `top`, `scale`).
  4. **`Transport` double `audioReadout(s)` (`L761-771`)**: Called twice per render, and `audioState()` (`L255`) reads `frame() > 0` when paused, re-evaluating on every paused scrub frame.
- **Concrete Fix**:
  1. Memoize `entries` in `<Player>`/`<Thumbnail>` and make `current`, `duration`, `fps`, `span` `computed`s in `createPlayer` (with equality check on `span`).
  2. Make `info.animated` in `CompositionStage` a lazy getter that only allocates `createAnimatedValue` + `effect(() => clock.set(props.frame()))` on first access.
  3. Guard `StageView`'s `box.set` by `width`/`height` equality and wrap `fit` in `computed()`. Memoize `audioReadout` in `Transport`.
- **Affected Workloads**: `<Player>`, `<Thumbnail>`, `previewWindow`, and Studio `StagePicture` (which mounts `<CompositionStage>`).
- **Determinism & Safety Notes**: 100% identical interactive playback; lazy `clock` initializes from `untracked(props.frame)` on first read.

---

## TIER A — High-Impact Subsystem, Algorithmic & Studio Drag/Scrub Bottlenecks

### TSX-30: `geo.tsx` — Uncached Per-Frame `measureText`/`fitLabel`/`ellipsize`/`cubic`/O(N²) Occlusion Across All Diagrams & Map Overlays
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/geo.tsx:1606-1645` (`MapRoute`), `tsx/geo.tsx:1705-1748` (`MapPin`), `tsx/geo.tsx:1780-1799` (`MapLabel`)
  - `tsx/geo.tsx:2472` (`FlowChart`), `tsx/geo.tsx:2554-2572` (`OrgChart`), `tsx/geo.tsx:2708-2745` (`MindMap`), `tsx/geo.tsx:3237` (`Gantt`), `tsx/geo.tsx:3299-3365` (`VennDiagram`), `tsx/geo.tsx:3418` (`Pyramid`), `tsx/geo.tsx:3540-3589` (`Isometric`)
- **Exact Mechanism**:
  1. **`VennDiagram` (`L3299-3365`)**: Every frame calls `fitLabel` (looping font sizes 26→16 with `wrapLines` + `measureOf` = **10–40 Skia `measureText` IPCs per set/frame**!), `ellipsize` (multiple `measureText`s per item/frame), `withAlpha`, AND `anchorOf(mask)` **scanning all 3,721 (`61×61`) grid samples on every frame** for every region!
  2. **`MapPin` (`L1705-1748`) & `MapLabel` (`L1780-1799`)**: Every frame calls `cx.measureText(...)` (Skia IPC!), `withAlpha(...)`, and `MapPin` runs a 25-step `Math.cos`/`Math.sin` shadow ellipse polygon loop every frame.
  3. **`MapRoute` (`L1606-1645`)**: Every frame slices `all.slice(0, index + 1)` (copying up to 20,000 `MapPoint`s for GPX tracks!) and rebuilds the entire background route path via `strokePoints(cx, all, ...)` instead of caching a `Path2D` per camera.
  4. **`Isometric` (`L3540-3589`)**: Every frame re-projects and allocates 4-point arrays for all static floor tiles, recomputes `mix()` twice per bar, and runs an **O(N²) `order.slice(rank + 1).some(... insideQuad ...)` occlusion test** per labeled bar on every frame even though `shapes` and `anchor` are 100% static!
  5. **`MindMap` (`L2708-2745`)**, **`OrgChart` (`L2554-2572`)**, **`FlowChart` (`L2472`)**, **`Pyramid` (`L3418`)**, **`Gantt` (`L3237`)**: Every frame recomputes `cubic(..., 24)` (25 `{x,y}` allocs/edge) + `inkOn()` (`Math.pow` luminance) in `MindMap`; 4-point path + `Math.hypot` edge lengths in `OrgChart`; `measureOf` for every edge label in `FlowChart`; `ellipsize` + `colorOrOf` regex in `Pyramid`; `withAlpha` per task in `Gantt`.
- **Concrete Fix**:
  1. Cache static measured widths/fitted labels, precomputed region anchors (`VennDiagram`), occluded-label flags + precomputed tile `Path2D` + bar shades (`Isometric`), edge curves + `inkOn` colors (`MindMap`), edge polylines + total lengths (`OrgChart`), label widths (`MapPin`/`MapLabel`/`FlowChart`), and pre-ellipsized descriptions + validated colors (`Pyramid`) on first draw / mount.
  2. In `MapRoute`, pass `(all, index, tip)` to `strokePoints` (zero `.slice()` copy) and cache the full background route as a `Path2D` keyed by camera.
  3. In `MapPin`, precompute unit 25-vertex ellipse offsets (or `cx.ellipse`).
- **Affected Workloads**: `<VennDiagram>`, `<Isometric>`, `<MindMap>`, `<OrgChart>`, `<FlowChart>`, `<Pyramid>`, `<Gantt>`, `<MapPin>`, `<MapLabel>`, `<MapRoute>`.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-31: `charts.tsx` — `PlaneTransform` 1,604 Separate Draw Calls/Frame, `ImplicitPlot` Per-Frame Re-Emission, `paintCurve` Per-Frame `Math.sqrt` Re-Integration, & Mount Hotspots
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/charts.tsx:898-922` (`totalSpan`, `prefixOf`, `revealed`), `tsx/charts.tsx:2399-2475` (`hasRoom`, `spiralSpot`), `tsx/charts.tsx:2540-2610` (`packCircles`), `tsx/charts.tsx:2902-2930` (`paintPlane`), `tsx/charts.tsx:3724-3754` (`AreaBetween` `breaks`), `tsx/charts.tsx:3835-3940` (`traceLevels`, `ImplicitPlot`), `tsx/charts.tsx:4054-4099` (`PlaneTransform`)
- **Exact Mechanism**:
  1. **`PlaneTransform` (`L4066-4076`)**: Emits `4 * (2 * reach + 1)` **separate `strokeLine()` (`beginPath`+`stroke`) calls per frame** (260 calls at default `extent=4`, up to **1,604 separate Skia stroke draw calls/frame** at `extent=50`!), allocating 4 `{x,y}` `Point` objects per line (1,040–6,416 objects/frame).
  2. **`ImplicitPlot` (`L3835-3940`)**: `draw` loops all marching-squares segments (thousands of segments at `cells=256..512`) calling `cx.moveTo`/`cx.lineTo` on **every frame** instead of caching one `Path2D` per level in `layoutCache`! At mount, `traceLevels` also allocates 4 arrays + 7 closures per active cell.
  3. **`paintPlane` (`L2902-2930`)**: Calls `tickText(tick, ...)` (`formatNumber` regex) per tick per frame and draws each grid line with a separate `strokeLine` call instead of batching all grid lines into 1 `beginPath()` + `stroke()`.
  4. **`paintCurve` / `revealed` (`L898-922`, `L2968-2976`)**: `FunctionPlot`, `ParametricPlot`, `AreaBetween`, and `AngleMarker` call `revealed(run, progress, span)` every frame — recomputing `totalSpan(run, span)` (O(N) `Math.sqrt` calls) AND allocating a new `Point[]` slice even when `progress >= 1`!
  5. **Mount-time hotspots**: `WordCloud`'s `spiralSpot` (`L2465`) uses linear `placed.findIndex` instead of binary search + re-reduces `tallest` on every word, and `hasRoom` allocates `[area.left, ...placed.map(...)]` per word; `BubbleChart`'s `packCircles` (`L2559`) reallocates all `near` adjacency arrays (`near.map(list => list.filter(...))` = up to 40,000 array allocs); `AreaBetween` (`L3724-3754`) invokes `breaks()` → `sampleCurve` allocating arrays & evaluating midpoints on every sample interval even when consecutive points are nearby.
- **Concrete Fix**:
  1. In `PlaneTransform`, batch all static grid lines into one cached `Path2D`, batch all bent non-zero grid lines into a single `cx.beginPath()`/`cx.stroke()` using scalar `(x0, y0, x1, y1)` math (no `{x, y}` allocs), and draw the 2 zero-axes separately (1,604 draw calls → 4!).
  2. In `ImplicitPlot`, build one `Path2D` per contour level inside `layoutCache` and call `cx.stroke(curve.path)` per frame; inline scalar edge crossings in `traceLevels`.
  3. In `paintPlane`, pre-format tick strings in `planeOf` (`layoutCache`) and batch all X+Y grid lines into one `beginPath()` + `stroke()`.
  4. Precompute cumulative `spans: Float64Array` per run in `layoutCache` and return `run` directly when `progress >= 1` (plus binary search for partial reveal).
  5. In `spiralSpot`, maintain `tallest` incrementally and binary-search insertion index; in `packCircles`, compact `near[at]` in place; in `AreaBetween`, check `Math.hypot(dx, dy) > jump` before calling `breaks()`.
- **Affected Workloads**: `<PlaneTransform>`, `<ImplicitPlot>`, `<FunctionPlot>`, `<ParametricPlot>`, `<AreaBetween>`, `<AngleMarker>`, `<WordCloud>`, `<BubbleChart>`, `<Axes>`.
- **Determinism & Safety Notes**: 100% bit-identical (note: in `PlaneTransform`, batching identical-color non-zero grid lines preserves draw order relative to zero axes if zero axes are drawn right after non-zero grid lines — verify zero-axis overlap visually/bit-identically if `color === zero`, or keep two passes: grid then zero axes).

### TSX-32: `blocks.tsx` — `Chat` Per-Frame `<Each>` Churn, `cursorZoom` Per-Frame Re-Validation/Sort, `QrCode` 42K-Slice `penaltyOf`, & Duplicate Block Eval
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/blocks.tsx:582-624, 2781-2800` (`lineScore`, `penaltyOf`, `QrCode`)
  - `tsx/blocks.tsx:714-738` (`Icon`), `tsx/blocks.tsx:993-1020` (`Countdown`), `tsx/blocks.tsx:1566-1600` (`cursorZoom`), `tsx/blocks.tsx:1630-1660` (`Connector`), `tsx/blocks.tsx:1970-1988` (`Comparison`), `tsx/blocks.tsx:2289-2360` (`Chat`), `tsx/blocks.tsx:2597-2615` (`SplitScreen`), `tsx/blocks.tsx:2696-2728` (`Marquee`)
- **Exact Mechanism**:
  1. **`Chat` (`L2289-2360`)**: `shown = () => schedule.filter(...)` allocates a **brand-new array on every single frame** into `<Each of={shown()}>`, even across the ~39/40 frames where no new message appears! `typingNow()` scans `schedule.find(...)` every frame, and every visible message re-computes `tint()`, `ramp()`, `rise()` (`spring()`), and `textStyle()` every frame.
  2. **`cursorZoom` (`L1566-1600`)**: Called per-frame in user compositions; on **every frame** it re-runs `validatePath()` over the entire path, `.map().sort()`s all `clicks`, and recomputes `positionAt(path, click)` for every click!
  3. **`QrCode` (`L582-624`, `L2781-2800`)**: At mount, `lineScore` runs `line.slice(start, start + 11)` + 2× `.every()` × 8 masks × 2*size lines = **~42,864 array slices + 85,728 closures** for version 10; `draw` calls `context.rect(...)` ~1,500× instead of caching one `Path2D` (or merging horizontal dark runs).
  4. **Duplicate per-frame evaluations**: `SplitScreen` calls `offset()` → `rise()` (`spring()`) **2×/frame**; `Comparison` calls `splitAt()` (user callback!) **2×/frame**; `Countdown` calls `sweep()` **2×/frame**; `Icon` calls `progress()` **3×/frame**; `WordFlow` ("fade"), `TitleCard`, `QuoteCard`, `EndScreen`, `Milestones` call `ramp()` **2×/element/frame**; `Connector` allocates 48 `{x,y}` curve objects every frame even after `progress === 1`; `Marquee` allocates 2 `createLinearGradient`s and draws off-screen items every frame.
- **Concrete Fix**:
  1. In `Chat`, memoize `shownCount = computed(...)` and slice/return a stable array reference only when `shownCount()` changes; memoize `typingNow` in a `computed` and hoist static `tint`/`textStyle`.
  2. In `cursorZoom`, `WeakMap`-cache validated `path` and `(path, clicks)` sorted click frames + precomputed click positions (guarded by array length).
  3. In `lineScore`, compare indices directly (`line[start + k] === pattern[k]`) with zero `.slice()` or closures (and avoid building `columns` matrix); cache `QrCode`'s `Path2D` once per `(width, modules)`.
  4. Memoize `offset`, `splitAt`, `sweep`, `progress`, and per-word `ramp` in `computed`s / local `const`s; precompute `Connector`'s 48-point `Path2D` for `progress === 1` and use scalar coords while animating; cull off-screen items in `Marquee` (`x + w < 0 || x > canvas.width`).
- **Affected Workloads**: `<Chat>`, `cursorZoom`, `<QrCode>`, `<SplitScreen>`, `<Comparison>`, `<Countdown>`, `<Connector>`, `<Marquee>`, `<Icon>`, `<WordFlow>`.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-33: `motion.ts` — Heavy Procedural Math & Geometry Allocation/Algorithmic Bottlenecks (`attractorPoints`, `spaceColonization`, `lSystem`, `differentialGrowth`, `blobPaths`, `marchingSquares`, `voronoiCells`, `nearPairs`, `hilbertKey`, `easeFromPath`)
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/motion.ts:183-201` (`nearPairs`), `tsx/motion.ts:442-546` (`marchingSquares`, `blobPaths`), `tsx/motion.ts:579-667` (`mayCut`, `clipCell`, `cellsOf`), `tsx/motion.ts:750-807` (`attractorStep`, `attractorPoints`), `tsx/motion.ts:825-885` (`lSystem`), `tsx/motion.ts:950-1015` (`spaceColonization`), `tsx/motion.ts:1022-1145` (`relax`, `differentialGrowth`, `hilbertKey`), `tsx/motion.ts:1158-1197` (`easeFromPath`)
- **Exact Mechanism**:
  1. **`attractorPoints` (`L766-805`)**: Lorenz RK4 allocates **8 transient `{x,y,z}` objects per step** × up to 200,000 steps = **1.6M wasted heap allocations**!
  2. **`spaceColonization` (`L950-1015`)**: Every `add(tip)` (up to 20,000 wood nodes) scans ALL `living` attractors (up to 2,000) = **up to 40M iterations**; every round (up to 2,000) allocates a `Map`, spreads & sorts `[...pulls.keys()]`, and allocates closures.
  3. **`lSystem` (`L846-885`)**: Up to 500,000 symbols rewritten via char-by-char `next += ...` with UTF-16 iterator overhead; turtle loop clones `{ ...turtle, ... }` on **every single symbol** (up to 500K object clones!) and recomputes `Math.cos`/`Math.sin` on every `F`/`G` even when `heading` didn't change.
  4. **`differentialGrowth` (`L1022-1122`)**: `relax()` allocates 5 TypedArrays + `around` + `points.map` on **every iteration** (up to 600×) and computes every neighbor pair `(i, other)` **twice** (2× `Math.sqrt` calls!).
  5. **`blobPaths` & `marchingSquares` (`L442-546`)**: `blobPaths` runs `balls.reduce(...)` recomputing `ball.radius * ball.radius` on every grid cell (up to 250K × N multiplies) and scans all 250K cells just to zero the 4 border edges (`2*(rows+cols)`); `marchingSquares` allocates 4 arrays per active cell and spreads `[...next.keys()]` twice.
  6. **`nearPairs` (`L195-198`)**: Runs `Math.sqrt(dx*dx + dy*dy)` BEFORE rejecting `Math.abs(dy) > maxDistance` or `dx*dx + dy*dy > maxDistSq`!
  7. **`hilbertKey` (`L1124-1140`)**: Destructuring swap `[x, y] = [y, x]` inside 16-iter loop × 2 × up to 5,000 points = **up to 160K array allocations** + float `size /= 2` instead of `size >>>= 1`.
  8. **`easeFromPath` (`L1158-1197`)**: Allocates `[a, b, c, e]` 4-element array on every Bezier sample (256 × curves) and lacks memoization by path string `d`.
  9. **`voronoiCells` / `cellsOf` (`L579-667`)**: `clipCell` uses `.forEach` + `% cell.length` and reallocates `Corner[]` on every clip; `mayCut` recomputes `Math.hypot(x - middle.x, y - middle.y)` for every cell corner against every block.
- **Concrete Fix**:
  1. Inline scalar RK4 variables in `attractorStep("lorenz")` (1.6M → 200K allocs).
  2. In `spaceColonization`, replace per-round `Map`+sort with preallocated `Float64Array`/`Int32Array` accumulators and track active pulling node indices; optionally index attractors in a uniform grid for bounded-radius kill/nearest updates (exact same result, dramatic speedup).
  3. In `lSystem`, use index-based `word.charCodeAt(i)` + chunked array join; mutate scalar `tx, ty, heading, cosH, sinH` (updating `cosH`/`sinH` only on `+`/`-`/`|`/`]`) and push `[tx, ty, heading]` tuples only on `[`.
  4. In `differentialGrowth`, reuse `relax()` TypedArrays across iterations and compute each pair `(i < other)` once, applying symmetric `+push` / `-push` (2× fewer `Math.sqrt`s).
  5. In `blobPaths`, precompute `r2[b] = ball.radius * ball.radius` in a `Float64Array` + plain `for` loop, and zero only the 4 border edges in O(rows + cols).
  6. In `nearPairs`, reject `Math.abs(dy) > maxDistance || dx*dx + dy*dy > maxDistSq` before `Math.sqrt`.
  7. In `hilbertKey`, use `const tmp = x; x = y; y = tmp;` and `size >>>= 1`.
  8. In `easeFromPath`, use scalar locals (no `[a, b, c, e]` array) and cache returned `EasingFunction` by `d` in a bounded Map.
- **Affected Workloads**: Generative art / procedural motion compositions (`attractorPoints`, `spaceColonization`, `lSystem`, `differentialGrowth`, `blobPaths`, `contourLines`, `voronoiCells`, `delaunayEdges`, `nearPairs`, `formation`, `easeFromPath`, `pathPlaces`).
- **Determinism & Safety Notes**: Scalar inlining, `nearPairs` pre-check, `hilbertKey` swap, `blobPaths` border loop, `lSystem` cached `cos`/`sin`, and `easeFromPath` cache are **100% bit-identical**. Note for `differentialGrowth`: adding symmetric forces in `(i < other)` order can change floating-point summation order by 1 ULP over 600 chaotic iterations — so keep exact accumulation order for `relax()` if strict bit-identity of `differentialGrowth` snapshots is required (reusing the 5 TypedArrays and eliminating closure/map overhead is 100% bit-identical!).

### TSX-34: `text.tsx` & `text-layout.ts` — Unaudited Text Components (`NumberWheel`, `RollingText`, `Typewriter`, `HighlightText`, `UnderlineText`, `TextBox`, `GradientText`, `Counter`, `TextPath`)
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/text.tsx:464-500` (`Typewriter`), `tsx/text.tsx:522-538` (`Counter`), `tsx/text.tsx:557-616` (`NumberWheel`), `tsx/text.tsx:825-896` (`GradientText`, `HighlightText`), `tsx/text.tsx:961-1065` (`TextBox`, `UnderlineText`), `tsx/text.tsx:1070-1120` (`RollingText`), `tsx/text.tsx:1150-1198` (`TextPath`)
  - `tsx/text-layout.ts:127-146` (`canvasFamily`, `setCanvasFont`)
- **Exact Mechanism**:
  1. **`NumberWheel` (`L581-607`)**: Unmemoized `scaledAt()` runs `scaledRange()` + `interpolate()` **once per digit column** (e.g., 7×/frame for 1,000,000!), and `digitStyle()` re-allocates `textStyle(painted())` 11× per digit column.
  2. **`RollingText` (`L1070-1120`)**: Every character calls `slot()` (`placedStyle({ ...unit, x: 0, y: 0 }, font())` = 4 allocs) **2×/frame** + `progressAt(index)` **3×/frame** — even on the ~80% of frames where `progressAt(index)` is already `0` or `1`!
  3. **`Typewriter` (`L488-493`)**: Every single character in the string re-evaluates `{ ...placedStyle(unit, painted()), opacity: frame() >= ... ? 1 : 0 }` on **every frame** (200 chars × 180 frames = 36,000 style rebuilds when only 1 char changes per frame!).
  4. **`HighlightText` (`L876, 890`) & `UnderlineText` (`L1044, 1048`)**: Call `inked(layout())` twice, and re-evaluate `easeOutCubic(...)` + rebuild style objects for every word on every frame even after reveal completes.
  5. **`TextBox` (`L1005`)**: Parses SVG outline strings via `new Path2D(outline)` inside `Canvas` `draw` instead of caching `Path2D` inside `shape` `computed`.
  6. **`GradientText` (`L825-859`)**: On animated `shift !== 0`, every frame recomputes `radians`/`dx`/`dy`/`span`, `colorsOf()`, and calls `setCanvasFont()` (which splits `fontVariant`, splits `fontFamily`, and runs regex `/^["'].*["']$/` on every frame!).
  7. **`TextPath` (`L1155-1197`)**: Calls `revealed()` (invoking `props.progress()`, `unitInterval`, `track().length`) **N times per frame** (once per character!) and runs separate `pointAtLength` + `tangentAtLength` per char.
  8. **`Counter` (`L534-537`)**: Re-allocates `[delay, delay+duration]`, `[from(), to()]`, `{ easing, extrapolate... }`, and runs regex `formatCount` even after clamping past `delay + duration`.
- **Concrete Fix**:
  1. Wrap `scaledAt`, `revealed`, per-unit `progressAt` / `visible`, and `inked(layout())` in `computed()`s; cache static `textStyle`/`placedStyle` when `props.color` is static.
  2. Pre-build `Path2D`s inside `TextBox`'s `shape` `computed`.
  3. Cache formatted canvas font string (`setCanvasFont`) on `Font` or in a small Map; hoist `dx`/`dy`/`span` outside `GradientText`'s `draw`.
  4. Memoize `Counter`'s clamped output value in a `computed` so post-end frames skip `formatCount` regexes.
- **Affected Workloads**: `<NumberWheel>`, `<RollingText>`, `<Typewriter>`, `<HighlightText>`, `<UnderlineText>`, `<TextBox>`, `<GradientText>`, `<TextPath>`, `<Counter>`.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-35: `timeline.ts` — Per-Frame Double-`Map` Lookups, Color Tween 4-Alloc Storm, Uncollapsed Native `interpolate` LUT, & Sequential Segment Hint
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/timeline.ts:145-152` (`isColor`), `tsx/timeline.ts:242-276` (`valueIn`, `readLane`), `tsx/timeline.ts:658-688` (`readAt`, `animatedValue`), `tsx/timeline.ts:698-717` (`useTimeline`)
- **Exact Mechanism**:
  1. **`useTimeline` per-frame double `Map` lookup (`L708`)**: `entry[prop] = () => timeline.at(track, prop, context.frame())` calls `readAt` → `laneAt(compiled.lanes, track, prop)` performing **two `Map.get` lookups** on every property read on every frame, even though `useTimeline` already owns the exact `Lane` reference!
  2. **Color tween per-frame allocation storm (`L251-253`)**: Every frame of a color tween allocates `[segment.start, finish]`, `[String(segment.from), String(segment.to)]`, an options object `{ easing: ... }`, AND a fresh easing wrapper closure `(p) => checkEased(...)` — defeating `interpolateColors` caches and allocating 4 objects/frame/property.
  3. **`animatedValue` bloated native LUT (`L669-688`)**: Evaluates `timeline.at(...)` for every single frame `0..duration` (e.g., 1,800 frames) doing 1,800 double-Map lookups + binary searches and sends a 1,800-point `inputRange`/`outputRange` table to NSH's native `AnimatedNode.interpolate` even for long static holds or linear segments!
  4. **`readLane` (`L257-276`)**: Always binary-searches `lane.segments` even during sequential monotonic playback (`frame = 0, 1, 2, ...`).
  5. **`isColor` (`L145-152`)**: Validates compile-time colors by running a full `interpolateColors(0, [0, 1], [text, text])` inside `try/catch` instead of `parseColor`.
- **Concrete Fix**:
  1. In `useTimeline`, close directly over the compiled `Lane` (`() => readLane(lane, context.frame())`, and `() => lane.initial` when `lane.segments.length === 0`).
  2. Cache `[segment.start, finish]`, `[String(segment.from), String(segment.to)]`, and the checked easing options object lazily on color `Segment`s.
  3. Collapse consecutive flat-hold interior points (`out[i-1] === out[i] && out[i] === out[i+1]`) in `animatedValue` while reading `readLane(lane, frame)` directly (preserving exact piecewise-linear values at every frame with dramatically smaller native `interpolate` arrays).
  4. Add a 1-slot `lastIndex` hint on `Lane` in `readLane` (check `segments[last]` / `segments[last + 1]` in O(1) before binary search).
  5. Validate colors in `isColor` via `parseColor` (TSX-04).
- **Affected Workloads**: All compositions using `makeTimeline` / `useTimeline` / `track.animated(...)`.
- **Determinism & Safety Notes**: 100% bit-identical (`out[i-1] === out[i] === out[i+1]` flat-hold collapse produces identical floats at every integer AND fractional subframe!).

### TSX-36: `svg-paint.ts`, `svg.ts`, `svg-css.ts` — `paintShape` Per-Frame Curve/Gradient Rebuilds, O(N×M) CSS Matching, & Primitive `parsePath` Round-Trips
- **Impact Tier**: **A**
- **Files & Exact Lines**:
  - `tsx/svg-paint.ts:46-88, 120-168` (`paintShape`, `spreadOut`, `linearInk`, `radialInk`)
  - `tsx/svg-css.ts:110-144` (`matchesCompound`, `declaredOn`)
  - `tsx/svg.ts:285-395` (`styleOf`), `tsx/svg.ts:790-885` (`geometryOf`, `commandsOf`, `rectPath`, `numbersOf`)
- **Exact Mechanism**:
  1. **`paintShape` (`svg-paint.ts:46-88`)**: Called on **every frame** of `<Svg draw={...}>` for non-plain SVGs (`shapes.tsx:450`). On every frame it:
     - Re-emits every curve of `clip.data` and `shape.data` via `emitPath()` instead of caching `Path2D`s for clips and `progress >= 1` shapes.
     - Re-runs `spreadOut(gradient, shape.data)` (`inverse()`, `pathBounds()` walking all curves, stop array reconstruction) + `fadedColor()` (`parseColor` regex!) + `cx.createLinearGradient`/`createRadialGradient` on **every frame**!
     - Allocates `[...shape.dash]` even when `shape.dash.length === 0`.
  2. **`declaredOn` (`svg-css.ts:110-144`)**: For **every XML node** in an SVG, even when `sheet.length === 0` and the node has no `style` attribute (>90% of nodes), allocates `matched[]`, `inline[]`, `cascade[]`, and `new Map()`. When `sheet.length > 0`, `matchesCompound` re-splits `node.attributes.get("class")` via `/\s+/` on **every single rule** (O(N × M) regex splits!).
  3. **`styleOf` (`svg.ts:291-304`)**: Allocates `[...declared.keys()].some(...)` and `[...declared].filter(...)` on every XML node.
  4. **Primitive shape string→`parsePath` round-trip (`svg.ts:805-855`)**: `<rect>`, `<circle>`, `<ellipse>`, `<line>`, `<polyline>`, `<polygon>` format SVG `d` strings (including `pairs.join(" L ")` for huge polygons!) and immediately pass them to `parsePath()` — thrashing the 256-entry `parsedCache`.
  5. **Double-pass `numbersOf` (`svg.ts:878-883`)**: Runs two full-string regex passes (`match` + `replace` + `replace`) over every `points`/`viewBox`/`transform` attribute.
- **Concrete Fix**:
  1. In `svg-paint.ts`, lazily cache `Path2D`s for `clip.data` and `shape.data` (using WeakMap keyed by `PathData`), precompute `spreadOut(gradient, shape.data)` + pre-faded stop colors once in `mapShape` (when gradient is placed), and avoid `[...shape.dash]` allocation when empty (reuse a single `EMPTY_DASH = []`).
  2. In `svg-css.ts`, return a shared `EMPTY_DECLARATIONS` Map when `sheet.length === 0 && !node.attributes.has("style")`; split `class` once per node (not per rule) and index rules by tag/id/class when `sheet.length > 8`.
  3. In `svg.ts`, construct `PathData` directly (`lineCurve`/`cubicCurve`) for `rect`/`line`/`polyline`/`polygon` (skipping string formatting + `parsePath`), scan `declared` with `for (const [k] of declared)` (no array spreads), and parse `numbersOf` in a single sticky regex pass (`lastIndex` scan verifying no non-whitespace/comma gaps).
- **Affected Workloads**: `<Svg>` / `<Svg draw={...}>` with multi-shape, styled, or gradient SVGs.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-37: Studio Stage Overlays — Per-Mousemove `railsOf` Snap Rebuild, `Grips`/`Distance` Redundant Trig, `Checkerboard` 16K–64K Rects, & `Rulers` Per-Frame Redraw
- **Impact Tier**: **A** (Studio stage drag/pan/zoom/playback)
- **Files & Exact Lines**:
  - `tsx/native-studio-stage-snap.ts:32-105, 140-198` (`railsOf`, `linesMet`, `gapsTo`, `snapAxis`, `edgeAxis`)
  - `tsx/native-studio-stage-gizmo.tsx:100-137, 316-345` (`Grips`, `MaskOutline`, `Distance`)
  - `tsx/native-studio-stage-guides.tsx:37-61` (`Checkerboard`), `tsx/native-studio-stage-guides.tsx:194-250` (`Rulers`)
- **Exact Mechanism**:
  1. **`native-studio-stage-snap.ts`**: During move/resize drag, `scene` is static for the entire gesture, yet every mousemove rebuilds `railsOf(scene, true/false)` (allocating `6 + G + 3*N` objects + 3 arrays per axis), runs `[...out.values()].find(...)` inside the loop in `linesMet`, and runs a 5-stage `.filter().map().map().filter().sort()[0]` chain in `gapsTo` only to take `slice(0, 1)`.
  2. **`Checkerboard` (`native-studio-stage-guides.tsx:37-61`)**: Builds a single Skia path containing **16,200 to 64,800 `cx.rect(x, y, 8, 8)` subpaths** on every pan/zoom/resize frame!
  3. **`Rulers` (`native-studio-stage-guides.tsx:194-250`)**: `span` calls `selectionBounds(selectedOnStage(store).map(boundsOf))` with no equality check — because `selectedOnStage` reads `store.player.frame()`, **every playback frame** returns a brand-new `LayerBounds` object, forcing both `ruler-x` and `ruler-y` `<Canvas>`es to redraw all ticks and rotated text labels on every playback frame even for static layers!
  4. **`Grips`, `MaskOutline`, `Distance` (`native-studio-stage-gizmo.tsx`)**: `Grips` runs `turn()` (`quadOf` with 5 trig ops) **8×** (once per handle) and `stem()` **3×**; `MaskOutline` calls `style()` (`quadOf`) **3×**; `Distance` calls `ends()` **5×** per distance indicator on every drag mousemove!
- **Concrete Fix**:
  1. Precompute and sort `railsX`/`railsY` once inside `sceneFor()` at drag start (allowing O(log N) binary search in `nearest()` and eliminating per-mousemove rail allocations); replace `[...out.values()].find(...)` in `linesMet` with direct array scan and replace `gapsTo`'s chained arrays with a single min-tracking loop.
  2. In `Checkerboard`, cache a `Path2D` or draw using a 16×16 repeating canvas pattern / offscreen tile (or step-merge/cache by `(width, height, offset % 16)`).
  3. Add structural equality `(a?.left === b?.left && a?.top === b?.top && a?.right === b?.right && a?.bottom === b?.bottom)` on `Rulers`' `span` `computed`.
  4. Wrap `turn`, `stem`, `MaskOutline`'s `style`, and `Distance`'s `ends` in `computed()`s.
- **Affected Workloads**: Native Studio stage dragging, panning, zooming, and playback with rulers/checkerboard/selection visible.
- **Determinism & Safety Notes**: 100% identical visual output.

### TSX-38: Studio Timeline — Hover Full-Clip `<Canvas>` Redraw, `drawWave`/`drawFilm` Per-2px Chunk Lookup Storm, `replayed` Per-Mousemove `JSON.stringify`, & `Marker` O(M²)
- **Impact Tier**: **A** (Studio timeline scroll/zoom/hover/drag)
- **Files & Exact Lines**:
  - `tsx/native-studio-timeline-clips.tsx:50-85` (`LayerLane` `active` → `drawClip`)
  - `tsx/native-studio-timeline-art.ts:62-135, 201-209` (`filmAt`, `drawFilm`, `peakAt`, `drawWave`, `drawTicks`)
  - `tsx/native-studio-timeline-drag.ts:138-167` (`replayed`)
  - `tsx/native-studio-timeline-ruler.tsx:106-111, 148-151` (`Ruler`, `Marker`)
- **Exact Mechanism**:
  1. **Hover triggers full `<Canvas>` clip redraw (`native-studio-timeline-clips.tsx:51, 82`)**: Passing `active()` (`selected() || hovered() === id`) into `drawClip` forces a full `<Canvas>` redraw (filmstrip + waveform + fades + cues + ticks!) on every mouse-hover change — solely to adjust volume-line opacity from `80` to `d9`, even on clips that have NO volume line!
  2. **`drawWave` / `drawFilm` per-column string/Map storm (`native-studio-timeline-art.ts:62-69, 100-135`)**: For every 2px column across every visible audio/video clip (thousands of columns per scroll/zoom frame!), `peakAt()` loops `LEVELS` allocating `` `peaks/${path}/${chunk}/${index}` `` template strings and probing `tl.strips.loaded(...)` even though 256+ consecutive columns hit the exact same chunk! Same pattern in `filmAt()`.
  3. **`replayed` per-mousemove `JSON.stringify(step.actions)` (`native-studio-timeline-drag.ts:147`)**: Every clip drag, trim, slip, fade, volume, transition, keyframe, and marker drag serializes the entire action payload array with `JSON.stringify` on every mousemove solely for dedupe!
  4. **`Marker` O(M²) room scan (`native-studio-timeline-ruler.tsx:148-151`)**: Every marker computes `Math.min(...markers.filter(...).map(...))` across all markers (called 2× per marker!), even though `store.markers()` is already sorted by `frame`!
  5. **`drawTicks` (`native-studio-timeline-art.ts:201-209`)**: Issues a separate `beginPath()` + `cx.fill()` for every keyframe diamond instead of batching all diamonds into one path.
- **Concrete Fix**:
  1. Only read `active()` inside `drawClip` when `hasVolumeLine(layer, height, bands)` is true (skipping hover canvas redraws for all text/shape/image/compact/caption clips!).
  2. Cache the last `(chunkIndex, peaksArray)` / `(sheetIndex, sheet)` inside `drawWave` and `drawFilm` across consecutive columns (256× fewer string allocations and Map lookups!).
  3. Replace `JSON.stringify(step.actions)` in `replayed` with `sameData(step.actions, actions)` (zero string allocation!).
  4. In `Marker`, binary-search `store.markers()` for the next marker (O(log M) vs O(M²)) and memoize `room` in a `computed`.
  5. Batch all diamonds in `drawTicks` into one `cx.beginPath()` + one `cx.fill()`.
- **Affected Workloads**: Native Studio timeline hovering, scrolling, zooming, dragging clips/keyframes, and marker-heavy timelines.
- **Determinism & Safety Notes**: 100% identical visual & interaction behavior.

### TSX-39: `native-studio-sidecar.ts` — Double `serializeNewFields` Pass on Every Save, Multi-MB `JSON.stringify` + Iterator `utf8Length` Stall, & `without()` Churn
- **Impact Tier**: **A** (Studio save/autosave/load latency)
- **Files & Exact Lines**:
  - `tsx/native-studio-sidecar.ts:226-228` (`without`), `tsx/native-studio-sidecar.ts:350-382` (`isPlainLayer`, `isPlainDocument`, `serializeStudioSidecar`), `tsx/native-studio-sidecar.ts:388-416` (`utf8Length`, `documentTooLarge`, `sidecarTooLarge`), `tsx/native-studio-sidecar.ts:1230-1232` (`sidecarSteps`)
- **Exact Mechanism**:
  1. **Double serialization of every layer on every save (`L350-382`)**: `serializeStudioSidecar` calls `serializeDocument()` (which calls `serializeNewFields(layer)` for every layer), and then IMMEDIATELY calls `isPlainDocument()` → `isPlainLayer()` (`L353`), which calls **`Object.keys(serializeNewFields(layer)).length === 0`** — running `serializeNewFields` (with 5× `without()`, `sameData`, `serializeTracks`, `storedColor`, etc.) a **2nd time for every layer in every composition**!
  2. **Multi-MB re-stringify + iterator UTF-8 byte count (`L388-416`, `L1231`)**:
     - On load (`L1231`), right after `JSON.parse(json)` succeeds, `documentTooLarge` immediately calls `JSON.stringify(compositions[id])` (re-stringifying up to 2 MiB) and runs `for (const char of text)` (`codePointAt` iterator protocol — millions of iterations, slow enough to threaten QuickJS's 2000ms watchdog!).
     - On save (`L409-416`), `sidecarTooLarge` runs `JSON.stringify(document)` + `utf8Length` per composition before `sidecarText()` runs `JSON.stringify(sidecar, null, 2)` again.
  3. **`without()` (`L226-228`)**: Runs `Object.entries(value).flatMap(...)` + `Object.fromEntries(...)` (4–6 array/object allocations per field group × every layer on every save).
- **Concrete Fix**:
  1. Have `serializeLayer` / `serializeDocument` return `{ serialized, plain }` (tracking `plain` while already building `serializeNewFields` once) — eliminating the entire 2nd pass in `isPlainDocument`/`isPlainLayer`.
  2. In `utf8Length(text)` / `documentTooLarge`: add exact O(1) bounds first (`if (text.length * 3 <= MAX_DOCUMENT_BYTES) return null;` — true for all docs ≤ 699 KB since every UTF-16 code unit encodes to 1..3 UTF-8 bytes, and surrogate pairs take 2 UTF-16 units → 4 bytes = 2 bytes/unit! And `if (text.length > MAX_DOCUMENT_BYTES)` immediately exceeds 2 MiB!). When exact byte count is needed, replace `for (const char of text)` with a zero-iterator `charCodeAt(i)` loop handling surrogate pairs directly (~10× faster).
  3. Rewrite `without()` as a plain `for (const key in value)` writing directly into `const out = {}` (zero `Object.entries`/`flatMap`/`fromEntries` allocations).
- **Affected Workloads**: Native Studio sidecar load, autosave, manual save, and export preflight on large multi-layer / multi-composition projects.
- **Determinism & Safety Notes**: 100% identical serialized JSON output and exact byte-limit error behavior. (Note: if exact `bytes` must be reported in the error message when `text.length > MAX_DOCUMENT_BYTES`, still compute exact `utf8Length` via fast `charCodeAt` loop on the rare failure path; the `text.length * 3 <= MAX_DOCUMENT_BYTES` fast-exit skips the scan completely on 99%+ of valid documents!)

### TSX-40: Studio Graph Editor — O(Pixels × Keyframes) Linear Scan + `Set`/Sort in `curvePoints` & `trackView`, Unmemoized `front()`/`toneAt()` O(T²), & Per-Mousemove `graphHit`
- **Impact Tier**: **A** (Studio curve editor interactive speed)
- **Files & Exact Lines**:
  - `tsx/native-studio-graph-math.ts:70-97` (`valueAtFrame`, `speedAtFrame`, `curvePoints`)
  - `tsx/native-studio-graph-drag.ts:47-55, 99-112` (`trackView`, `graphHit`)
  - `tsx/native-studio-graph.tsx:39-41, 50-65, 76-184` (`toneAt`, `GraphList`, `GraphPlot`)
- **Exact Mechanism**:
  1. **`curvePoints()` (`native-studio-graph-math.ts:89-96`)**: Inserts every ~3px sample + keyframe into a `Set<number>`, spreads `[...frames]`, `.sort()`s it (even though both sources are already sorted!), and then calls `valueAtFrame` (which linearly scans `keys` from index 1!) on every sample — **O(Pixels × Keyframes)** per curve per pan/zoom/drag frame (up to 500 × 512 = 256K iters/curve)!
  2. **`trackView()` (`native-studio-graph-drag.ts:47-55`)**: Evaluates up to **401 samples** via linear-scan `valueAtFrame`/`speedAtFrame` (2× in speed mode = up to 410K iters/track!) on every non-dragging track update.
  3. **`GraphPlot` & `GraphList` (`native-studio-graph.tsx:39-184`)**: `front()` is unmemoized and called on every `onMouseMove` + inside `Canvas` `draw` (where it also allocates `[...front()].reverse()`, calls `toneAt()` with O(T) `tracks.findIndex`, and `own.includes(track)` = O(T²)!); `GraphList` runs `valueAtFrame` linear scan on every playback frame per track and calls `focused().has(trackKey(track()))` twice.
  4. **`graphHit` (`native-studio-graph-drag.ts:99-112`)**: Runs on every mousemove over the graph editor, rebuilding `shownHandles` arrays and calling `keyPoint`/`handlePoint` (`parseBezier` regex!) across all tracks and keyframes without horizontal X-range culling.
- **Concrete Fix**:
  1. Replace linear scan in `valueAtFrame` with binary search (O(log K)), AND in `curvePoints`/`trackView` walk sorted segments with a single advancing segment cursor `seg` (O(Samples + K), zero `Set`, zero `.sort()`!).
  2. Memoize `front` and a `Map<string, string>` of track tones (`trackKey → color`) + `focusedSet` in `computed()`s in `GraphPlot` and `GraphList`.
  3. In `graphHit`, reject keyframes whose `Math.abs(tl.x(track.start + frame) - at.x) > KEY_REACH` before computing `keyPoint` (skipping `speedAt`/`parseBezier` on non-matching keyframes).
- **Affected Workloads**: Native Studio Graph Editor (panning, zooming, hovering, dragging handles/keyframes, playback with curve panel open).
- **Determinism & Safety Notes**: 100% identical curve rendering and hit testing.

---

## TIER B — Targeted Subsystem & Studio Inspector Optimizations

### TSX-41: `styles.ts` — Re-Validating 27 Hex Colors via Regex on Built-In `StylePreset`s + `readableInk` 10× `contrastRatio` / 60× `Math.pow`
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `tsx/styles.ts:785-805` (`resolveStyle`), `tsx/styles.ts:814-861` (`toBlockTheme`, `toChartTheme`, `toGeoTheme`), `tsx/styles.ts:882-904` (`contrastRatio`, `readableInk`, `relativeLuminance`, `mixHex`)
- **Exact Mechanism**:
  1. Every time a component calls `toBlockTheme(ambient)`, `toChartTheme(ambient)`, `toGeoTheme(ambient)`, `toCaptionTheme(ambient)`, or `readableInk(bg, style)` with an already-resolved `StylePreset` object (e.g. from `ThemeContext()`), `resolveStyle()` re-checks all 9 keys and runs **27 `HEX.test` regex checks** on every call!
  2. `readableInk()` (`L889-893`) calls `resolveStyle(style)` (27 regexes) + up to **10 calls to `contrastRatio()`** (each doing 2 regex checks + 2 `channels()` + 2× `.map(** 2.4)` + `.sort()` = **60 `Math.pow(..., 2.4)` calls and 20 array allocations** per call!).
  3. `toChartTheme` and `toGeoTheme` recompute `mixHex` / `luminance` and allocate fresh theme objects on every component mount.
- **Concrete Fix**:
  1. Pre-seed a `WeakSet<StylePreset>` with all 10 built-in `Object.values(stylePresets)` and add validated custom presets to it so `resolveStyle(preset)` returns in O(1) when valid.
  2. `WeakMap`-cache `toBlockTheme`, `toChartTheme`, and `toGeoTheme` results by `StylePreset` reference (returning shallow-frozen or cloned-if-needed objects).
  3. Cache `relativeLuminance(hex)` in a small Map; compute `contrastRatio` with `l1 > l2 ? (l1 + 0.05) / (l2 + 0.05) : (l2 + 0.05) / (l1 + 0.05)` (no `[...].sort()` allocation!) and hoist `bgLum = relativeLuminance(bg)` once in `readableInk`.
- **Affected Workloads**: Any composition using `<ThemeProvider>` / `StylePreset` with `blocks.tsx`, `charts.tsx`, `geo.tsx`, or `code.tsx` (`CodeWindow theme="auto"`).
- **Determinism & Safety Notes**: 100% bit-identical. (Guard `WeakSet` only for built-in frozen presets unless custom presets are validated or frozen, to preserve error detection if user mutates a custom preset object.)

### TSX-42: Studio Inspector — `matches()` 300× Empty-Query Regex Split, Duplicate Per-Row `documentColors` Scans, & Per-Frame Keyframe/Origin Churn
- **Impact Tier**: **B** (Studio inspector selection/edit/playback)
- **Files & Exact Lines**:
  - `tsx/native-studio-inspector-session.ts:105-133, 242-255` (`origin`, `local`, `matches`, `keyState`)
  - `tsx/native-studio-inspector-rows.tsx:34-48, 212` (`documentColors`, `resetOf`, `FieldSection.changed`)
  - `tsx/native-studio-inspector-appearance.tsx:56, 219-227` (`FillSection`, `FiltersSection`)
- **Exact Mechanism**:
  1. **`InspectorSession.matches()` (`L119-123`)**: Called ~120–160× on every selection/traits/query change; even when `query()` is `""` (99% of the time!), it runs `.trim().toLowerCase().split(/\s+/).filter(...)` AND `words.join(" ").toLowerCase()` on every single call!
  2. **Duplicate `documentColors(session)` (`native-studio-inspector-rows.tsx:34-43, 146` + `native-studio-inspector-appearance.tsx:56`)**: Instantiated separately per `<ColorRow>` + `FillSection` (up to **12 independent `computed`s**!), each scanning `session.store.layers()` on every layer edit/drag.
  3. **Per-frame `keyState` / `local` / `origin` (`native-studio-inspector-session.ts:105-113, 242-255`)**: During playback/scrubbing with animated layers selected, every keyframed property's `keyframeSlot` and `FieldSection.changed` re-runs `this.origin(layer)` (`originOf(store.layers(), layer)`) and linearly scans `trackOf(layer, prop).some(key => key.frame === local)` on every frame tick.
  4. **`resetOf` (`native-studio-inspector-rows.tsx:45-49`)**: Returns unmemoized `changed: () => value() !== initial`.
- **Concrete Fix**:
  1. Memoize `queryWords = computed(() => ...)` on `InspectorSession` and short-circuit `if (words.length === 0) return true;` inside `matches()` before touching `words.join(" ")`.
  2. Hoist a single `readonly documentColors` `computed` onto `InspectorSession` shared by all `ColorRow`s and `FillSection`.
  3. Binary-search `trackOf(layer, prop)` in `keyState` instead of `.some(...)`, and cache layer origins per `store.layers()` array reference in a WeakMap (or share with `timeline`).
- **Affected Workloads**: Native Studio Inspector during selection changes, dragging, playback, and property search.
- **Determinism & Safety Notes**: 100% identical behavior.

### TSX-43: Studio Timeline Secondary Hotspots — `sameRow` `Object.keys`, `dropPlace` Unchecked Signal Updates, `Playhead` Double `x()`, & `selectedKeys` Churn
- **Impact Tier**: **B** (Studio timeline playback/drag)
- **Files & Exact Lines**:
  - `tsx/native-studio-timeline-rows.ts:44-48, 109-128` (`sameRow`, `dropPlace`)
  - `tsx/native-studio-timeline-model.ts:91` (`selectedKeys`)
  - `tsx/native-studio-timeline.tsx:184, 215, 238-246` (`DropGroup`, `Overlay`, `Playhead`)
  - `tsx/native-studio-timeline-drag.ts:196, 216` (`moveClips`, `moveRows`)
- **Exact Mechanism**:
  1. `Playhead` (`native-studio-timeline.tsx:238-246`) evaluates `x()` twice per playback frame (`left: x()` and `opacity: shown()`).
  2. `sameRow` (`native-studio-timeline-rows.ts:44-48`) allocates `Object.keys(right)` + `.every()` closure for every row on every `buildRows` call.
  3. During clip/row drag (`moveClips`/`moveRows`), `tl.drop.set(place)` unconditionally sets a brand-new `DropPlace` object on every pixel of mousemove with no structural equality check, triggering both `DropLine`s and `DropGroup`'s linear `tl.rows().find(...)` scan on every pixel.
  4. `Timeline.selectedKeys` (`L91`) rebuilds `new Set(store.ui().selectedKeyframes.map(...))` + `[...next].every(...)` whenever `store.ui()` changes (including `SYNC_PLAYBACK` until TSX-08 lands), even if `selectedKeyframes` array reference is unchanged!
- **Concrete Fix**:
  1. Guard `tl.drop.set` by comparing `(parent, index, y, depth, into)` against previous `drop`.
  2. Memoize `x` in `Playhead` (or compute `const at = x()` inside a single `style` computed); replace `Object.keys` in `sameRow` with explicit field checks by `row.kind`.
  3. Memoize `selectedKeyframes` reference in `Timeline.selectedKeys` (short-circuit when `refs === prevRefs` without constructing a `Set`).
- **Affected Workloads**: Native Studio timeline dragging, reordering, and playback.
- **Determinism & Safety Notes**: 100% identical behavior.

### TSX-44: `code.tsx` (Secondary) — Redundant `sourceLines` Pass in `<Code>`, `Terminal` Per-Frame `graphemes()`, `WIDE_RANGES` Linear Scan, & `isCodeTheme` `Object.keys`
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `tsx/code.tsx:115-117` (`isCodeTheme`), `tsx/code.tsx:163-167` (`columnOf`), `tsx/code.tsx:558-561` (`Code`), `tsx/code.tsx:933-956` (`terminalNodes`)
- **Exact Mechanism**:
  1. `Code` (`L559-560`) calls `sourceLines(source).length` — which splits `source` and calls `expandTabs` (running `graphemes()` on every single character!) — solely to get line count for `parseCodeHighlight`, right before `codeTokens(source, lang)` returns `lines` with the exact same length!
  2. `terminalNodes` (`L950-954`) runs `graphemes(row.text).slice(0, typed).join("")`, `glyphNodes(...)` (another `graphemes` pass), and `columnsOf(typedText)` (a 3rd `graphemes` pass!) on every frame for every visible command/output line!
  3. `columnOf` (`L166`) linearly scans all 51 `WIDE_RANGES` entries for every non-ASCII character (CJK/emoji); `isCodeTheme` (`L116`) allocates `Object.keys(codeThemes)` on every `paletteOf()` call.
- **Concrete Fix**:
  1. In `Code`, compute `lines = codeTokens(...)` first and pass `lines.length` to `parseCodeHighlight` (eliminating `sourceLines(source)`).
  2. In `planTerminal`, pre-split `graphemes(entry.command)` once per command row so `terminalNodes` slices pre-split arrays and tracks column width directly.
  3. Use `Object.hasOwn(codeThemes, value)` in `isCodeTheme` and binary search `WIDE_RANGES` in `columnOf`.
- **Affected Workloads**: `<Code>`, `<Terminal>`, CJK/emoji code blocks.
- **Determinism & Safety Notes**: 100% bit-identical (verify `sourceLines(source).length === codeTokens(source, lang).length` when `code-tokenize` returns trailing blank lines or fallback; if `codeTokens` always matches `sourceLines`, use `lines.length` directly).

### TSX-45: `geo.tsx` (Secondary) — `VennDiagram` 22K Mount `Math.hypot`, `MindMap` O(N²) `leavesOf`, `geoContours` String Point Compare, & `countryName` Linear Scan
- **Impact Tier**: **B**
- **Files & Exact Lines**:
  - `tsx/geo.tsx:629-635` (`countryName`), `tsx/geo.tsx:1849` (`polygonsOf`), `tsx/geo.tsx:2621-2624` (`leavesOf`), `tsx/geo.tsx:3289-3306` (`VennDiagram` grid)
- **Exact Mechanism**:
  1. `VennDiagram` (`L3289-3306`) computes `maskAt(point)` AND `clearanceAt(point)` separately on all 3,721 (`61×61`) grid points — running `Math.hypot` **2× per center per grid point** (up to 22,326 `Math.hypot`s) instead of computing each distance once (11,163 `Math.hypot`s) and tracking best point per bitmask `1..7` inline without allocating 3,721 `{ point, mask, clearance }` sample objects!
  2. `MindMap`'s `leavesOf` (`L2621-2624`) runs `out.filter(entry => entry.parent === index)` + `out.indexOf(child)` recursively — **O(N²)**!
  3. `polygonsOf` (`L1849`) compares ring closure with `String(points[0]) === String(points[points.length - 1])` (2 array-to-string allocations per GeoJSON ring) instead of `p0[0] === pLast[0] && p0[1] === pLast[1]`.
  4. `countryName` (`L632`) linearly scans `GEO_COUNTRY_DATA` with `.find(item => item.startsWith(code + "|"))` + `.split("|")` instead of a lazily-built `Map<string, string>`.
- **Concrete Fix**:
  1. Fuse `maskAt`/`clearanceAt`/`anchorOf` into a single pass over the `61×61` grid storing only the 7 best `(x, y, bestClearance)` slots (zero `samples[]` array, 2× fewer `Math.hypot`s).
  2. Compute `MindMap` leaf counts bottom-up in one O(N) reverse loop.
  3. Compare numeric coordinates directly in `polygonsOf` and lazily build `COUNTRY_NAME_BY_CODE` Map.
- **Affected Workloads**: `<VennDiagram>`, `<MindMap>`, `geoContours`, `countryName`.
- **Determinism & Safety Notes**: 100% bit-identical.

### TSX-46: `native-studio-edits.ts` & `native-studio-model.ts` — `upsertKeyframe` 3× Array Scan, `richChanges` Entry/FromEntries Churn, & `[...str].length` Full-String Copies
- **Impact Tier**: **B** (Studio interactive editing & sidecar load)
- **Files & Exact Lines**:
  - `tsx/native-studio-edits.ts:154-161` (`upsertKeyframe`), `tsx/native-studio-edits.ts:346-365` (`richChanges`), `tsx/native-studio-edits.ts:371-374` (`mergeText`)
  - `tsx/native-studio-model.ts:308-314` (`isPrintableText`), `tsx/native-studio-model.ts:435` (`isSourceFor`)
  - `tsx/native-studio-sidecar.ts:460-465` (`textAt`)
- **Exact Mechanism**:
  1. `upsertKeyframe` (`native-studio-edits.ts:154-161`): Runs 3 separate linear passes (`.filter()`, `.find()`, `.findIndex()`) + 2 slices/spreads on every keyframe drag/set (called on every mousemove when dragging a keyframed layer!). Binary search on the sorted track gives O(log K) locate + 1 single array copy.
  2. `richChanges` (`native-studio-edits.ts:346-365`): Runs on **every `applyPatch`** (including every mousemove during mask/crop/filter/shadow/framing drag!) and allocates `Object.entries(next).filter(...sameData...)` + `Object.fromEntries(...)` even when `next` is completely empty (`{}` for plain move/resize/text patches!).
  3. `textAt` (`native-studio-sidecar.ts:462`), `isSourceFor` (`native-studio-model.ts:435`), and `mergeText` (`native-studio-edits.ts:371-374`) run `[...value].length` — allocating a brand-new string array of every Unicode code point (up to 4,000 elements per text layer/cue!) just to count code points! And `isPrintableText` (`L308-314`) uses `for (const char of text)` iterator protocol instead of `charCodeAt(i)`.
- **Concrete Fix**:
  1. Binary-search `list` in `upsertKeyframe` and short-circuit `same` check before allocating.
  2. In `richChanges`, check `!sameData(layer[key], val)` inline before assigning to `next` (zero `Object.entries`/`filter`/`fromEntries` allocations!).
  3. Replace `[...text].length` with a zero-allocation `codePointLength(text)` helper (`charCodeAt` loop skipping low surrogates, with instant `if (text.length <= max && text.length >= min * 2)` fast path), and use `charCodeAt(i)` in `isPrintableText`.
- **Affected Workloads**: Native Studio dragging/editing layers & keyframes, sidecar parsing of cue/text-heavy documents.
- **Determinism & Safety Notes**: 100% identical semantics and edge cases (note `codePointLength` must count lone surrogates as 1 code point just like `[...text].length`, so only skip index `i+1` when `0xd800 <= c <= 0xdbff` AND `0xdc00 <= c2 <= 0xdfff`).

---

## Recommended Implementation Priority (Highest ROI First)

1. **TSX-24 (`geo.tsx`) + TSX-30 (`geo.tsx`)** — 2×–10× faster spinning `<Globe>`, `<MapZoom>`, and all Geo diagrams (`VennDiagram`, `Isometric`, `MindMap`, `MapRoute`).
2. **TSX-25 (`charts.tsx`) + TSX-31 (`charts.tsx`)** — eliminates per-frame Skia `measureText` IPC across every chart + massive wins on `Treemap`, `Heatmap`, `PlaneTransform`, `ImplicitPlot`, `RadarChart`, `ScatterChart`, `Axes`.
3. **TSX-26 (`blocks.tsx`) + TSX-32 (`blocks.tsx`)** — eliminates systemic per-frame reactivity leaks, `Easing.out(Easing.cubic)` closure storms, `tint()`/`rgbaOf()` regex churn, and `Chat`/`cursorZoom`/`QrCode` bottlenecks across all 25 UI blocks.
4. **TSX-28 + TSX-37 + TSX-38 + TSX-39 + TSX-40 (Native Studio)** — eliminates double hover hit-tests, 16K–64K checkerboard paths, ruler playback redraws, hover clip canvas redraws, 2px-column waveform chunk storms, double sidecar serialization, and O(P×K) graph editor scans.
5. **TSX-27 (`code.tsx`) + TSX-29 (`player.tsx`) + TSX-34 (`text.tsx`) + TSX-35 (`timeline.ts`) + TSX-36 (`svg*.ts`)** — eliminates per-frame `JSON.stringify(source)`, `[playerEntry]` allocation storms, `NumberWheel`/`RollingText`/`Typewriter` churn, `timeline` Map/color allocs, and SVG gradient/path rebuilds.
6. **TSX-33 (`motion.ts`) + TSX-41..46** — procedural geometry speedups (`attractorPoints`, `spaceColonization`, `lSystem`, `differentialGrowth`, `blobPaths`) + `styles.ts` / inspector / secondary cleanups.