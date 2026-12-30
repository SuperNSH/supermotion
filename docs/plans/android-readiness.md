# Android ARM64 (`aarch64-linux-android`) Readiness Audit

Audit of `Cargo.toml`, `nsh-render`, `nsh-media`, `supermotion-3d`, and `supermotion` for targeting `aarch64-linux-android` (both Termux CLI and embedded Android NDK app runtimes).

## Already Ready

- **NEON SIMD `cfg` guards:** All cross-platform NEON paths use `#[cfg(target_arch = "aarch64")]` (or `#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]` in `nsh-media/src/yuv.rs`) rather than `target_os = "macos"`:
  - `crates/nsh-render/src/blend.rs` (`accumulate_opaque_neon`, `accumulate_general_neon`)
  - `crates/nsh-render/src/painter.rs` (NEON blur & alpha kernels)
  - `crates/nsh-media/src/planes.rs` (`plain_row_neon`)
  - `crates/nsh-media/src/yuv.rs` (`simd_neon`)
- **TLS & root certificates:** `Cargo.toml` configures `ureq` with `rustls-no-provider` + `rustls-webpki-roots` and `rustls` with `ring`. Bundled Mozilla roots avoid Android's `/system/etc/security/cacerts` differences, and `ring` compiles without CMake under NDK clang.
- **Vulkan ICD hook:** `crates/nsh-render/src/vulkan_icd.rs` and `crates/supermotion-3d/src/gpu/icd.rs` are strictly `#[cfg(target_os = "linux")]` (headless desktop NVIDIA `.init_array` workaround). On Android they compile as clean no-ops, letting Android's native `libvulkan.so` loader handle Adreno/Mali/Xclipse directly.
- **Media crate gating:** `crates/nsh-media/src/lib.rs` and `encoder.rs` gate `apple`, `windows`, `gstreamer`, and `nvenc_direct` on their respective desktop OSes, and `ffmpeg.rs`/`decode.rs` only use `std::os::unix::process::CommandExt::process_group(0)` under `#[cfg(unix)]` (keeping `libc` `F_SETPIPE_SZ` Linux-only). Android cleanly falls through to `FfmpegEncoder`.

## Fixed Here

- **System font directories (`crates/supermotion/src/remote.rs`, `crates/supermotion/src/doctor.rs`):** Added `target_os = "android"` font paths (`/system/fonts`, `/product/fonts`, `/system_ext/fonts`, `/data/fonts/files`, `$PREFIX/share/fonts`, `$HOME/.local/share/fonts`) instead of falling into Linux `/usr/share/fonts`.
- **Android `fonts.xml` fallback (`crates/nsh-render/src/fonts.rs`):** `system_font_mgr()` uses Skia's native `FontMgr::new()` first and, on Android builds where the default `FontMgr` has no system faces (e.g., empty/custom Skia builds or Termux chroots), falls back to parsing `/system/etc/fonts.xml` and `/system/etc/font_fallback.xml` plus scanning Android font directories into a `TypefaceFontProvider`.
- **Doctor GPU backend probe order (`crates/supermotion/src/doctor.rs`):** Probes `VULKAN` before `GL` on `android`, matching `linux`.

## Remaining Blockers & Follow-Up Work

1. **Skia Ganesh + Vulkan on Android (`nsh-skia-safe` + `nsh-render`):**
   - `crates/nsh-render/Cargo.toml` enables `skia-safe` features `["ganesh", "vulkan"]` and `ash` only under `cfg(any(target_os = "linux", target_os = "windows"))`.
   - `crates/nsh-render/src/{gpu.rs,gpu_context.rs,gpu_lane.rs}` compile the stub `Native` on Android (`ganesh_available()` always returns `NO_GANESH`), so `--renderer gpu` is unavailable until `nsh-skia-safe` ships Android ARM64 prebuilts (or NDK build support with `textlayout,svg,webp,ganesh,vulkan`) and `target_os = "android"` is added alongside `linux`/`windows` for Vulkan/Ganesh (keeping Linux-only `VulkanExternalBuffer` / NVENC gated on `target_os = "linux"`).
   - `crates/nsh-render/src/shader_cache.rs` and `crates/supermotion-3d/src/gpu/mod.rs` return `None` for disk pipeline/shader cache directories on Android; add `XDG_CACHE_HOME` / `HOME` / `TMPDIR` fallback when wiring Android GPU support.
2. **Global allocator (`mimalloc` `override` on Bionic):**
   - `Cargo.toml` enables `mimalloc = { ..., features = ["override"] }`, used as `#[global_allocator]` in `crates/supermotion/src/main.rs`. Symbol-overriding Bionic's `malloc`/`free` can fail to link or crash during early init on Android NDK; switch Android to `#[cfg(not(target_os = "android"))]` or drop `override` on Android.
3. **QuickJS JIT W^X / SELinux (`quickjs-jit = "=0.153.3"`):**
   - Verify `quickjs-jit-sys` cross-compiles cleanly with NDK clang and respects Android API 29+ SELinux `execmem` restrictions (must fall back cleanly to interpreter mode when `PROT_EXEC` anonymous mappings are denied).
4. **Upstream NSH crates & NDK toolchain:**
   - `nsh-base`, `nsh-bundler`, `nsh-core`, `nsh-engine`, `nsh-gpu`, `nsh-js`, `nsh-webgpu` must build for `aarch64-linux-android`.
   - Cross-compilation requires Android NDK `CC_aarch64_linux_android`, `CXX_aarch64_linux_android`, `AR_aarch64_linux_android`, and `CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER` for C/C++ deps (`ring`, `zstd-sys`, `quickjs-jit-sys`, `skia-bindings`), plus linking `liblog`/`libandroid`/`libc++_shared`.
5. **Runtime environment (`TMPDIR`, `FFMPEG`, preview):**
   - Standard Android app sandboxes have no writable `/tmp` or `/data/local/tmp`; the host app (or Termux) must export `TMPDIR` (and `SUPERMOTION_CACHE`) to a writable app cache directory before calling `supermotion`.
   - Without a native MediaCodec encoder in `nsh-media`, video encoding on Android requires a bundled or Termux `ffmpeg`/`ffprobe` binary (or `FFMPEG`/`FFPROBE` env vars).
   - `cli.rs::open()` falls back to `xdg-open` and `capture.rs` checks desktop Chromium paths; headless render/still/frames/strip/MCP paths do not depend on them.
