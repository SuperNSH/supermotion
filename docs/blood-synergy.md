# Blood & Bloodshot Synergy Assessment

## Verified Capabilities & Status

Both toolchains were installed and verified locally on macOS Apple Silicon:

- **`anomalyco/blood` (`blood 0.0.26`, `#26b18274`, MIT, pre-alpha)**:
  - Compiles standalone native binaries, WebAssembly, and C-ABI libraries (`--emit cdylib`/`staticlib` + `--emit-header`), with incremental `blood check`, algebraic effect/capability tracking (`needs { ... }` / `fails { ... }`), `blood lint`, and deterministic `blood test`.
  - Ships `std.json` (`std.json.Value`, `std.json.Cursor`, `std.json.Writer`, `@derive(std.Json)`), `std.sys.Process` / `std.sys.which`, and first-party packages (`motion`, `shader`, `timeline`, `audio`, `verify`).
- **`anomalyco/bloodshot` (`bloodshot 0.1.1`, MIT)**:
  - Pure-Blood code-first film studio built around deterministic timeline curves (`BeatGrid`, `CompiledTimeline` in `src/core/anim/`), painterly shading stamps (`InkWater` in `src/shading/stamps/`), and standalone QA/inspection subcommands:
    - `bloodshot qa --json`: runs WCAG 2.3.1 photosensitivity checks (`--frames`, `--fps`, `--max-flashes`, `--small-patch`, `--strict-small-patch`, `--strict-health`), pairwise temporal flicker & patch-pop checks (`--flicker`), loop-seam checks (`--seam`, `--join`), and signal-level BS.1770 audio QA (`--audio`, `integrated_lufs`, `true_peak_dbtp`, `lra_lu`, `click_count`, `clipped_samples`, `seam_ok`, `sof`/`eof` edge chops, and `--cues` A/V sync within `+-150 ms`). Verified live: when QA checks fail, `bloodshot qa --json` exits `1` while still writing the full JSON report to stdout.
    - `bloodshot probe --json`: dumps engine limits, AgX transfer curve semantics, Material3D map rules, and `BLOODSHOT_*` runtime knobs.
    - `bloodshot image`: supports `crop`, `grid`, `probe`, `exr2png`, and `deflicker`. Note: `bloodshot image flash-limit` is not a subcommand in `bloodshot 0.1.1` (`unknown subcommand 'flash-limit'`); WCAG flash gating lives under `bloodshot qa` and temporal deflickering lives under `bloodshot image deflicker`.

## Architectural Boundary: Keep Core Rendering in Rust, Build QA Tooling in Blood

Rewriting `supermotion` in Blood is rejected:

- `blood` is pre-alpha (`0.0.26`) with no language or stdlib stability guarantee across compiler vintages.
- `supermotion`'s core stack—pinned `nsh-* =0.11.0`, `nsh-webgpu =0.4.0`, `nsh-skia-safe =0.158.2`, `rapier3d =0.36.1` (`enhanced-determinism`), QuickJS scene stepping, Metal/VideoToolbox zero-copy on macOS, and Vulkan/direct NVENC on Linux—already delivers deterministic `--renderer cpu` frame hashes and hardware-accelerated `--renderer gpu` throughput. Rewriting it would risk cross-OS determinism and duplicate mature media/GPU bindings without rendering gains.

Targeted components and patterns worth adopting:

1. **Blood-authored post-run QA & benchmark gatekeeper (`tools/sm-qa/`)**: a compiled Blood binary (`sm_qa`) using `std.json` and capability-checked `std.sys.Process` / `std.sys.Fs` that validates already-generated benchmark/timings JSON artifacts, checks regression budgets against a baseline, checks `BeatGrid` cue alignment, and wraps `bloodshot qa --json`.
   - **What Python (`bench/run.py`) owns**: invoking `supermotion render` / `supermotion frames`, measuring wall/CPU/RSS times, requiring non-corrupt `--timings` JSON with real positive stage timings and explicit `renderer_used`/`encoder_used`, running live `ffprobe` validation on every `.mp4` (dimensions, codec, `pix_fmt`, `nb_frames`, FPS, duration, bitrate, size, and expected audio streams), enforcing zero-silent-fallback checks across `--renderer`, `--hardware`, `--encoder`, and warnings, verifying 1T/4T/default frame-hash determinism, computing GPU vs CPU PSNR/SSIM parity via `ffmpeg`, and running `bloodshot qa` (at full frame rate with `--strict-health`, `--flicker`, and `--audio` when present) plus `sm-qa` when `--qa` is passed.
   - **What `sm-qa` owns**: post-run JSON schema and invariant enforcement (`schema` 2 or 3, positive required timings/size, `scenes[].status`, `skipped_scenes`, `ffprobe`, `fallback_check`, `determinism`, non-empty `parity[]` thresholds), `--baseline` slowdown/FPS-drop regression budgets, `BeatGrid` cue timing alignment, and `bloodshot qa --json` invocation/ingestion. It does not render scenes, run `ffprobe`, compute PSNR/SSIM, or hash frames.
   - `cargo test --workspace` and default `bench/run.py` runs retain zero dependency on Blood; passing `--qa` to `bench/run.py` requires both `bloodshot` and `sm-qa` and fails explicitly if either is missing.
2. **Design patterns from `bloodshot`**:
   - **`BeatGrid` beat-locked cue verification**: validates cue timestamps against `(bpm, offset_ms, tolerance_ms)` in `tools/sm-qa/`.
   - **`bloodshot qa --json` aggregation**: external WCAG 2.3.1 flash/flicker/health and BS.1770 audio QA pass aggregated into the `sm-qa` report when `bloodshot` is on `PATH`.
   - **`InkWater` painterly stamp concepts**: edge-bleed and pigment accumulation insights applied to `supermotion`'s WGSL artistic presets (`ArtisticFx.oilPaint` / `ArtisticFx.inkWash` in `tsx/artistic.tsx`, also exported as `oilPaint` / `inkWash`) rather than importing `bloodshot`'s renderer.

## `tools/sm-qa` CLI & JSON Contract

Build & verify `tools/sm-qa/`:

```sh
cd tools/sm-qa
blood check
blood lint
blood test
blood build
```

Invocation:

```sh
sm-qa [verify] [OPTIONS]
```

### Flags

- `--bench-report PATH`: verify `bench/run.py --out-json` (enforces `schema` `2` or `3`). Checks `scenes[].status`, `scenes[].timings` positive stage/size metrics, `scenes[].determinism` when checked, `scenes[].ffprobe` and `scenes[].fallback_check` (required in schema `3`), `skipped_scenes`, and non-empty `parity[]` thresholds.
- `--timings PATH`: verify a standalone `supermotion --timings` JSON file (repeatable). Enforces finite, strictly positive values for `bundle_ms`, `step_ms`, `paint_ms`, `encode_ms`, `total_ms`, `fps`, and `size_bytes`, and finite non-negative values for `audio_ms`, `zero_copy_frames`, and `vram_bytes`.
- `--baseline PATH`: compare against a previous `bench-report.json` or `--timings` JSON and fail if `wall_median_s` / `total_ms` slows down or `fps_median` drops past `--max-regression-pct` (default `15.0`).
- `--max-regression-pct PCT`: allowed regression percentage (default `15.0`).
- `--min-psnr DB`: minimum GPU vs CPU PSNR in dB (default `40.0`; `null` in `psnr_min_db` represents `inf` and passes).
- `--min-ssim VAL`: minimum GPU vs CPU SSIM (default `0.995`).
- `--strict-warnings`: fail if `warnings` arrays are non-empty.
- `--allow-empty-parity`: allow empty `parity: []` only on single-renderer reports (still fails when both `cpu` and `gpu` renderers ran).
- `--beat-bpm BPM`, `--beat-offset-ms MS` (default `0.0`), `--beat-tol-ms MS` (default `35.0`), `--beat-cues SPEC` (`0.5,1.0`, `500ms`, or `name:sec,...`): enforce `BeatGrid` alignment.
- `--bloodshot-frames DIR`, `--bloodshot-audio WAV`, `--bloodshot-fps FPS` (default `30`), `--bloodshot-cues SPEC`: invoke `bloodshot qa ... --strict-health --flicker --json` when `bloodshot` is on `PATH`. If `bloodshot` is missing, records `bloodshot_qa` as `skipped` unless `--require-bloodshot` is set.
- `--bloodshot-qa-json PATH`: ingest a pre-captured `bloodshot qa --json` output file.
- `--json`: emit a single RFC 8259 JSON object on stdout.

### Exit Codes

- `0`: all executed checks passed (or skipped when optional `bloodshot` is absent).
- `1`: one or more QA, metric, parity, regression, `BeatGrid`, or `bloodshot qa` checks failed.
- `2`: invalid CLI usage, file I/O error, or malformed JSON input.

### JSON Output (`--json`)

```json
{
  "schema": 1,
  "passed": true,
  "checks": [
    {
      "name": "timings:simple:auto",
      "status": "passed",
      "passed": true,
      "detail": "all 10 required metrics valid"
    }
  ],
  "summary": {
    "total": 1,
    "passed": 1,
    "failed": 0,
    "skipped": 0
  },
  "bloodshot": null,
  "errors": []
}
```

`bench/run.py --qa` invokes `sm_qa` (or `sm-qa` on `PATH` / `tools/sm-qa/sm_qa`) with `--bench-report ... --json` and calls `bloodshot qa --frames ... --strict-health --flicker [--audio ...] --json` at full frame rate, failing explicitly if either binary is missing, while keeping default `bench/run.py` runs and `cargo test --workspace` completely free of Blood dependencies.
