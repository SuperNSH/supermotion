# Launch teaser

Format: 1920x1080, 30 fps, 15 s

## Request

"A teaser for Tidepool, a notes app that works offline. It launches on 3 March. Three things to say: works offline, search finds old notes fast, your files stay on your machine. End on the name and the date."

Uses: `TitleCard`, `ThemeProvider`

## Pass criteria

- `supermotion check video.tsx` exits 0 with no errors, and no `MOTION_W006`, `MOTION_W009` or `MOTION_W012`.
- The agent showed a beat sheet before writing TSX, unless the brief was run unattended.
- Frame 0, or the first 10 frames, already says in words what this is.
- Each of the three points gets its own beat; no claim or number beyond the request appears.
- The last frame holds "Tidepool" and "3 March" still for at least 2 s.
- `check` reports no `MOTION_W018`.
- One `<ThemeProvider>` style is used for the whole video.
