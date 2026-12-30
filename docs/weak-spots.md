# Weak spots

What this project does badly today, worst for a user first. Each entry says what happens, what it costs and what would
fix it. "Read" means the code was read and nothing was measured. Delete an entry when it is fixed. S, M and L are rough sizes.

## Speed

- **Some path-traced scenes still run on the CPU.** `quality={{ mode: "path" }}` uses the graphics card under `--renderer gpu`,
  but caustics, light maps, light groups, a lens and some material maps send the frame to the CPU. A 1080p frame at 64
  samples took 35 s there on a busy M3 Max, and 960x540 with 12 to 20 samples 6 to 12 s on a Ryzen 5 5600H laptop. The list:
  [plans/gpu-path-tracing.md](plans/gpu-path-tracing.md). M
- **Smoke, ripples and reaction-diffusion use one CPU thread** (`crates/supermotion/src/bake/grid/`). Read. The result is
  cached, so it is paid after each change. M for threads, L for the card
- **Encoding on Windows and Linux is done in software.** With ffmpeg there is no NVENC, QSV, AMF or VAAPI. Read. M
- **Video clips are decoded and converted on the CPU**, on up to 6 threads, HDR tone mapping included. A 4K HDR frame takes
  about 50 ms to convert on an M3 Max. L
- **At most 8 frames are painted at once, 4 with `--renderer gpu`**, however many cores there are. Read; nobody wrote down
  why. S

## Output

- **The default bit rate ignores the picture size.** The built-in encoders of macOS and Windows and hardware encoders use
  12 Mbit/s for 540p and for 4K, so small videos are large and 4K gets too little. NVIDIA's encoder on Windows also fills up
  to that rate: 20 s at 320x180 came out at 30 MB. ffmpeg's software encoders are not affected. M
- **The sun of a `Scene3D` sky looks blocky.** The sky is a 512x256 picture, so one of its pixels covers about 18 at 1080p.
  Drawing the disc on its own would fix it. M
- **A 360 video is not marked as one**, so players show it flat until another tool adds the tag. S

## Silent surprises

- **A render does not say which renderer it used.** `--renderer auto` goes to the CPU without a word when the graphics card
  fails, and a software adapter counts as a card. `doctor` does not name the adapter. S
- **The warning for a missed `audio.loudness` target is only printed on stderr.** The MCP `render` result and `--json` on stdout
  leave it out. S
- **A motion blur sample that cannot be drawn is dropped** and the whole frame takes its place, without a warning. S

## Refused input

- **`batch` takes no quality, codec, encoder, renderer or concurrency flags**, and sets the render up again for every row. S
- **Path tracing refuses common scenes**: fog, contact shadows, volumes, fur, sprites, lines and custom materials. M
- **Lottie files fail** with Arabic and other joined scripts, colour emoji, web images or adjustment layers. L
- **`ClipTo` fails on a path with more than 320 points**, which a detailed logo can have. M

## Tests that can pass without testing

- The 2D graphics card tests skip on Windows in CI, because its machines have no Vulkan. A software Vulkan driver would
  fix it. M
- Tests that need ffmpeg skip and pass when it is missing. S
- The `latest` build does not wait for the tests. S
