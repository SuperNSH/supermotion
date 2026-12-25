# Cutting a person out of a video in pure Rust (step 1 of plan 12)

Result: it works on this Mac, with one runtime and one model file. The `rten` crate runs the full MODNet model (25.9 MB) and cut out a drawn person almost exactly. `tract-onnx` runs it too but needs a C compiler and adds 24.6 MB to a program. The small MODNet file (6.6 MB) leaves holes in the person under both.

**Not judged: quality on real people.** The repository has no picture of a person and none was downloaded. The person in these tests was drawn by the program: smooth skin, a cap of hair with a hard edge, one pose, a soft background. Loose hair, moving hands, several people and dim rooms were not tried.

Recommendation: build `prep matte` with `rten` and the full model, after the two checks under "Before building it". Do not offer the small file, and do not use tract.

Run on 2026-12-25. Machine: Mac15,8 (Apple M3 Max, 16 cores, 128 GB), macOS 27.2, rustc 1.100.1. Other builds were running (load average 12 to 42), so timings are on the high side. Nothing here is part of supermotion: the program is `spikes/ml-matte`, outside the workspace.

## What ran

`rten` 0.28.0 and `tract-onnx` 0.23.12 on the two ONNX files of Xenova/modnet, loaded as they are:

| file | bytes | sha256 |
| --- | --- | --- |
| `model.onnx` (full) | 25,888,640 | `07c308cf0fc7e6e8b2065a12ed7fc07e1de8febb7dc7839d7b7f15dd66584df9` |
| `model_quantized.onnx` (small) | 6,632,188 | `92e49898c3e05a6d7a944fc67a8cb87c4aad754ffb6ebd949528c7d1105fee3a` |

The pictures were the drawn person at 512x512 and 896x512, the same room without the person, and four pictures from the repository at 512x512 or 896x512: a frame of `clip.mp4`, a frame of `moving.mp4`, `orb.png` and a showcase still. The drawing also gives the exact cut-out, so a matte can be checked against it.

```
cd spikes/ml-matte
ML_MATTE_MODELS=<folder with both files> cargo test --release
cargo run --release -- run rten:<model.onnx> --frames 8 --threads 8 --sheet out.png
cargo run --release -- compare rten:<model.onnx> tract:<model.onnx> --picture wide
```

## Against the plan's bar

| bar | rten, full model | tract, full model |
| --- | --- | --- |
| (a) runs on six platforms, Rust 1.97 and 1.99.1 | **not tested**: ran on arm64 macOS only, built with 1.100.1, type-checked with 1.98.1 | not tested |
| (a) no new C or C++ build step | pass: no `cc`, `cmake`, `bindgen` or `pkg-config` in the tree | **fail**: `tract-linalg` assembles kernels through `cc`, and compiles C files for arm64 Linux |
| (b) mean at most 1 level of 255, 99.9% within 4 | **not tested** against ONNX Runtime, which is not installed here. Against tract: mean at most 0.0032, largest 2, 100% within 4 | the same, against rten |
| (c) same bytes on repeated runs and with 1, 2 and 8 workers | pass, also with 1, 2 and 8 threads inside one frame | pass, the same |
| (d) at most 2 s per 512-pixel frame, at most 2 GB | pass on this Mac; x86-64 Linux not tested | pass on this Mac |
| (e) adds at most 10 MB | pass: 3,318,784 bytes | **fail**: 24,595,088 bytes |

(b) The two runtimes share no code for the model's arithmetic, so their agreement is good evidence that both compute it correctly. It does not replace the reference.

(e) is the growth of the stripped release build of the spike program (542,352 bytes without a runtime; 3,861,136 with rten; 25,137,440 with tract), with supermotion's release settings. The growth of supermotion itself was not measured.

## Do the runtimes agree

Differences between rten and tract on the same input, in levels of 255:

| picture | full: mean | full: largest | small: mean | small: largest | small: within 4 |
| --- | --- | --- | --- | --- | --- |
| drawn person, 512x512 | 0.0000 | 1 | 1.9570 | 236 | 96.07% |
| drawn person, 896x512 | 0.0000 | 1 | 0.0927 | 70 | 99.42% |
| empty room | 0.0000 | 0 | 0.0000 | 0 | 100% |
| `clip.mp4` | 0.0032 | 2 | 0.0174 | 28 | 99.88% |
| `moving.mp4` | 0.0000 | 1 | 0.0004 | 2 | 100% |
| `orb.png` | 0.0000 | 1 | 0.0000 | 1 | 100% |
| showcase still | 0.0004 | 1 | 0.5938 | 191 | 98.41% |

The small file misses the bar on four of the seven. Which runtime is nearer to ONNX Runtime there is not known. tract loads the small file only when told to ignore the shapes stored in it (`with_ignore_value_info`).

## Speed and memory

Median seconds per frame of 5, and peak memory of the whole process, at load average 12 to 18. Loading rten takes under 0.05 s; tract takes 0.1 to 1.1 s.

| | 512x512, 1 thread | 512x512, 8 threads | 896x512, 1 thread | 896x512, 8 threads |
| --- | --- | --- | --- | --- |
| rten, full | 0.55 s, 208 MB | 0.14 s, 220 MB | 1.06 s, 357 MB | 0.32 s, 375 MB |
| tract, full | 0.36 s, 311 MB | 0.20 s, 345 MB | 0.78 s, 542 MB | 0.39 s, 583 MB |
| rten, small | 0.54 s, 249 MB | 0.16 s, 267 MB | | |
| tract, small | 1.33 s, 482 MB | 1.19 s, 479 MB | | |

- 896x512 is what a 16:9 clip becomes. At that rate (3.1 frames per second) a 10 s clip at 30 fps takes about a minute and a half, without decoding, resizing or encoding.
- With the machine busier (load average up to 42) rten took up to 1.9 s for one 512x512 frame and 2.2 s for one 896x512 frame on one thread.
- Eight workers with one thread each used 1.34 GB with rten and the full model. One worker with eight threads uses 220 MB and gives the same bytes, so the plan's "one thread per inference" is not needed.
- In rten the small file is hardly faster than the full one.

## What the mattes look like

- Full model, drawn person: head, ears, neck, shoulders and arms are right. Over 24 frames of the person moving sideways the mean difference from the exact cut-out stayed between 0.34 and 0.48 levels, and 98.6% to 98.8% of pixels were within 4. The rest is edge pixels and a ragged gap in the last few rows at the bottom of the picture.
- Small model, drawn person: a missing piece of hair and large holes in the shirt. The mean difference from the exact cut-out is 5.9 levels with rten and 5.6 with tract. Someone would see this at once.
- Empty room: an empty matte.
- Pictures without a person can still give a matte. On the showcase still the model kept most of the pink card, on `clip.mp4` a patch of dark background. It is a model for people, and it does not say "no person here".

## Other findings

- rten brings 12 packages that are not in supermotion's `Cargo.lock` under any version. All licences in its tree are MIT or Apache-2.0, plus Unicode-3.0 for `unicode-ident`. rten asks for Rust 1.94.
- rten's int8 code for x86-64 processors without VNNI says in its source that it can saturate, which gives wrong sums. That is one more reason to leave the small file out.
- `cargo check` with rten passed for Linux (x86-64 and arm64, glibc and musl), Windows (`x86_64-pc-windows-msvc`, `x86_64-pc-windows-gnu`, `aarch64-pc-windows-gnullvm`) and macOS (both). A check compiles and does not link or run. `aarch64-pc-windows-msvc` is not installed here.
- `cargo check` with tract failed for all four Linux targets, `x86_64-pc-windows-msvc` and `aarch64-pc-windows-gnullvm`: this Mac has no C toolchain for them. It passed for macOS and for `x86_64-pc-windows-gnu`.

## Before building it

1. Judge real footage. Three or four short clips of real people (loose hair, moving hands, a dim room, two people), cut out with this program and looked at by eye, flicker included. If they look poor, stop here; nothing else depends on it.
2. Run the spike on the six release platforms, with the x86-64 Linux time and a comparison with ONNX Runtime. This is the plan's `ml-spike.yml`, which was not written.

If both are good, the work left is steps 2 and 3 of the plan. The docs for the feature should say that the model is for people, that it works at 512 pixels on the short side, so edges will be softer than a 1080p picture, and that the baked matte belongs in the project because another processor may bake slightly different bytes.

## Not checked

- Any real person, any real video, and flicker on either.
- Any other platform or processor, and whether bytes match between them.
- The model's page: licence and revision were taken from the plan and the download step. The hashes above are of the files used.
- The whole path from a video file to a matte video, and the TSX in the plan that puts a title behind a person.
- Silero VAD and Kokoro, which the plan also wants to know about.
