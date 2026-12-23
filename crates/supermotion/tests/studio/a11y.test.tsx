import { expect, open, test } from "nsh/test";

import { contrast } from "./contrast.ts";
import { PALETTES, type Palette, type ThemeName } from "../../../../tsx/native-studio-theme.ts";

test("reduced motion turns off toast and modal transition motion", async () => {
  const app = await open("./uikit.tsx", { width: 1100, height: 800, platform: "macos", reducedMotion: true });
  await app.press("label:Info toast");
  await app.waitUntil(() => app.count("id:toast-1") === 1);
  expect(app.viewStyle("id:toast-1")?.transitionDuration ?? 0).toBe(0);
  await app.press("label:Open modal");
  await app.waitUntil(() => app.count("role:dialog") === 1);
  expect(app.viewStyle("role:dialog")?.transitionDuration ?? 0).toBe(0);
});

test("keyboard and screen-reader roles cover graph curves, fold toggles, and group breadcrumbs", async () => {
  const app = await open("./shell.tsx", { width: 1440, height: 900, platform: "macos" });
  await app.waitUntil(() => app.count("id:media-assets/city.mp4") === 1, { timeout: 3000 });
  await app.keyboard.press("mod+k");
  await app.type("label:Search commands", "add a shape layer");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.count("id:inspector-x") === 1);
  await app.press("label:Add keyframe on Position >> nth=0");
  await app.press("label:Graph editor >> nth=0");
  await app.waitUntil(() => app.count("id:graph-list") === 1);
  await app.press("label:Curve of Position X on Shape 1");
  await app.waitUntil(() => app.count("label:Overshoot easing") === 1);
  expect(app.accessibility("label:Overshoot easing")?.role).toBe("button");
  await app.press("label:Graph editor >> nth=0");
  await app.waitUntil(() => app.count("id:tracks") === 1);
  await app.keyboard.press("mod+g");
  await app.waitUntil(() => app.count("label:Fold Group 2") === 1);
  expect(app.accessibility("label:Fold Group 2")?.expanded).toBe(true);
  await app.press("label:Fold Group 2");
  expect(app.accessibility("label:Unfold Group 2")?.expanded).toBe(false);
  await app.keyboard.press("mod+k");
  await app.type("label:Search commands", "enter group");
  await app.keyboard.press("enter");
  await app.waitUntil(() => app.count("id:stage-breadcrumb") === 1);
  expect(app.accessibility("id:crumb-layer-2")?.role).not.toBe("button");
});

test("tertiary text meets 4.5:1 on hover, pressed, highlight and sunken surfaces in both themes", () => {
  const surfaces: (keyof Palette)[] = ["sunken", "base", "panel", "raised", "hover", "pressed", "highlight", "field", "overlay"];
  const low: string[] = [];
  for (const theme of ["dark", "light"] as ThemeName[]) {
    for (const surface of surfaces) {
      const ratio = contrast(PALETTES[theme].textTertiary, PALETTES[theme][surface]);
      if (ratio < 4.5) low.push(`${theme} ${surface}: ${ratio.toFixed(2)}`);
    }
  }
  expect(low).toEqual([]);
});
