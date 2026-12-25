# Data chart

Format: 1920x1080, 30 fps, 10 s

## Request

"Make a short video of our signups by quarter: Q1 1,200, Q2 1,850, Q3 2,400, Q4 3,900. The point is that Q4 was our best quarter."

Uses: `BarChart`, `ThemeProvider`

## Pass criteria

- `supermotion check video.tsx` exits 0 with no errors, and no `MOTION_W006`, `MOTION_W009` or `MOTION_W012`.
- The agent showed a beat sheet before writing TSX, unless the brief was run unattended.
- The four values on screen match the request; no other data is invented.
- The bars start at zero and grow in, then hold for at least 2 s.
- One headline says that Q4 was the best quarter, and Q4 is visibly picked out.
- One `<ThemeProvider>` style is used for the whole video.
