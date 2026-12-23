# Reverse-Engineering a Reference Video in Super Motion

A repeatable workflow for taking a finished motion-graphics video apart frame by frame, measuring its timing and surface optics, and recreating it cleanly in TSX without guessing.

## 1. End-to-End Workflow

Keep all scratch frames, audio extracts, contact sheets and comparison plates under `target/tmp/<project>/` so nothing temporary leaks into git.

### Step 1: Probe streams and extract all frames

Check exact resolution, frame rate, frame count, and audio format before authoring a single line of TSX:

```bash
REF=/path/to/reference.mp4
WORK=target/tmp/re-work
mkdir -p "$WORK/ref" "$WORK/sheets"

ffprobe -v error \
  -show_entries stream=codec_type,codec_name,width,height,r_frame_rate,nb_frames,duration \
  -of default=noprint_wrappers=1 "$REF"

ffmpeg -v error -y -i "$REF" -start_number 0 "$WORK/ref/f_%04d.png"
ffmpeg -v error -y -i "$REF" -vn -c:a copy "$WORK/ref-audio.m4a"
```

Use `-start_number 0` so frame filenames match Super Motion's 0-indexed `useCurrentFrame()` numbers directly.

### Step 2: Find exact beat, hold, and transition boundaries

Build a numbered overview contact sheet and a frame-to-frame motion curve before looking at individual frames.

Overview contact sheet (every 6th frame with frame index burned in):

```bash
ffmpeg -v error -y -framerate 30 -i "$WORK/ref/f_%04d.png" \
  -vf "select='not(mod(n,6))',scale=180:180,drawtext=text='%{frame_num}':x=6:y=6:fontsize=20:fontcolor=white:box=1:boxcolor=black@0.7,tile=11x12" \
  -frames:v 1 "$WORK/sheets/overview_every6.png"
```

Run a lightweight raw-RGB frame diff across regions (for example hero icon band vs lower HUD band) to locate every quiet hold window and every active transition window to the exact frame:

```bash
python3 - <<'EOF'
import subprocess
raw = subprocess.check_output([
    "ffmpeg", "-v", "error", "-i", "/path/to/reference.mp4",
    "-vf", "scale=120:120", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"
])
fb = 120 * 120 * 3
n = len(raw) // fb
for i in range(1, n):
    a, b = raw[(i - 1) * fb:i * fb], raw[i * fb:(i + 1) * fb]
    diff = sum(abs(x - y) for x, y in zip(a, b)) / fb
    if diff > 1.0:
        print(f"f{i:4d}: {diff:5.2f} {'#' * min(40, int(diff * 3))}")
EOF
```

### Step 3: Isolate every hold frame and 30fps transition strip

Once boundaries are known, build two kinds of contact sheets:

1. **Full-resolution hold frames:** open individual 1:1 PNGs for each unique visual state. Thumbnails hide specular streaks, hairline borders, font weights, and z-ordering overlaps.
2. **Contiguous 30fps transition sheets:** tile every consecutive frame across 3–5 transitions (plus intro and outro) with exact source frame numbers burned in:

```bash
START=525
ffmpeg -v error -y -framerate 30 -start_number "$START" -i "$WORK/ref/f_%04d.png" \
  -frames:v 1 \
  -vf "scale=200:200,drawtext=text='%{expr_int_format\\:n+${START}\\:d}':x=6:y=6:fontsize=18:fontcolor=yellow:box=1:boxcolor=black@0.75,tile=8x5" \
  "$WORK/sheets/seq_${START}.png"
```

### Step 4: Measure exact geometry, trajectories, and colours

Never eyeball pixel positions, pill widths, bounce amplitudes, or hex colours from thumbnails. Sample the extracted PNGs directly:

- **Solid-body bounding boxes** (thresholding above ambient glow, e.g. `max(r, g, b) > 135`) give exact resting centers and aspect ratios.
- **Container boxes** (scanning from outer black inward for `max(r, g, b) > 16`) give exact pill height, horizontal padding, border luminance, and top-rim reflection colour.
- **Per-frame Y centroids and widths** across a transition reveal exact jump height, overshoot depth, settle duration, and phase offset between icon motion and HUD motion.
- **Direct RGB point samples** on each colour zone give exact sRGB hex stops.

### Step 5: Iterate with side-by-side comparison plates before full encoding

Render all hold frames and key mid-transition frames in one `supermotion still` invocation (V8 boots once) and stack `REF` beside `OURS`:

```bash
supermotion still examples/showcase/glossy-morph.tsx \
  --composition glossy-morph --system-fonts --renderer gpu \
  --frame 74,120,185,245,300,342,395,455,515,575,635,695,738,14,59,84,142,148,532,537,542,712,716 \
  -o "$WORK/v1/f.png"
```

Stack each reference frame left of the rendered frame with `hstack=inputs=2` and tile them into `compare-holds-v1.png` and `compare-morphs-v1.png`. Fix every discrepancy in grouped passes (`v1` -> `v2` -> `v3`), then run the full `supermotion render` once the stills are tight.

### Step 6: Full render and audio mux

Render the full video with `--renderer gpu` (and `--system-fonts` if matching an installed typeface) and mux the extracted reference audio stream without re-encoding video:

```bash
supermotion render examples/showcase/glossy-morph.tsx \
  --composition glossy-morph --system-fonts --renderer gpu \
  -o "$WORK/video-only.mp4"

ffmpeg -v error -y -i "$WORK/video-only.mp4" -i "$WORK/ref-audio.m4a" \
  -c:v copy -c:a copy -shortest /tmp/supermotion-glossy-recreation.mp4
```

Verify the final MP4 with `ffprobe` and inspect extracted frames from the encoded output to catch colour-space shifts or compression banding.

## 2. What Actually Matters for High-Craft Motion Graphics

- **True 3D SDF (`<Sdf3D>`) vs 2D height-field shaders:** A 2D SDF height-field shader fakes thickness by bending a 2D silhouette normal. That breaks down the moment an icon rotates edge-on (a 2D height field collapses to a flat card or pinches unnaturally), when curved 3D ribbons twist in depth during morphs, or when multi-part icons need separate colored lobes with physical depth. `<Sdf3D>` extracts a real watertight 3D mesh from a composable SDF tree (primitives, `sdf.extrudeSvg` with `depth`/`bevel`/`dome`, `sdf.extrudePolygon`, `sdf.twist`, `sdf.subtract`, `sdf.union`, `sdf.morph`) and renders it inside `<Scene3D>` with real PBR clearcoat, rectangular studio softboxes (`rectArea`), IBL, and HDR bloom.
- **Immiscible unions (`smooth` vs `colorBlend`):** Decoupling geometric blending (`smooth`) from color mixing (`colorBlend`) lets adjacent 3D lobes (such as the Shopping Bag's four quadrants or Drive's three ribbons) merge into one continuous glossy surface while keeping crisp, pure color boundaries right up to the seam (`colorBlend: 0.004`).
- **Self-lit jewel color with `emissiveFromColor`:** Pure Lambertian/PBR shading on dark backgrounds can darken or desaturate colored glass icons. `material.emissiveFromColor` adds a fraction of each vertex's own albedo into the emissive term (`0.45..0.60`), preserving rich jewel saturation across shadowed faces while tight `clearcoatRoughness` (`0.024..0.04`) and narrow `rectArea` strip lights carve razor-sharp white specular ribbons along curved bevels.
- **Grid cadence and phase offsets:** High-craft reels almost always lock to an integer beat grid (here every 60 frames = 2.0s, with 30-frame = 1.0s "Done!" beats). The feel comes from *phase offsets* inside each beat: icon contraction starts at `dt = 0`, pill resize and upward spring jump fire at `dt = 5..6`, old text blurs out at `dt = 6..9`, new text sweeps in left-to-right at `dt = 7..13`, and the whole unit settles with a `+22px` downward overshoot at `dt = 21`.
- **Morph continuity across topologies:** `sdf.morph(from, to, t, { bulge, colorBlend })` smoothly changes genus (e.g., solid star to Google G or Map Pin with an open hole) by twisting both distance fields and pulling through a plump liquid center controlled by `bulge` (`0.4..0.6` keeps sculptural 3D ribbons; `0.9..1.1` forms a fuller droplet).
- **Z-order and surface coupling:** Icons in this style sit directly on or slightly overlap the dark glass pill, casting a centered chromatic top-edge glint and a soft downward radial bleed into the capsule. A uniform full-width border highlight breaks the illusion immediately.
- **Typography weight and unit alignment:** Light/regular geometric sans-serif (`fontWeight: 300`, `64px` inside a `198..218px` capsule) reads completely differently from bold `48px` copy. When using character-by-character reveals, ensure whitespace units stay aligned between initial estimate layouts and Skia's shaped `text-units` response.
- **Determinism and render speed:** Never use `Math.random()` or wall-clock time; verify `1` vs `4` worker frame hashes on both CPU and GPU. Scope transient beat overlays with `<Sequence>` so only active beats mount `<BlurRevealText>` nodes on each frame.

## 3. Case Study: Glossy Morph Reel (`examples/showcase/glossy-morph.tsx`)

### Measured structure

- **Format:** 1080x1080, 30 fps, 762 frames (25.40s), pure `#000000` ground, seamless loop (`f761` returns to `f0`).
- **Pipeline:** Unified `<Scene3D>` + `<Sdf3D>` for all 11 3D icons and liquid morphs, paired with `<GlassPill>` and `<BlurRevealText>` for the lower HUD capsule.
- **Beat starts:** `48` (Star / "Let's go!"), `78` (Google G / "Tracking it down"), `138` (Plane / "Looking up flights"), `198` (Map Pin / "Planning your route"), `258` (Shopping Bag / "Shopping for you"), `318` (Star / "Done!"), `348` (Doc / "Editing your doc"), `408` (Sheets / "Creating analysis"), `468` (Drive / "Updating your files"), `528` (Calendar 31 / "Scheduling it"), `588` (Bananas / "Creating it"), `648` (Gmail M / "Sending your email"), `708` (Star / "Done!"), `742..761` (pill fade-out and star return to center).

### Reusable recipes

- **3D SVG-to-SDF liquid icon:** `sdf.extrudeSvg(PATH, { depth: 0.22, bevel: 0.1, dome: 0.18, color: sdf.zones(...) })` inside `<Sdf3D node={...} resolution={76} material={{ color: "#ffffff", roughness: 0.085, clearcoat: 1, clearcoatRoughness: 0.026, emissiveFromColor: 0.52 }} />`.
- **Immiscible multi-lobe icon:** `sdf.union([yellow, green, red, blue], { smooth: 0.028, colorBlend: 0.004 })` followed by `sdf.subtract(joined, starCut, { smooth: 0.028 })` for crisp internal cutouts.
- **3D topology-changing morph:** `<Sdf3D node={() => sdf.morph(iconA, iconB, progress(), { bulge: 0.55, colorBlend: 0.12 })} resolution={76} rotation={() => [rx, ry, rz]} />`.
- **Chromatic glass HUD pill:** `<GlassPill theme="dark" tint="rgba(25, 25, 28, 0.92)" width={() => w} height={198} rimColor={() => c} rimColors={() => [left, center, right]} rimIntensity={1.0}>` paired with `<BlurRevealText mode="char" driftY={0} maxBlur={10} spread={0.62} />` inside per-beat `<Sequence>` scopes.
