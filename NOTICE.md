# Third-party notices

## Inter

The files `crates/nsh-render/fonts/Inter-Regular.ttf`, `Inter-SemiBold.ttf` and `Inter-Bold.ttf` are
Inter 4.1 by Rasmus Andersson, licensed under the SIL Open Font License, Version 1.1. The license
text is `crates/nsh-render/fonts/Inter-OFL.txt`.

## JetBrains Mono

The files `crates/nsh-render/fonts/JetBrainsMono-400.ttf` and `JetBrainsMono-700.ttf` are JetBrains Mono by the
JetBrains Mono Project Authors, licensed under the SIL Open Font License, Version 1.1. The license text is
`crates/nsh-render/fonts/JetBrainsMono-OFL.txt`.

## Newsreader, Oswald and Space Grotesk

The files `crates/nsh-render/fonts/Newsreader-400.ttf`, `Newsreader-400-Italic.ttf` and `Newsreader-600.ttf` are
Newsreader 1.003 by Production Type; `Oswald-700.ttf` is Oswald 4.103 by Vernon Adams and contributors;
`SpaceGrotesk-500.ttf` and `SpaceGrotesk-700.ttf` are Space Grotesk 2.000 by Florian Karsten. All are licensed under
the SIL Open Font License, Version 1.1, with the license texts `Newsreader-OFL.txt`, `Oswald-OFL.txt` and
`SpaceGrotesk-OFL.txt` beside them.

## Natural Earth

The country outlines in `tsx/geo-data.ts` are the Natural Earth 1:110m admin-0 countries
(`ne_110m_admin_0_countries`), which are in the public domain. Natural Earth asks for no attribution; the source is
https://www.naturalearthdata.com. `scripts/geo_data.py` converts the GeoJSON file into the data module.
## Inter in the examples

The files `examples/features/fonts/Inter-Regular.ttf`, `Inter-SemiBold.ttf` and `Inter-Bold.ttf` are the same files as the
Inter 4.1 faces above, under the same licence. The license text is `examples/features/fonts/Inter-OFL.txt`.

## symphonia

The audio decoding of the native Windows and Linux encoders uses symphonia 0.5 by Philip Deljanov and contributors,
licensed under the Mozilla Public License, Version 2.0 (MPL-2.0). The source is at
https://github.com/pdeljanov/Symphonia. nsh-media uses it unmodified.

## Hyphenation patterns

`hyphenate: "en-US"` uses the hyphenation 0.8.4 crate (MIT or Apache-2.0), with the American English patterns of
hyph-utf8 built into the program. The patterns are Copyright (C) 1990, 2004, 2005 Gerard D.C. Kuiken:

> Copying and distribution of this file, with or without modification, are permitted in any medium without royalty
> provided the copyright notice and this notice are preserved.

## three.js AgX tone mapping

The `agx` tone mapping in `crates/supermotion-3d/src/render.rs` and `crates/supermotion-3d/src/gpu/tone.wgsl` is adapted
from `tonemapping_pars_fragment.glsl.js` of three.js r188, which follows Filament and Blender:

```
The MIT License

Copyright © 2010-2026 three.js authors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## Rapier

The `physics()` bake uses rapier3d 0.36.1 and parry3d by Dimforge, licensed under the Apache License, Version 2.0. The
source is at https://github.com/dimforge/rapier. supermotion uses them unmodified.

## iTriangle and iOverlay

`<Mesh cut>` fills its cut faces with i_triangle 0.54.0 and the i_overlay it depends on, by the iShape-Rust project,
licensed under the MIT License or the Apache License, Version 2.0. The source is at
https://github.com/iShape-Rust/iTriangle and https://github.com/iShape-Rust/iOverlay. supermotion uses them unmodified.

## Lucide icons

`<Icon name="...">` draws icons of lucide-static 1.96.0 by the Lucide contributors, packed in
`crates/supermotion/assets/icons.tsv.gz`. `scripts/icons.py` converts the package into that file and leaves out the
Bluetooth and Creative Commons marks. The set is under the ISC License, and the icons derived from Feather are under the
MIT License:

```
ISC License

Copyright (c) 2026 Lucide Icons and Contributors

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

---

The following Lucide icons are derived from the Feather project:

airplay, alert-circle, alert-octagon, alert-triangle, aperture, arrow-down-circle, arrow-down-left, arrow-down-right, arrow-down, arrow-left-circle, arrow-left, arrow-right-circle, arrow-right, arrow-up-circle, arrow-up-left, arrow-up-right, arrow-up, at-sign, calendar, cast, check, chevron-down, chevron-left, chevron-right, chevron-up, chevrons-down, chevrons-left, chevrons-right, chevrons-up, circle, clipboard, clock, code, columns, command, compass, corner-down-left, corner-down-right, corner-left-down, corner-left-up, corner-right-down, corner-right-up, corner-up-left, corner-up-right, crosshair, database, divide-circle, divide-square, dollar-sign, download, external-link, feather, frown, hash, headphones, help-circle, info, italic, key, layout, life-buoy, link-2, link, loader, lock, log-in, log-out, maximize, meh, minimize, minimize-2, minus-circle, minus-square, minus, monitor, moon, more-horizontal, more-vertical, move, music, navigation-2, navigation, octagon, pause-circle, percent, plus-circle, plus-square, plus, power, radio, rss, search, server, share, shopping-bag, sidebar, smartphone, smile, square, table-2, tablet, target, terminal, trash-2, trash, triangle, tv, type, upload, x-circle, x-octagon, x-square, x, zoom-in, zoom-out

The MIT License (MIT) (for the icons listed above)

Copyright (c) 2013-present Cole Bemis

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## gl-transitions

The shaders in `tsx/gl-transitions.ts` come from the gl-transitions 2.1.5 crate
(https://github.com/gl-transitions/gl-transitions). `scripts/gl_transitions.py` converts them: the texture bindings and
the entry point are replaced and the outgoing and incoming scenes are read instead.

| Transition | Author | Licence |
|---|---|---|
| Accordion | gre | MIT |
| ApertureWipe | gre | MIT |
| BokehDissolve | gre | MIT |
| BookFlip | hong | MIT |
| BrushWipe | gre | MIT |
| CircleBurst | gre | MIT |
| ColorPanelWipe | gre | MIT |
| Crumple | gre | MIT |
| CurtainRise | gre | MIT |
| Curtains | gre | MIT |
| CylinderRoll | gre | MIT |
| DirectionalWarp | pschroen | MIT |
| Disintegrate | gre | MIT |
| Doorway | gre | MIT |
| FlameWipe | gre | MIT |
| FlowDissolve | gre | MIT |
| Globe | gre | MIT |
| GooeyWipe | gre | MIT |
| HeartWipe | gre | MIT |
| Honeycomb | gre | MIT |
| InkBleed | gre | MIT |
| InsideCube | gre | MIT |
| InvertedPageCurl | Hewlett-Packard | BSD-3-Clause |
| LightWipe | gre | MIT |
| LiquidFill | gre | MIT |
| PaintDissolve | gre | MIT |
| PaperFold | gre | MIT |
| PaperPlane | gre | MIT |
| PaperTear | gre | MIT |
| PetalGust | gre | MIT |
| Puzzle | gre | MIT |
| Shatter | lbl | MIT |
| SketchDissolve | gre | MIT |
| SplitFlap | gre | MIT |
| StarWipe | Ben Lucas | MIT |
| TvTurnOff | gre | MIT |
| Umbrella | gre | MIT |
| WarpSpeed | gre | MIT |
| WaterDrop | Paweł Płóciennik | MIT |
| WaveWipe | gre | MIT |
| WhipSpin | gre | MIT |

The MIT ones are under this licence:

```
MIT License

Copyright (c) 2017-present gl-transitions contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

InvertedPageCurl is under this licence:

```
Copyright (c) 2010 Hewlett-Packard Development Company, L.P. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
     notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
     copyright notice, this list of conditions and the following disclaimer
     in the documentation and/or other materials provided with the
     distribution.
   * Neither the name of Hewlett-Packard nor the names of its
     contributors may be used to endorse or promote products derived from
     this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## salva3d

`vendor/salva3d` contains [salva3d 0.11.0](https://github.com/dimforge/salva) by Sébastien Crozet and contributors,
licensed under [Apache-2.0](vendor/salva3d/LICENSE-APACHE). Super Motion modifies the Rapier bridge to order
collider visits and sample velocities in world space, orders grid cells and particle contacts, bounds half-space
queries by occupied cells and enables CFL time subdivision.

## splashsurf_lib

Water surface reconstruction uses [splashsurf_lib 0.15.0](https://github.com/InteractiveComputerGraphics/splashsurf)
under the [MIT license](https://github.com/InteractiveComputerGraphics/splashsurf/blob/main/LICENSE).

```
MIT License

Copyright (c) 2020 Fabian Löschner

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
