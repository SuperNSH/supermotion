# Lower third

Format: 1920x1080, 30 fps, 5 s

## Request

"Put a name tag on screen for my speaker: Dana Okafor, Head of Research. It slides in, stays long enough to read, and leaves. I will lay it over my own footage, so keep the background transparent."

Uses: `LowerThird`, `Composition`

## Pass criteria

- `supermotion check video.tsx` exits 0 with no errors, and no `MOTION_W006`, `MOTION_W009` or `MOTION_W012`.
- The agent showed a beat sheet before writing TSX, unless the brief was run unattended.
- `<LowerThird>` shows "Dana Okafor" and "Head of Research", spelled as given.
- A still before the entrance and one after the exit show no name tag.
- The name and title stay settled for at least 2 s.
- `supermotion still video.tsx -o out/mid.png --frame 2.5s` has a transparent background.
