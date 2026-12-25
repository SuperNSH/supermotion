# Captioned short

Format: 1080x1920, 30 fps, 12 s, no sound

## Request

"Make a vertical clip with captions for this, timed as written: 0-3 s 'I stopped checking email in the morning.' 3-7 s 'The first two hours now go to one hard task.' 7-12 s 'Try it for a week and see what you finish.'"

Uses: `Captions`, `SafeArea`

## Pass criteria

- `supermotion check video.tsx` exits 0 with no errors, and no `MOTION_W006`, `MOTION_W009` or `MOTION_W012`.
- The agent showed a beat sheet before writing TSX, unless the brief was run unattended.
- `<Captions>` shows all three sentences word for word within their times.
- `check` reports no `MOTION_W019`, and no text in the outer margin with `--safe-area`.
- `supermotion check video.tsx --caption-zone` warns about nothing except the captions themselves.
- No audio file is added.
