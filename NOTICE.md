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
