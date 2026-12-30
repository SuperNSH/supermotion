# Mesh booleans with boolmesh (step 14 of plan 11)

Result: blocked, not shipped. boolmesh 0.2.3 did well on this machine, but the plan asks for the same output on all six targets, which was not run. One thing found here says the output can differ between them: boolmesh uses the platform's `acos`.

Run on 2026-12-25.

Machine: Apple M3 Max (16 cores), macOS 27.2, rustc 1.100.1. Other builds were running (load average 13 to 28), so timings are on the high side.

## What ran

A throwaway crate outside the repository, with `boolmesh = "=0.2.3"`, default features (no rayon, `f64`), release build. Inputs were the meshes of `supermotion_3d::primitive`, welded by position. The repository has no dependency on boolmesh and `Cargo.lock` is unchanged.

- 13 named pairs, each with union, subtract and intersect: overlaps, a drilled hole, flush and coincident faces, touching faces, edges and corners, one shape inside another, shapes apart.
- 3,000 pairs with random scale, rotation and position, and 3,000 pairs on a coarse grid (right-angle turns, quarter steps) to force coincident faces. 9,000 operations each.

## Results

| check | measured |
| --- | --- |
| panics | none in 18,000 random operations |
| results with unmatched edges or non-finite positions | none |
| volumes: V(a or b) + V(a and b) = V(a) + V(b), V(a - b) = V(a) - V(a and b) | off by at most 1.4e-14, relative to V(a) + V(b) |
| errors | only `empty pos matrix`, when the result is empty |
| same process run three times | identical |
| 2, 8 and 16 threads at once, named pairs | identical to one thread |
| random sets run twice | identical |
| licences | boolmesh MPL-2.0; its one dependency, glam 0.32.1, is MIT or Apache-2.0 |
| native build steps | none: no build script, no `links` |
| growth of the throwaway release binary | 354,624 bytes (408,112 to 762,736); the growth of supermotion was not measured |

One subtract of two overlapping icospheres, median of 5 runs, two passes:

| triangles per input | result | seconds |
| --- | --- | --- |
| 5,120 | 5,822 | 0.020 to 0.028 |
| 20,480 | 21,872 | 0.070 to 0.085 |
| 81,920 | 84,696 | 0.28 to 0.31 |
| 327,680 | 333,232 | 1.36 to 2.35 |

An animated boolean is solved again on every frame.

## The `acos` problem

`src/manifold/hmesh.rs` weights vertex normals by `dot.acos()`, and those normals decide ties in the boolean. A copy of the crate with that one call changed gave:

| `acos` | named pairs | random pairs | grid pairs |
| --- | --- | --- | --- |
| macOS (as published) | `cd535e5e` | `0f8084ff` | `39cd745d` |
| one bit up | same | same | `159cbc3e` |
| one bit down | same | same | `69ac0c51` |
| the `libm` crate | same | same | `a37cd78a` |

So on inputs with coincident faces, a one-bit difference in `acos` changes the output. macOS `acos` and the `libm` crate do differ on these inputs. glibc and the Windows C runtime were not run.

## What a feature would need

- `acos` from `libm`, by a change upstream or in a vendored copy (MPL-2.0 keeps changes to its files under MPL-2.0).
- The same hashes on all six targets.
- Welding before the call: as published by `primitive`, the sphere, rounded box, cylinder, cone, frustum, capsule, torus and torus knot are refused with `Input mesh must not contain boundary edges`. Welded, all are accepted. Plane, circle and ring stay open and are refused. Each input is checked alone, so the error can name `a` or `b`.
- An empty result handled as an empty mesh, not as an error.
- A NOTICE.md entry, as for symphonia.

## Checked for other targets

`cargo check` of a crate that depends only on boolmesh passed for `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` and `x86_64-pc-windows-msvc`. `aarch64-pc-windows-msvc` is not installed here. A check compiles and does not link or run.

## Not checked

- Output on any other platform or CPU.
- UVs, normals and colours through a boolean (boolmesh can carry per-corner values).
- Self-intersecting inputs, and self-intersections in the results.
- Models loaded from files.

## What was built instead

`cut` on `Mesh`, `CustomMesh3D`, `Extrude3D`, `Text3D` and `Lathe3D` cuts with planes, balls, cylinders, blocks and wedges. These are all convex, so `crates/supermotion-3d/src/slice.rs` needs no mesh boolean. A tool made from another model still does.
