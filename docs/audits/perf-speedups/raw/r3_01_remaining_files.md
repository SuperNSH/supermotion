# Round 3 Audit Report — Remaining ~2% Rust & TSX Files

All 30 listed Rust and TSX files (including `studio_edits/export/{component,content,frame,value}.rs`) were inspected line-by-line (pure read-only). No Tier S universal-pipeline regressions remain in this final slice, but there are **5 Tier A**, **11 Tier B**, and **6 Tier C** concrete, code-verified bottlenecks, plus 7 files confirmed clean/low-impact.

---

## Tier A (High-Impact Workload Bottlenecks)

### A1. `crates/supermotion-3d/src/ply.rs` — 2 heap `Vec`s per face, unreserved mesh buffers, allocating skips, uncached U8 sRGB
- **Lines:** `156-162` (`Body::list`), `176-210` (`read_vertices`), `213-239` (`read_faces`), `250-260` (`load`).
- **Root cause:**
  1. `read_faces()` calls `body.list(...)` (allocating a fresh `Vec<f64>` per face, line `222`) **and** `let corners: Vec<Vec3> = list.iter().map(...).collect()` (allocating a 2nd `Vec<Vec3>` per face, line `232`) — even for standard 3-vertex triangles where `triangulate()` immediately returns a fan without reading `corners`. A 1M-triangle PLY mesh triggers **2,000,000 heap allocations/frees** in `read_faces` alone.
  2. Neither `read_vertices()` nor `read_faces()` calls `.reserve()` on `mesh.positions`, `mesh.normals`, `mesh.colors`, `mesh.uvs`, or `mesh.indices` despite `element.rows` being known in the header, causing repeated multi-MB reallocs/memcpys.
  3. Skipping list properties (`read_vertices` line `189`, unknown elements `load` line `255`) allocates and fills a `Vec<f64>` just to `drop()` it, and skips binary properties scalar-by-scalar instead of advancing `body.bytes` by `count * byte_size`.
  4. `read_vertices` line `204` calls `vertex_color` (`srgb_to_linear` / `powf`) per vertex even for `Scalar::U8` colors.
- **Fix:** Pre-reserve mesh vectors (clamped to `body.bytes.len()` against hostile headers); reuse one `list_buf: Vec<f64>` and `corners_buf: Vec<Vec3>` outside the row loop; fast-path `list.len() == 3` directly into `mesh.indices` without gathering `corners` or calling `triangulate`; add `Body::skip_list` (O(1) slice advance in binary mode); use a 256-entry `srgb_to_linear` LUT for `Scalar::U8` colors.
- **Workloads:** 3D scenes loading PLY meshes / photogrammetry scans.
- **Determinism:** 100% bit-identical `Mesh`.

### A2. `crates/supermotion/src/kit/cast.rs` — 3–4 heap allocs per printed ASCII char, `Vec<u16>` per CSI, deep `Value` cloning in `Film::take`
- **Lines:** `47` (`replay`), `97-121` (`Film::take`), `172-193` (`Cell`/`Row`), `195-221` (`runs_of`), `270-281` (`Screen::erase`), `307-338` (`Screen::join`/`put`), `425` (`csi_dispatch`).
- **Root cause:**
  1. Every grid cell owns a heap `String` (`Cell { text: String, pen: Pen }`). On **every printed character**, `Screen::put` calls `self.erase(self.row, self.col, self.col + width)` (line `331`), which allocates `Cell::blank` (`" ".to_owned()`), clones it into `cells[col]`, and then line `333` allocates `c.to_string()` and immediately overwrites/drops the blank `String` just allocated. At column 0, `Screen::join` (line `313`) also allocates `" ".to_owned()` just for `push_if_joined` to reject ASCII `c`. Result: **3–4 heap allocations per printed ASCII char** (12M–16M allocs on a 5 MB asciicast).
  2. `csi_dispatch` (line `425`) allocates `let values: Vec<u16> = params.iter().map(|p| p[0]).collect()` on **every CSI escape sequence** — even SGR color codes (`\x1b[...m`), which pass `params` straight to `select_graphics(params)` and never touch `values`.
  3. `Film::take` builds full `serde_json::Value` trees via `runs_of` for every dirty row *before* diffing against `shown: Vec<Value>`, then deep-clones `shown.clone_from(&runs)` on every changed row. Also `replay` line `47` allocates `(f64, String, String)` per line instead of borrowing `code`/`data`.
- **Fix:** Replace `Cell.text: String` with an inline enum `enum CellText { Char(char), Tail, Cluster(Box<str>) }` (zero heap allocs for blanks, ASCII, single scalar chars, and wide tails); in `put`, only clear adjacent wide-char half instead of calling `erase` on the overwritten cell; short-circuit `c.is_ascii()` before `" ".to_owned()` at col 0; handle `([], 'm')` before reading CSI params and use a stack `[u16; 32]` (or direct iterator); store typed `Vec<Run>` in `Film::shown` and convert to `serde_json::Value` only on actual row changes; deserialize `(f64, Cow<'_, str>, Cow<'_, str>)`.
- **Workloads:** `<TerminalReplay>` compositions (especially long recordings, TUI/progress-bar apps, syntax-highlighted CLI captures).
- **Determinism:** 100% bit-identical JSON output.

### A3. `tsx/hatch.ts` — Per-frame O(R×V) scanline hatch, `stampsAlong` WeakMap cache bypass & 2× binary search, per-sample array churn
- **Lines:** `41-62` (`pieces`/`polylines`), `68-112` (`hatchPath`), `114-131` (`stampsAlong`), `133-159` (`roughenPath`).
- **Root cause:**
  1. `hatchPath()` (called per-frame in `<HatchFill>` at `tsx/shapes.tsx:374`) flattens curves at `FLAT_STEP = 2` px (up to 20k vertices) and tests **every edge of every ring** (via `ring.forEach`, allocating a closure per ring per row) on **every scanline row** (up to 5,000 rows -> millions of edge checks/frame). Each 2 px segment can only cross 1–2 rows (even with `±0.25 * spacing` jitter).
  2. `stampsAlong()` wraps each subpath in a brand-new array `const contour = [sub]` (line `118`), **guaranteed to miss `measureCache`** (`WeakMap<object, Measure>` in `tsx/path.ts:53`) on every call, forcing full 64-sample/curve re-measurement every time. Then for every stamp (up to 5,000), line `127` calls **both** `pointAtLength(contour, d)` and `tangentAtLength(contour, d)` — running 2 identical span binary searches, 2 table binary searches, `span.points.map(Math.abs)` (`path.ts:208`), and 3 object allocations per stamp despite monotonic `distance`.
  3. `pieces()` (line `48`) allocates a 4-element `[a, b, c, d]` array on **every 2px/8px sample** (up to 20,000/call), plus `[from.x, from.y, ...curve]` per curve, plus `pieces()` temp array, plus `moved.slice(1)` in `roughenPath()` (designed for per-frame boiling lines with `seed: Math.floor(frame() / 4)`).
- **Fix:** Bucket polyline edges by overlapping row range `[floor((minY/spacing) - 0.75), ceil((maxY/spacing) - 0.25)]` (or active-edge sweep) -> O(V + Crossings); expose a monotonic cursor helper from `path.ts` using `measured(path)` directly to emit `{ x, y, angle }` in one pass without `[sub]` wrapper or binary searches; inline scalar Bernstein weights `a, b, c, d` and push directly into `points` without temp arrays or `moved.slice(1)`.
- **Workloads:** `<HatchFill>`, animated `hatchPath`/`roughenPath`/`stampsAlong` vector graphics.
- **Determinism:** 100% bit-identical coordinates (same edge intersection formula and winding order).

### A4. `tsx/shatter.ts` — O(N²) Voronoi half-plane clipping (~1M calls & ~4M allocs at N=1000) + O(N²) seed sampling
- **Lines:** `22-42` (`seeds`), `44-67` (`cut`), `88-118` (`shatter`).
- **Root cause:**
  1. For each of up to `PIECE_LIMIT = 1000` seeds, `shatter()` runs `cut(points, seed, other, near)` against **all N−1 other seeds** (999,000 calls at N=1000). Every `cut()` call allocates `kept: Vec2[]`, 2 closures (`beyond`, `keep`), and a `ring.forEach` closure — even when `other` is across the canvas and cannot touch the cell (~99% of calls).
  2. `seeds()` (line `36`) checks `found.every(...)` linearly against all placed seeds on every candidate try (up to `32 × N² / 2` checks ≈ 16M under `impact` crowding).
- **Fix:** Use a uniform spatial grid (cell size `spacing`) for O(1) rejection checks in `seeds()` (100% identical RNG draws and seed positions). In `shatter()`, track the cell's `maxR2 = max |v - seed|²`; skip any `other` with `|other - seed|² > 4 * maxR2` (mathematically guaranteed `beyond(v) < 0` for all vertices -> zero clips), expand via spatial grid / distance-sorted neighbors with deterministic index tie-break, fast-path return `ring` without allocating `kept` when no vertex has `beyond > 0`, and replace closures/`forEach` with plain `for` loops.
- **Workloads:** `shatter()` glass/card fracture effects (especially 200–1000 pieces, or if accidentally invoked inside reactive closures).
- **Determinism:** Spatial grid `seeds()` and `4 * maxR2` skip in original index order are **bit-identical** to current output; distance-sorted early break is 100% deterministic across runs/workers (may differ by ≤1e-13 float rounding on multi-bisector corners, well below `toFixed(4)` in `clipPath`).

### A5. `tsx/native-studio-host.ts` — 2–3× full-document `JSON.stringify` per frame, ~100+ MB Map key retention, per-char `utf8Length` allocs
- **Lines:** `115`, `263` (`request`), `378-393` (`deliver`), `547-565` (`handleEvent`/`dropResults`), `648-655` (`utf8Length`).
- **Root cause:**
  1. `request()` line `263` calls `JSON.stringify(params)` (serializing the entire Studio `EditDocument` — all layers, keyframes, up to 4,096 caption cues/words) to build `key`. On cache miss, `deliver()` line `379` runs `JSON.stringify({ id, method, params })` **a second time**. If `inline.length * 3 > 512 KB` (`> 170 KB`), `utf8Length(inline)` iterates `for (const char of text)` (allocating >170,000 1-char strings on the UI thread), and if `> 512 KB`, line `385` runs `JSON.stringify(call.params)` **a third time** to write `paramsFile`.
  2. `this.results` (`cacheLimit = 600`) retains those full-document JSON strings as `Map` keys. Scrubbing 600 frames on a 200 KB document retains **~120 MB of duplicate JSON strings solely as cache keys**.
  3. Secondary: `handleEvent("evicted")` and `dropResults()` clone `[...this.results]` / `[...this.byKey]` (allocating 600-element arrays + tuples) and linearly scan all 600 entries on every disk eviction.
- **Fix:** Stringify `params` once; assemble the inline envelope with `paramsJson` directly and reuse `paramsJson` for `writeFile`; key `this.results` by a short deterministic digest (e.g. 128-bit hash + byte length, or `WeakMap` identity for `document` + scalar params); rewrite `utf8Length` with a zero-alloc `charCodeAt` surrogate-pair loop; iterate `Map` directly (safe with `.delete()`) and maintain a reverse `image -> keys` index for O(evicted) invalidation.
- **Workloads:** Native Studio scrubbing/editing with large projects or caption tracks.
- **Determinism:** Studio IPC/cache only; no render output change.

---

## Tier B (Significant Algorithmic, Concurrency, or Interactive Bottlenecks)

### B1. `tsx/lipsync.ts` — Per-frame O(C) linear scan of all viseme cues + `Object.keys` alloc
- **Lines:** `69-87` (`visemes`), `89-113` (`mouthWeights` — lines `100`, `105`, `111`).
- **Root cause:** `mouthWeights()` is called on **every frame**. It linearly scans all `cues` (`cues.find` when `blend === 0`, `for (const cue of cues)` when `blend > 0`) and allocates `Object.keys(weights)` (6-element array) every frame. A 10-min narration (~6,000 viseme cues) at 60 fps = **216M loop iterations** across one render.
- **Fix:** In `visemes()`, track whether cues are monotonically non-overlapping (`fromMs >= prev.toMs`) and record the array in a `WeakSet`. In `mouthWeights()`, binary search to the first cue with `toMs > at - span / 2` and break when `fromMs >= at + span / 2` for tracked sorted arrays (falling back to linear scan for custom/overlapping arrays) -> O(log C) (~13 ops/frame vs 6,000). Divide the 6 fixed fields directly without `Object.keys(weights)`.
- **Workloads:** Lip-synced character animation on multi-minute narrations.
- **Determinism:** 100% bit-identical `MouthWeights`.

### B2. `tsx/caption-io.ts` — O(K²) regexes & O(K³) string copies per cue in `chunkCaptions` + call-stack overflow risk
- **Lines:** `67-87` (`chunkCaptions`), `123-150` (`breaksCue`, `cueOf`, `textOf`), `247` (`shareTime`).
- **Root cause:** For **every word** added to a cue, `breaksCue()` executes `Math.max(...group.map(i => i.endMs))` (allocates array + spreads onto JS call stack, risking `RangeError` for large `maxChars`) and `Array.from(textOf([...group, word])).length > maxChars` — copying `group`, re-joining all words from index 0 with 2 Unicode regexes per word (`JOINED_BEFORE`/`JOINED_AFTER`), and allocating an `Array.from` codepoint array of the entire cue just to check `.length`. `cueOf()` then recomputes both `Math.max(...)` and `textOf(group)` again. Also `shareTime()` allocates `Array.from(token)` per word.
- **Fix:** Maintain `groupEnd`, `groupText`, and `groupChars` incrementally inside `chunkCaptions()` (1 boundary regex test + O(word.length) codepoint count per word, zero re-joining or `Array.from` allocations) -> O(W) total.
- **Workloads:** Long Whisper/OpenAI/ElevenLabs/SRT/VTT caption chunking.
- **Determinism:** 100% bit-identical `CaptionCue[]`.

### B3. `crates/supermotion/src/studio_host/builds.rs` — Mutex held across full compilation, `Build::metas` stampede & whole-cache wipe
- **Lines:** `21`, `32-50` (`Build::metas`), `68-77` (`Builds::current`), `83-98` (`sources_changed`/`media_changed`).
- **Root cause:**
  1. `Builds::current()` holds `lock(&self.current)` across the entire `compile_with(...)` call (100ms–2s). While compiling, `studio-host-watch` blocks on `lock(&self.current)` in `sources_changed()` and `media_changed()`, stalling watch invalidations and serial updates.
  2. `Build::metas()` drops `lock(&self.metas)` without a per-key `OnceLock` singleflight slot (unlike `kit/mod.rs`). After every source edit, `studio-host-frames` and the `checks` lane both call `builds.composition()` concurrently, both miss, and both start full JS `Driver::start` + `resolve_compositions` engines on the exact same `(build, props)`.
  3. On hitting `KEPT_METAS = 32`, `kept.clear()` wipes the entire cache instead of LRU eviction — scrubbing a Studio prop slider across 32 values wipes the active/default entries and triggers repeated `Driver::start` stalls.
- **Fix:** Use a per-key `Arc<OnceLock<Result<Metas, Error>>>` (or singleflight map) with bounded LRU eviction in `Build::metas()`; compile outside `self.current` mutex (e.g. compare-and-swap / generation token + singleflight slot so `sources_changed`/`media_changed` never block on an in-flight compile).
- **Workloads:** Native Studio live reload, prop scrubbing, and concurrent `frame` + `check` requests.
- **Determinism:** Studio host caching/locking only; no render output change.

### B4. `crates/supermotion/src/inspect.rs` — Per-segment `Vec` allocation in `shape_points` + double forward scan in `hit`
- **Lines:** `240-250` (`shape_points`), `263-295` (`layers`), `297-301` (`hit`).
- **Root cause:** `shape_points()` allocates a heap `Vec<(f32, f32)>` inside `flat_map` for **every single `Move`, `Line`, and `Cubic` segment** (`vec![...]`, `.collect()`), plus an outer `Vec`, solely to pass to `matrix.map_points(...)` which reduces points to a 4-float `Bounds`. A 10,000-segment path (outlined text, SVG map, hatched shape) performs **10,001 heap allocations** to compute one AABB. Also `hit()` scans all nodes forward twice (`max_by_key(|n| n.id)`) even though `nodes` is strictly ordered by `node.id == index` (line `289`).
- **Fix:** Compute transformed path bounds directly over `shape.segments` in `Affine::map_shape(shape)` with zero allocations; scan `nodes.iter().rev()` in `hit()` to return on the first matching leaf; pre-size `nodes` with `list.items().len()`.
- **Workloads:** `supermotion inspect` / MCP / exact hit-testing on vector-heavy compositions.
- **Determinism:** 100% bit-identical `Bounds` and hit `id`.

### B5. `crates/supermotion-3d/src/stl.rs` — Unreserved binary STL mesh + heap `Vec<f32>` per ASCII vertex line
- **Lines:** `29-34` (binary STL), `37-57` (ASCII STL, line `42`).
- **Root cause:** Binary STL knows the exact vertex count `(facets.len() / 50) * 3` up front yet never calls `reserve_exact` on `positions`, `normals`, or `indices` (~22 growth reallocs / ~168 MB wasted memcpys for a 1M-triangle STL). ASCII STL allocates `let numbers: Vec<f32> = words.map_while(|w| w.parse().ok()).collect()` on **every `vertex` line** (3M heap allocs for 1M triangles) and also lacks buffer pre-reservation.
- **Fix:** Call `reserve_exact(verts)` for binary STL (and estimate `bytes.len() / 200 * 3` for ASCII); parse 3 `f32`s directly from `words` on the stack (`[Vec3; 3]` + count for `corners`) with zero per-line allocations.
- **Workloads:** 3D scenes loading large STL assets.
- **Determinism:** 100% bit-identical `Mesh`.

### B6. `crates/supermotion-3d/src/mesh_files.rs` — Per-face heap `Vec<Vec2>` allocation in `triangulate()`
- **Lines:** `74-109` (`triangulate`, especially lines `82`, `87-106`).
- **Root cause:** Every polygon face with `> 3` vertices (e.g., every quad in Blender/Maya OBJ & PLY exports) heap-allocates `let flat: Vec<Vec2> = ...collect()` (line `82`) even when convex. Non-convex polygons up to `EAR_CLIPPED_CORNERS = 128` also allocate `ring: Vec<usize>` and run O(N³) ear clipping with `ring.remove(ear)` shifts.
- **Fix:** Since `count <= 128`, project into a stack buffer `let mut flat = [Vec2::ZERO; EAR_CLIPPED_CORNERS]` (1 KB) and stack `ring: [usize; 128]` with length counter — zero heap allocations for all triangulated faces.
- **Workloads:** Quad-heavy OBJ/PLY 3D models.
- **Determinism:** 100% bit-identical triangle indices.

### B7. `crates/supermotion/src/studio_edits/export.rs` & `export/frame.rs` — O(N³) layer-name deduplication + recursive re-indenting
- **Lines:** `export.rs:32-55` (`component_names`), `export.rs:73,115` (`to_tsx`/`imports`), `export/frame.rs:250-252` (`reindented`).
- **Root cause:** In `component_names()`, `while names.contains(&name)` linearly scans `Vec<String>` on every collision retry. If N layers share a base name (e.g. duplicated `"Rect"`/`"Text"` layers), layer `k` does `k+1` scans of length `k` = **O(N³)** time and O(N²) `format!` allocs (~20M comparisons at N=500). Additionally, `reindented()` splits/allocates every line again at every JSX nesting level, and `to_tsx`/`imports` rescan the entire generated `body` 5× with `.contains(...)` (which can also false-positive on user text containing `"<View"` or `"EASE.hold"`).
- **Fix:** Track `seen: HashSet<String>` + `next_suffix: HashMap<String, u32>` in `component_names()` (O(N), identical output); record `Text`/`View`/extra-easing usage in `Uses` instead of scanning `body`; write indented TSX directly into a single `&mut String`.
- **Workloads:** Studio TSX export on large multi-layer documents.
- **Determinism:** 100% bit-identical generated TSX (and fixes false-positive import/easing detection).

### B8. `tsx/native-studio-timeline-media.ts` — `peakChunks()` allocates ~800 `Column` objects per clip/scroll + `StripCache` eviction/scan flaws
- **Lines:** `38-64` (`chunksAt`, `columnsOf`, `peakChunks`), `131-186` (`StripCache.entry`, `wanted`, `settle`, `start`).
- **Root cause:**
  1. `peakChunks()` calls `columnsOf(span, PEAK_PX)` (`PEAK_PX = 2`), allocating ~800 `{ x, time }` objects per 1600 px clip on every scroll/zoom just to discover 1–2 chunk indices (each chunk spans `512` peaks = 1,024 px).
  2. `StripCache.entry()` never refreshes Map insertion order (FIFO, not LRU). Worse, `probe/` and `thumb/` entries are always `standing === true` and never evicted — once >240 media probes/thumbs exist, `this.entries.size > KEPT_ENTRIES` stays true forever, immediately evicting **every** filmstrip/waveform chunk the instant it scrolls offscreen.
  3. Every single chunk completion calls `settle()`, rebuilding `wanted` (`new Set`) and scanning all `entries` twice.
- **Fix:** Compute chunk index ranges directly from `[t0, t1]` in O(chunks) = O(1) for non-looped clips (and step by `min(seconds, loopLength) / |perPx|` for looped clips) with zero `Column` allocs; track `entries` LRU on access and keep `probe`/`thumb` budgets separate from the 240-chunk strip budget; avoid full double-scan/Set rebuild on every `settled()` callback.
- **Workloads:** Native Studio timeline scrolling/zooming with multiple audio/video tracks and large media libraries.
- **Determinism:** Studio UI only.

### B9. `tsx/native-studio-stage-exact.tsx` — `store.ui()` over-subscription cancels in-flight exact renders + uncached `drawnDocument()`
- **Lines:** `37-40` (`drawnDocument`), `68-137` (`useExactView` — lines `70`, `82`, `112`).
- **Root cause:** `useExactView()` reads `store.ui().documents[comp?.id ?? ""]` directly inside `effect()`, subscribing to **all** `StudioUi` fields (`pan`, `zoom`, `selectedIds`, `tool`, `activeTab`, `markers`, `guides`, `loop`, `rate`, `inFrame`, `outFrame`). Selecting a layer, switching tabs, or panning at 60Hz re-runs the effect and calls `stop()` (line `82`), **aborting in-flight `service.frame()` renders and resetting the 150ms `REST_MS` timer** even though `(comp, frame, layers, props, sources, scale)` never changed. Also `drawnDocument(document)` re-runs `serializeDocument(document)` on every frame scrub even when `document` is unchanged.
- **Fix:** Wrap the active document in a `computed(() => store.ui().documents[store.comp()?.id ?? ""] ?? EMPTY_DOCUMENT)` (or compare `document.layers`/`document.props` before subscribing) so non-document UI changes never trigger the effect or abort in-flight renders; memoize `drawnDocument(document)` in a `WeakMap<StudioDocument, object>`.
- **Workloads:** Native Studio interactive editing/panning with Exact preview enabled.
- **Determinism:** Studio UI only.

### B10. `tsx/native-studio-safety.ts` — Triple JSON serialize→parse→serialize on every autosave + double `listVersions`
- **Lines:** `153` (`start`), `213-214` (`take`), `253-269` (`writeRecovery`), `322-324` (`checkFile`), `471-481` (`writeVersion`).
- **Root cause:**
  1. `writeRecovery()` (lines `258-260`) calls `documentsText(...)` (`JSON.stringify`), then `JSON.parse(...)` to rebuild the entire project object tree on the UI thread, then `JSON.stringify(file)` again — **3 full parse/serialize passes** on every recovery autosave (`take()` line `214` has the mirror pattern: parse → stringify → parse).
  2. `writeVersion()` calls `this.listVersions()` (directory read + regex + sort + signal set) **twice** on every save even when nothing is pruned.
  3. `start()` line `153` reads `store.ui().documents` directly (re-running `schedule` on every pan/selection/tool change), and `checkFile()` lines `322-324` calls deep `sameDocuments(documents, here)` twice back-to-back.
- **Fix:** Embed the already-valid JSON string from `documentsText()` directly (`{"savedAt":...,"modified":...,"sidecar":${text}}`) to eliminate 2 of 3 JSON passes; prune from the already-fetched version list in `writeVersion()` without a second directory read; use a `computed` for `documents` and cache `sameDocuments(documents, here)` in a local bool.
- **Workloads:** Native Studio autosave/save on large projects.
- **Determinism:** Studio persistence only.

### B11. `tsx/path-grammar.ts` — Per-segment `args` array & `drawTo` closure allocs + per-char regexes
- **Lines:** `28-40` (`skipSeparators`/`readNumber`), `139-149` (`drawTo`/`lineTo`/`quadTo`/`cubicTo`), `162` (`args`).
- **Root cause:** On **every single SVG path command**, `walkPath()` allocates a new `args: number[]` array (line `162`) and a new arrow closure passed to `drawTo(ex, ey, () => pen.*(...))` (lines `146-148`). `skipSeparators()` runs `SEPARATOR.test(cursor.text[cursor.at])` per char, and `readNumber()` allocates a `RegExpExecArray` + substring per coordinate.
- **Fix:** Reuse one 7-element `args` array across the loop; inline the `if (!open)` guard in `lineTo`/`quadTo`/`cubicTo` instead of closure callbacks; replace `SEPARATOR`/`COMMAND_LETTER` regexes with `charCodeAt` range checks.
- **Workloads:** Complex SVG assets and per-frame procedural path strings (which miss `parsedCache` in `path.ts`).
- **Determinism:** 100% bit-identical `PathData`.

---

## Tier C (Real, Lower-Magnitude or Narrower Workloads)

### C1. `crates/supermotion/src/studio_host/captions.rs` — Redundant `joined()` allocs/scans, 3-pass `plain()`, `decode()` clone
- **Lines:** `72` (`decode`), `234-281` (`plain`), `382-425` (`chunk`/`continues`/`joined`), `437` (`in_frames`).
- **Root cause:** `continues()` calls `joined(&cue.text, word)` (allocating a new `String` + scanning `OPENING`/`CLOSING` + recounting all chars) and discards it, then `chunk()` calls `joined(&cue.text, &word)` a second time. `plain()` unconditionally runs 3 full `String` passes (`without_styles`, `without_tags`, `entities`) even when none of `{\`, `<`, `&` appear. `decode()` clones valid UTF-8 instead of returning `Cow<'_, str>`, and `in_frames()` clones every `word.text` despite owning `cue`.
- **Fix:** Track `cue_chars` + boolean `glued(before, word)` and push onto `cue.text` in-place; use `Cow<'_, str>` fast paths in `decode()` and `plain()`; consume `cue.words.into_iter()` in `in_frames()`. Bit-identical.

### C2. `crates/supermotion-3d/src/ik.rs` — Per-frame heap `Vec`s & 34× recomputed `bone.length()` in `bend()`
- **Lines:** `83-131` (`bend`: lines `84`, `95`, `110-118`).
- **Root cause:** Called per frame for `chain > 2` IK (`model.rs:658`). Allocates 2 heap `Vec`s (`bones`, `posed`) even though `MAX_CHAIN = 32` fits on the stack, and recomputes `bone.length()` (`sqrt`) 34× per bone inside the 32-step binary search (`chord`).
- **Fix:** Use stack arrays `[Vec3; 32]` / `[f32; 32]` / `[(f32, f32); 32]` and precompute `lengths` once before the search. 100% bit-identical.

### C3. `tsx/text-motion.ts` — Per-frame `[...word.text].length` spread allocations
- **Lines:** `84-108` (`cueSpans`, line `98`), `114-116` (`wordScale`, line `115`).
- **Root cause:** `wordScale()` (called per lit word per frame in `pop` mode in `motion-text.tsx:437` and `native-studio-eval.ts:437`) allocates `[...word.text]` every frame solely to count Unicode code points. `cueSpans()` (called per frame in `native-studio-eval.ts:435`) repeats `match(/\S+/g)` and `[...text].length` on every frame.
- **Fix:** Use a zero-allocation `codePointLength(str)` helper scanning UTF-16 surrogate pairs. 100% bit-identical.

### C4. `tsx/native-studio-stage-media.tsx` — Per-frame `Set`/array churn & `ancestorsOf` scans in `useStageSound()`
- **Lines:** `166`, `187`, `229-243`.
- **Root cause:** On every 60Hz playback frame, allocates `new Set(layers.map(l => l.id))` and `[...voices.keys()]` inside `queueMicrotask` even when `tracks()` hasn't changed, and calls `mediaAtFrame(store.layers(), layer, ...)` (linear `layerById` ancestor walk) per audio track. `sound.on("progress")` also linearly scans `store.layers().find(...)`.
- **Fix:** Dispose removed voices in a separate `tracks()`-only effect; pre-index layers by id when `store.layers()` changes.

### C5. `tsx/native-studio-stage-style.ts` — Per-layer per-frame default-path allocations in `filterCss()` & `borderOf()`
- **Lines:** `147-154` (`filterCss`), `169-191` (`imageBoxStyle`, `borderOf`, `insetShadowStyle`).
- **Root cause:** `filterCss()` allocates 4 arrays + 2 closures on every layer per frame even when `layer.filters === null && blur <= 0`; `borderOf()` allocates an `outlineOf()` object just to read `.borderWidth ?? 0` (up to 3× per media layer/frame); `shadows.filter(...)` allocates even when `shadows.length === 0`.
- **Fix:** Early return in `filterCss` when `layer.filters === null && blur <= 0` and when `shadows.length === 0`; compute `borderOf()` directly without `outlineOf()`.

### C6. `crates/supermotion/src/progress_lines.rs` & `crates/supermotion/src/kit/files.rs` — Lock held over stdout I/O; discarded file size before `read_to_end`
- **Lines:** `progress_lines.rs:92-97,114-118`; `kit/files.rs:79-112`.
- **Root cause:** `progress_lines.rs` calls `report::emit(&meter.line(now))` (JSON serialization + blocking stdout write/flush) while holding `Mutex<Meter>`, so a slow piped stdout consumer in `tick()` stalls `taker()` on the render loop. `kit/files.rs` fetches `std::fs::metadata` in `verify_file()`, discards the file length, allocates a `Vec` for a 2-byte magic header, and reads up to 32 MiB into `Vec::new()` (capacity 0) instead of pre-sizing `out`.
- **Fix:** Drop the `Meter` mutex guard before `report::emit`; return file size from `verify_file()`, use `[u8; 2]` on stack for `head`, and `Vec::with_capacity(size.min(MAX_TEXT_BYTES))` for uncompressed reads.

---

## Verified Clean / Low-Impact Files (No Action Warranted)
- `crates/supermotion/src/bake/physics/soft.rs` — setup-only, bounded (`MAX_PARTICLES = 10_000`).
- `crates/supermotion/src/bake/physics/vehicle.rs` — zero-alloc per-substep `drive()` and `wheel_poses()`, `partition_point` throttle lookup.
- `crates/supermotion/src/bake/lines.rs` — `#[cfg(test)]`-only synthetic baker (`bake/mod.rs:27`).
- `crates/supermotion/src/registry.rs` — one-shot CLI (`supermotion add`); minor O(F²) `FILES.iter().find` over 66 embedded items (132 files) is <1 ms.
- `tsx/physics.ts` — pure TypeScript types + 1-line identity helper.
- `tsx/schema.ts` — init/edit-time prop validation (minor `Object.keys` on `objectSchema.parse`).
- `tsx/narration.tsx` — mount-time setup (minor repeated `checkTimings` across helpers).