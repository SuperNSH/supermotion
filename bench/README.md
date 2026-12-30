# Benchmark suite

Reproducible wall-time, stage-timing, memory, stream-validation, determinism, and GPU-vs-CPU parity benchmarks for `supermotion`.

## Built-in scenes

| Scene | Resolution | Frames | FPS | What it exercises |
|---|---|---:|---:|---|
| `scenes/simple.tsx` | 1920x1080 | 150 | 30 | Title card, spring entrance, rotating geometric shapes |
| `scenes/kinetic.tsx` | 1920x1080 | 150 | 30 | Kinetic typography, OKLab color interpolation, 20 shadowed spring cards |
| `scenes/hold.tsx` | 1920x1080 | 150 | 30 | Five-slide deck with 80% held frames exercising display-list dedupe |
| `scenes/blur16.tsx` | 1920x1080 | 90 | 30 | Layered CPU blurs, `dropShadow`, `<Layer>` clip/matte/outline/blend, 16-sample motion blur |
| `scenes/4k.tsx` | 3840x2160 | 60 | 30 | 4K layout, OKLCH color interpolation, gradients, and pixel throughput |
| `scenes/webgpu.tsx` | 1920x1080 | 150 | 30 | `nsh-webgpu` `<Canvas>`: 4096 instanced WGSL quads with additive blending under kinetic `<Text>` |
| `scenes/three3d.tsx` | 1920x1080 | 120 | 30 | `<Scene3D>` with PBR meshes, directional PCF shadow map, 4x MSAA (`antialias={2}`), extruded `<Text3D>` |
| `scenes/stress.tsx` | 1920x1080 | 90 | 30 | Multi-layer 2D + `<Scene3D>` + `<Layer>` + kinetic `<Text>` + `sfx:` `<Audio>` (`loudness: -16`) + 4x motion blur |

With `--include-showcase`, `bench/run.py` also includes `examples/showcase/{ripples,sakura,mecha,oil-painting}.tsx` when present. Any arbitrary TSX composition can be benchmarked with `--entry <PATH> --composition <NAME>` (metadata is read automatically via `supermotion compositions --json`).

## Running

Build the release binary first:

```sh
cargo build --release -p supermotion
```

Run the full suite (1 warmup + 3 measured runs per scene at default concurrency and `--concurrency 1`, `--timings` telemetry, `ffprobe` validation on every `.mp4`, `--frame-hashes` determinism checks across `--concurrency 1`, `4`, and default, plus GPU-vs-CPU PSNR/SSIM parity):

```sh
python3 bench/run.py --renderer cpu,auto,gpu --skip-competitors --out-json bench-report.json --out-md bench-report.md
```

Run against an external entry/composition (such as `/content/bench/in-this-town/sm --composition ep02`) or include the showcase scenes:

```sh
python3 bench/run.py --entry /content/bench/in-this-town/sm --composition ep02 --renderer auto,gpu --skip-competitors --out-json ep02-report.json
python3 bench/run.py --include-showcase --renderer cpu,auto,gpu --skip-competitors --qa --out-json bench-report.json
```

Run the Rust golden regression suite (`crates/supermotion/tests/golden_bench.rs`):

```sh
cargo test -p supermotion --test golden_bench
```

### Flags

- `--bin PATH`: path to the `supermotion` binary (defaults to `SUPERMOTION_BIN`, `target/release/supermotion`, or `PATH`).
- `--entry PATH`: arbitrary TSX/app entry to benchmark (repeatable; resolves width, height, fps, and duration via `supermotion compositions --json`).
- `--composition NAME`: composition ID to select from `--entry` (repeatable).
- `--frames RANGE`: optional frame range slice passed to `supermotion render --frames` (for example `0-29`).
- `--scenes NAME,...`: subset of built-in scenes (`simple,kinetic,hold,blur16,4k,webgpu,three3d,stress`).
- `--include-showcase`: append `examples/showcase/{ripples,sakura,mecha,oil-painting}.tsx` when present.
- `--renderer LIST`: `auto`, `cpu`, `gpu`, or a comma-separated list such as `cpu,auto,gpu`.
- `--hardware MODE`: `auto`, `software`, `videotoolbox`, `nvenc`, `qsv`, `amf`, or `vaapi`.
- `--encoder BACKEND`: `auto`, `native`, or `ffmpeg`.
- `--runs N` / `--warmup N` / `--c1-runs N` / `--quick`: sample counts (`--quick` sets warmup=0, runs=1, c1_runs=1).
- `--allow-software-gpu`: opt in to CPU/software GPU adapters (`SwiftShader`, `llvmpipe`, `VMware SVGA`) under `--renderer gpu`.
- `--allow-fallback-warnings`: do not fail the run if a fallback warning appears in `warnings`.
- `--qa`: run `bloodshot qa --frames ... --strict-health --flicker [--audio ...] --json` (full frame rate) and `sm-qa` / `sm_qa` (`tools/sm-qa/`) verification; fails if either binary is missing.
- `--skip-parity` / `--skip-determinism` / `--skip-null` / `--skip-competitors`: skip optional passes.
- `--out-json PATH` / `--out-md PATH`: write JSON (`schema: 3`) and Markdown reports.

## Schema 3 metrics and invariants

Every scene entry in `bench-report.json` (`schema: 3`) and `--timings` records:

- `bundle_ms`: TSX/JS bundling duration in milliseconds.
- `audio_ms`: Audio prepass and mix duration in milliseconds (`audio_prepass_ms` preserved for compatibility).
- `step_ms`: Total JS/engine scene stepping time across frames in milliseconds.
- `paint_ms`: Cumulative frame painting time across worker threads in milliseconds.
- `encode_ms`: Video/audio encoding time in milliseconds.
- `total_ms`: End-to-end render duration in milliseconds.
- `fps`: Rendered frames divided by wall-clock seconds.
- `zero_copy_frames`: Frames handed directly from GPU surface to hardware encoder without CPU pixel readback.
- `vram_bytes`: Peak tracked GPU texture/buffer memory in bytes.
- `size_bytes`: Output `.mp4` size in bytes.
- `psnr`: Minimum GPU-vs-CPU PSNR in dB across sampled frames (`null` when exact / `inf`, or when parity did not run). Threshold: `>= 40.0 dB`.
- `ssim`: Minimum GPU-vs-CPU SSIM across sampled frames. Threshold: `>= 0.995`.
- `renderer_used`: Effective painter (`"cpu"` or `"gpu"`).
- `gpu_adapter`: Selected GPU adapter name (`null` on CPU).
- `encoder_used`: Effective encoder backend/codec (`h264_videotoolbox`, `nvenc_direct`, `h264_nvenc`, `libx264`, `null`, etc.).
- `warnings`: Collected `USER_LOG_TARGET` warnings across all worker threads.
- `ffprobe`: Parsed `ffprobe -v error -show_streams -show_format -of json` stream validation (`width`, `height`, `codec`, `pix_fmt`, `nb_frames`, `duration`, `bit_rate`, `size_bytes`, `audio_codec`).

### Zero-silent-fallback contract

`bench/run.py` fails a run if any of the following occur:
1. `--renderer gpu` reports `renderer_used != "gpu"`, or `--renderer cpu` reports `renderer_used != "cpu"`.
2. `--renderer gpu` selects a software GPU adapter (`gpu_device_type == "cpu"` or `llvmpipe`/`SwiftShader`/`lavapipe`/`VMware SVGA`) without `--allow-software-gpu`.
3. `--hardware videotoolbox`, `nvenc`, `qsv`, `amf`, `vaapi`, or `software`, or `--encoder native` / `ffmpeg`, silently falls back to a mismatched encoder.
4. `--timings` JSON is missing, corrupt, or omits required fields (`renderer_used`, `encoder_used`, positive stage timings/size).
5. Any unexpected fallback warning (`falling back`, `fallback`, `repeating whole frame`, `direct NVENC skipped`, `GPU path tracing fallback`) appears in `warnings` without `--allow-fallback-warnings`.
6. `ffprobe` stream validation (dimensions, codec, `pix_fmt`, `nb_frames`, `fps`, duration, bitrate, size, and expected audio streams) fails on any produced `.mp4`, or determinism frame hashes differ across `--concurrency 1`, `4`, and default.

## Results: Apple M3 Max

Measured on 2026-12-29 with `python3 bench/run.py --renderer cpu,auto,gpu --include-showcase --skip-competitors --quick --qa` on an Apple M3 Max (16 cores, 128 GB RAM, macOS `Darwin arm64`, release build, ffmpeg 9.0.2, `--hardware auto --encoder auto`).

| Scene | CPU (s) | CPU FPS | Auto (s) | Auto FPS | GPU (s) | GPU FPS | GPU vs CPU |
|---|---:|---:|---:|---:|---:|---:|---:|
| `simple` | 0.38 | 391.3 | 0.61 | 244.6 | 0.38 | 394.5 | 1.01x |
| `kinetic` | 0.56 | 267.4 | 0.65 | 229.5 | 0.50 | 300.3 | 1.12x |
| `hold` | 0.33 | 450.9 | 0.35 | 429.4 | 0.34 | 442.9 | 0.98x |
| `blur16` | 5.80 | 15.5 | 1.81 | 49.8 | 0.52 | 173.5 | 11.17x |
| `4k` | 0.56 | 107.7 | 0.57 | 105.6 | 0.59 | 102.0 | 0.95x |
| `webgpu` | 0.44 | 344.0 | 0.41 | 369.1 | 0.41 | 369.1 | 1.07x |
| `three3d` | 4.49 | 26.7 | 0.43 | 281.2 | 0.40 | 300.8 | 11.27x |
| `stress` | 15.80 | 5.7 | 0.55 | 163.9 | 0.47 | 191.5 | 33.62x |
| `ripples` | 0.85 | 106.5 | 0.61 | 148.6 | 0.44 | 206.1 | 1.93x |
| `sakura` | 0.74 | 121.8 | 0.67 | 135.1 | 0.60 | 150.9 | 1.24x |
| `mecha` | - | - | 0.61 | 147.1 | 0.49 | 184.5 | - |
| `oil-painting` | 0.82 | 109.3 | 0.61 | 146.6 | 0.63 | 142.7 | 1.31x |

`mecha` uses `surfaceMaterial` and is recorded in `skipped_scenes` under `--renderer cpu` (`skipped_gpu_only`).

GPU vs CPU parity (1/8th frame sample, thresholds `PSNR >= 40 dB` and `SSIM >= 0.995`):

| Scene | Frames | Min PSNR (dB) | Min SSIM | Result |
|---|---:|---:|---:|---|
| `simple` | 9 | 57.12 | 0.99977 | PASS |
| `kinetic` | 9 | 49.91 | 0.99748 | PASS |
| `hold` | 9 | 64.55 | 0.99994 | PASS |
| `blur16` | 9 | 55.72 | 0.99811 | PASS |
| `4k` | 9 | 37.43 | 0.99758 | FAIL |
| `webgpu` | 9 | 62.12 | 0.99989 | PASS |
| `three3d` | 8 | 45.85 | 0.99852 | PASS |
| `stress` | 9 | 51.98 | 0.99929 | PASS |
| `ripples` | 9 | 51.82 | 0.99901 | PASS |
| `sakura` | 9 | 43.09 | 0.99565 | PASS |
| `oil-painting` | 9 | 36.04 | 0.94228 | FAIL |

All 12 scenes passed `ffprobe` stream validation, fallback checks, and `bloodshot qa --json`. Determinism (`--concurrency 1` vs `4` vs default) passed on 33 of 35 rendered configurations (`oil-painting` failed determinism under `auto` and `gpu`). `4k` measures `37.43 dB` min PSNR on its `184px` title due to Ganesh drawing glyphs `>= 128px` as vector paths with distance-field paths disabled.

