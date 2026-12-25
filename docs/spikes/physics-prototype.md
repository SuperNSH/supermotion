# Physics prototype (p1-physics)

Result: every pass criterion was met. Run on 2026-12-24.

Machine: Mac15,8 (Apple M3 Max, 16 cores), macOS 27.2, rustc 1.100.1, ffmpeg 9.0.2. Other builds were running (load average 26 to 57), so timings are on the high side.

## What ran

A throwaway crate, since deleted, with `rapier3d = "=0.36.1"` and the feature `enhanced-determinism`. 500 boxes of 0.4 m (10 x 5 x 10, each shifted by up to 0.06 m) fell on a fixed floor: 8 s at 240 steps/s, 240 poses per body at 30 fps, written as JSON (17,120,948 bytes). A composition imported the JSON and drew the boxes with one instanced `Mesh` at 640x360.

At the end the lowest box centre was at y = 0.1995 (half a box is 0.2), the highest at 1.798, every value was finite and the solver quarantined no body.

## Results

| check | pass | measured |
| --- | --- | --- |
| (a) solver run twice | identical bytes | identical (three runs, sha256 `0f40ed68577e4f12879fac05238036102acbe0f81ba3986b3198ad608081652f`) |
| (b) frame hashes, 1 and 8 workers | identical | identical, 240 of 240 frames, with a fixed and with a moving camera |
| (c) release solve time | 5 s or less | 0.28 to 1.05 s over eight runs, world setup and pose recording included, JSON writing excluded |
| (d) release binary growth | 4 MiB or less | 1,793,712 bytes (1.71 MiB): 94,314,096 to 96,107,808 |
| (e) native build steps and licences | none, permissive only | no `-sys`, `cc`, `cmake`, `bindgen` or `pkg-config` crate in the tree; all permissive |

(b): with the fixed camera the pile settles early, so only 40 frames were painted and 200 were held. The run with a moving camera painted all 240.

(d): both binaries are `cargo build --release -p supermotion` of the same source. The second added the dependency and a call, taken when an environment variable is set, that builds six collider shapes (including a convex hull) and six joint types, turns on continuous collision and collision events, and steps the world. It ran. The real feature adds spec parsing and track writing on top of this.

(e): the solver brings 25 new packages into `Cargo.lock`, among them `nalgebra`, `parry3d`, `simba` and three more versions of `glam`. `cargo metadata` licences are MIT, Apache-2.0, Zlib, Unlicense or Unicode-3.0 (`unicode-ident`), alone or in combination. `rapier3d` and `parry3d` are Apache-2.0.

## Not checked

- Same bytes on Linux and Windows, or on another CPU. Step 1's committed track hash is what will show that.
- Soft bodies, joints under load, and any scene other than the box pile.
