# 3D product

Format: 1920x1080, 30 fps, 8 s

## Request

"Show a product shot of a wireless speaker: a rounded metal body on a floor, the camera moving slowly around it, with the name 'Pebble One' beside it. No model files; build it from shapes."

Uses: `Scene3D`, `Mesh`, `Light`

## Pass criteria

- `supermotion check video.tsx` exits 0 with no errors, and no `MOTION_W006`, `MOTION_W009` or `MOTION_W012`.
- The agent showed a beat sheet before writing TSX, unless the brief was run unattended.
- The body rests on the floor in every beat: it neither floats nor sinks.
- The whole product stays in frame and the name never covers it.
- The camera looks down at it, not from flat eye level.
- The last 2 s hold the name and the product clearly.
