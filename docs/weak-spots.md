# Weak spots

What this project does badly today, worst for a user first. Each entry says what happens, what it costs and what would
fix it. "Read" means the code was read and nothing was measured. Delete an entry when it is fixed. S, M and L are rough sizes.

## Speed

- **Path tracing runs on the CPU.** `quality={{ mode: "path" }}` never uses the graphics card. A 1080p frame at 64 samples took
  35 s on a busy M3 Max. At 960x540 with 12 to 20 samples a Ryzen 5 5600H laptop took 6 to 12 s a frame. Plan:
  [plans/gpu-path-tracing.md](plans/gpu-path-tracing.md). L
- **A bake simulates the whole composition.** `physics()` and `gridSim()` have no length of their own, so an 8 second cloth
  scene in a 120 second video simulates 120 seconds, without progress. One still took 39.7 s instead of 4.8 s. Until it is
  fixed, render the scene on its own and play it with `<Video>`. M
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
- **A 360 video is not marked as one**, so players show it flat until another tool adds the tag. S

## Silent surprises

- **A render does not say which renderer it used.** `--renderer auto` goes to the CPU without a word when the graphics card
  fails, and a software adapter counts as a card. `doctor` does not name the adapter. S
- **`audio.loudness` can miss its target without a warning.** A video that asked for -16 LUFS came out at -20.6. S
- **A motion blur sample that cannot be drawn is dropped** and the whole frame takes its place, without a warning. S

## Refused input

- **`batch` takes no quality, codec, encoder, renderer or concurrency flags**, and sets the render up again for every row. S
- **Path tracing refuses common scenes**: fog, contact shadows, volumes, fur, sprites, lines and custom materials. M
- **Lottie files fail** with Arabic and other joined scripts, colour emoji, web images or adjustment layers. L
- **`ClipTo` fails on a path with more than 320 points**, which a detailed logo can have. M

## Tests that can pass without testing

- The 3D graphics card tests skip and pass when there is no card, even with `NSH_REQUIRE_GPU=1`. S
- `NSH_REQUIRE_GPU` is not set on Windows in CI, so graphics tests may skip there. M
- Tests that need ffmpeg skip and pass when it is missing. S
- The release smoke test only checks that the video file is not empty, and the `latest` build does not wait for the tests. S
