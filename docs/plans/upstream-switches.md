# Upstream switches

Workarounds this repo carries until an upstream release lands. Each entry says what we do today, what we wait
for, and what to change when it ships.

## nsh-skia-safe back to skia-safe

Today the workspace depends on `skia-safe = { package = "nsh-skia-safe", version = "=0.158.0" }` (`Cargo.toml`),
a vendored rust-skia build, with `textlayout`, `svg` and `webp`. `crates/nsh-render/Cargo.toml` adds `ganesh` and
`metal` on macOS, and `ganesh` and `vulkan` on Linux and Windows.

It carries two changes that upstream has not released:

- [rust-skia/rust-skia#1405](https://github.com/rust-skia/rust-skia/pull/1405): callbacks on `FlushInfo`.
- [rust-skia/rust-skia#1406](https://github.com/rust-skia/rust-skia/pull/1406): renamed symbols for the libraries
  Skia bundles, so they do not collide with other copies linked into the same binary.

When a skia-safe release contains both:

1. Point the workspace dependency at that `skia-safe` version, with the same features, and drop the `package` rename.
2. Check that each platform's feature set has a published prebuilt binary; otherwise CI builds Skia from source.
3. Run `just check`, `just test` and `cargo clippy -p nsh-render --all-targets --target x86_64-unknown-linux-gnu`, which
   checks the Vulkan code from a Mac.

## Text in perspective on the GPU

For text in perspective, Skia's Ganesh backend draws distance field glyphs, and its shader takes screen derivatives of the
sampled distance (`GrDistanceFieldA8TextGeoProc`). At a glyph's edge those samples reach past the glyph into atlas texels
that Skia never cleared (`GrDrawOpAtlas::activateNewPage`). With Mesa's lavapipe the pixels then change from run to run:
with image memory filled with one value, 6 renders of `gpu-tilted-text.tsx` were identical, and another value gave other
pixels.

Skia's main branch keeps those samples inside the glyph since 2026-12-22
([8831a82](https://github.com/google/skia/commit/8831a82139b0eaffb1c013ef8a477c70ec6545d3)). The branches up to
`chrome/m161` do not have it, and we have not run our text with it.

`paint_text` in `crates/nsh-render/src/gpu_context.rs` draws such text on the CPU and gives the canvas the picture.

When `nsh-skia-safe` or `skia-safe` contains that commit, let `paint_text` draw on the GPU again only if
`text_tilted_in_perspective_hashes_the_same_frames_for_any_painter_count` passes on Linux. The glyph's place in the atlas
also changed the rounding, which needed `free_gpu_resources` before each text.

## Typesetting every text again after a layout

nsh-core 0.11.0 keeps a text's layout while its rounded content box stays the same (`flush_text` in `core/layout.rs`),
but typesets it at the width before rounding (`typeset_width`). In a box of animated fractional width, aligned text then
sits where an earlier frame put it, and a wrapped text can keep an earlier frame's line breaks.
`Driver::typeset_afresh` calls `EngineControl::fonts_changed` after each step that ran a layout, which drops what the
core kept.

When a release also compares the width a text was typeset at, delete `typeset_afresh` and run
`cargo test -p supermotion --test text_start_frame`, which fails while the core still keeps such a layout.

## nsh-webgpu from a git commit (done)

`nsh-webgpu = "=0.4.0"` comes from crates.io in `[workspace.dependencies]`, and requires `nsh-core ^0.11.0`
and `wgpu ^30`. `cargo tree -i nsh-core` shows one copy (`0.11.0`) and `cargo tree -i wgpu@29` finds nothing.
