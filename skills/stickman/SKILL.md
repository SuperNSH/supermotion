---
name: stickman
description: Makes animated stick-figure comedy shorts with supermotion, with a reusable character kit, five drawing styles, gunshot and foley sounds, lip-sync and a comedy-timing guide. Use when asked for a stickman or stick figure animation, an animated meme or comic strip, a webtoon-style or doodle short, or cartoon characters who walk, talk, react and get blown up.
---

# Stickman shorts

Everything is drawn from code on every frame. The kit returns SVG strings from pure functions of the frame, so a render is the same for any worker count. Read the `supermotion` skill first for the TSX rules and the render loop; this one adds characters, jokes and sound.

## 1. Lock the premise

Write these four lines and show them before drawing anything, unless you were told to run unattended:

1. **Premise:** one sentence with who does what to whom.
2. **Escalation:** what grows each beat (1 gun, 2 guns, 3 guns, 6 guns).
3. **Turn:** what the last beat does that the pattern did not promise.
4. **Tone limits:** what must not appear.

If the request comes with a reference picture, say what is literally happening in it and confirm that is the joke. Softening it (guns into paint blasters) makes a different video. Then write the beat sheet with [reference/comedy.md](reference/comedy.md).

## 2. Set up

`SKILL` is this folder.

```sh
supermotion init my-short --format 9:16 && cd my-short
cp -R "$SKILL/assets/kit" kit
cp -R "$SKILL/assets/starter" short
python3 "$SKILL/scripts/mix.py" short/cues.json --sounds "$SKILL/assets/sounds" --out assets
supermotion still short/video.tsx --frame 24,72,112,205 --scale 0.5 -o out/beat.png
```

Run `mkdir -p out` first if `out` is missing. The scripts need Python 3.9 or later with `numpy`.

The starter is an 8-second gag with a walk-in, a line, an explosion and a deadpan reply. Edit `short/video.tsx`: change the lines, the cast and the frame numbers. `short/gallery.tsx` draws every pose in every style.

## 3. Pick one style

| Style | Looks like | Suits |
|---|---|---|
| `pop-panel` | thick ink on flat bright colour, sun rays, halftone | loud, fast gags; the default |
| `notebook` | thin blue pen on ruled paper | school, office, confession |
| `chalkboard` | wobbly chalk on green | explaining something badly |
| `noir` | black, white, grey and one red | drama played straight |
| `riso` | two inks and halftone on cream | dry, designed, indie |

Change `STYLE` in the video. A style with several `grounds` gives each beat its own background colour. To add a style, copy an entry in `kit/styles.ts` and look at it in the gallery.

## 4. Build

- Characters, poses, props, effects and camera: [reference/kit.md](reference/kit.md).
- Timing, reactions and the ending: [reference/comedy.md](reference/comedy.md).
- Voices, lip-sync, gunshots and loudness: [reference/sound.md](reference/sound.md).
- Checks, flashing and remote renders: [reference/delivery.md](reference/delivery.md).

## 5. Rules

- **Move the character, not the camera.** Every beat needs a body doing something: walking, aiming, flinching, folding its arms.
- **One joke and one bubble at a time.** Put bubbles under the headline card and above the head. Keep `ShoutWord` off faces.
- **Hold the last joke for at least 2 seconds.**
- **Flash at most three times in any second.** Read [reference/delivery.md](reference/delivery.md) before a barrage.
- **Cartoon harm only.** Marker strokes, soot and smoke; no wounds. The victim always recovers on screen.
- **Real people and companies:** quote only what you can source, and say in your reply which claims you could not confirm. The `loops`, `star` and `burst` heads are generic; making them match a company's logo is the user's decision.
- **Check the voice licence before publishing.** See [reference/sound.md](reference/sound.md).
