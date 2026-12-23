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

- **Grid cadence and phase offsets:** High-craft reels almost always lock to an integer beat grid (here every 60 frames = 2.0s, with 30-frame = 1.0s "Done!" beats). The feel comes from *phase offsets* inside each beat: icon contraction starts at `dt = 0`, pill resize and upward spring jump fire at `dt = 5..6`, old text blurs out at `dt = 6..9`, new text sweeps in left-to-right at `dt = 7..13`, and the whole unit settles with a `+22px` downward overshoot at `dt = 21`.
- **Self-lit faces vs muddy diffuse domes:** Standard Lambertian/wrap shading (`0.22 + 0.62 * wrap^2`) darkens the underside and desaturates jewel colours. Modern "liquid glass" icons keep the interior face luminous (`0.92..1.0`), avoid uniform white edge halos, and communicate 3D thickness with narrow bevel specular streaks at two opposing diagonal angles (`(+0.68, -0.73)` and `(-0.68, +0.73)`).
- **Morph continuity:** A plain smooth-minimum blend between two complex silhouettes often looks messy. Contracting Icon A into a glossy 3D spherical marble around `progress = 0.5` (with spherical dome specular, chromatic Fresnel, and swirled colour blending) and blooming out into Icon B keeps every transition clean regardless of topology.
- **Z-order and surface coupling:** Icons in this style slightly overlap or sit millimeters above the dark glass pill, casting a centered chromatic top-edge glint and a soft downward radial bleed into the capsule. A uniform full-width border highlight breaks the illusion immediately.
- **Typography weight and unit alignment:** Light/regular geometric sans-serif (`fontWeight: 300`, `64px` inside a `218px` capsule with ~`86px` horizontal padding) reads completely differently from bold `48px` copy. When using character-by-character reveals, ensure whitespace units stay aligned between initial estimate layouts and Skia's shaped `text-units` response.
- **Determinism and render speed:** Never use `Math.random()` or wall-clock time; verify `1` vs `4` worker frame hashes on both CPU and GPU. Scope transient beat overlays with `<Sequence>` so only active beats mount `<BlurRevealText>` nodes on each frame.

## 3. Case Study: Glossy Morph Reel (`examples/showcase/glossy-morph.tsx`)

### Measured structure

- **Format:** 1080x1080, 30 fps, 762 frames (25.40s), pure `#000000` ground, seamless loop (`f761` returns to `f0`).
- **Layout:** All 11 unique icons center near `(540, 420)`; every capsule is `218px` tall (`borderRadius = 109`), `rgba(23, 23, 25, 0.92)` fill, `y ≈ 578`, width `textWidth + ~172px`.
- **Beat starts:** `48` (Star / "Let's go!"), `78` (Google G / "Tracking it down"), `138` (Plane / "Looking up flights"), `198` (Map Pin / "Planning your route"), `258` (Shopping Bag / "Shopping for you"), `318` (Star / "Done!"), `348` (Doc / "Editing your doc"), `408` (Sheets / "Creating analysis"), `468` (Drive / "Updating your files"), `528` (Calendar 31 / "Scheduling it"), `588` (Bananas / "Creating it"), `648` (Gmail M / "Sending your email"), `708` (Star / "Done!"), `742..761` (pill fade-out and star return to center).

### What failed in v1 and what fixed it in v2/v3

| Defect seen in `v1` comparison | Root cause | Fix in `v2` / `v3` |
|---|---|---|
| Overlapping characters inside pills (`Let'sgo!`, `Trackingitdown`) | `BlurRevealText` captured non-whitespace labels from the sync estimate, then indexed into Skia's async `units` array which included spaces. | Filter `measured().units` to non-whitespace (`inked()`) in both label generation and `poseOf(index)`; locked with a failing-first regression test in `glossy.rs`. |
| Chalky white outline around every icon | `luminous` shading applied Fresnel `orbRim` and `edgeSheen` uniformly at `marble = 0`. | Restrict spherical Fresnel/dome gloss to `marble > 0`; keep resting icon faces self-lit with narrow opposing-diagonal bevel streaks only. |
| Backwards `"Ɛ1"` on Calendar | `sdArcSym` centers the solid arc on `+Y`; rotating by `-1.48` opened the arcs rightward instead of leftward. | Flip arc rotation to `+1.54` / `+1.60` and tighten half-aperture to `1.98` / `2.02` so `"31"` reads crisply. |
| Skinny Plane, small Bag star cutout, wrong Drive yellow seam, sparse Bananas | Estimated SDF proportions before full-res inspection; wrong sign on Drive's lower-right diagonal seam. | Thicken Plane capsules, rotate Bag's 4-point star cutout 45° with smooth angular-spiral curved petals, flip Drive's bottom-right seam sign, and plump/nestle the 3 Banana Bezier capsules. |
| Small mid-morph marble and late "Done!" text swap | Marble radius `0.43` looked pinched; 30-frame "Done!" beats reused 60-frame text fade offsets. | Raise marble radius to `0.56` with swirled colour blending and shift `"Done!"` pill/text crossfade 3 frames earlier. |

### Reusable recipes

- **Luminous icon hold:** `<GlossyJelly kind="gmail" colorMode="brand" finish="luminous" width={640} height={640} scale={0.76} bevel={0.13} gloss={1.15} glow={0.58} />`
- **Marble liquid morph:** `<GooeyMorph from={() => prevKind} to={() => nextKind} progress={() => t} morphStyle="marble" finish="luminous" fromColorMode="brand" toColorMode="brand" spinY={() => spin} width={640} height={640} />`
- **Chromatic glass HUD pill:** `<GlassPill theme="dark" tint="rgba(23, 23, 25, 0.92)" width={() => w} height={218} rimColor={() => c} rimColors={() => [left, center, right]} rimIntensity={1.15}>` paired with `<BlurRevealText mode="char" driftY={0} maxBlur={10} spread={0.62} />` inside per-beat `<Sequence>` scopes.
