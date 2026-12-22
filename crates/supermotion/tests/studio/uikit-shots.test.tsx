import { open, test, type App } from "nsh/test";

const SHOTS = "/tmp/supermotion-uikit";

async function shot(app: App, name: string): Promise<void> {
  await app.wait(250);
  try {
    await app.screenshot(`${SHOTS}-${name}.png`);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    if (!/real platform/i.test(message)) throw error;
  }
}

for (const [scale, uiScale] of [["2x", 1], ["1x", 0.5]] as const) {
  test(`the kit's controls in both themes at ${scale} on a real host`, async () => {
    const app = await open("./uikit.tsx", { width: 1180 * uiScale, height: 900 * uiScale, uiScale, platform: "macos" });
    await shot(app, `dark-${scale}`);
    await app.press("id:theme");
    await shot(app, `light-${scale}`);
  });
}

for (const theme of ["dark", "light"]) {
  test(`the kit's popups in the ${theme} theme on a real host`, async () => {
    const app = await open("./uikit.tsx", { width: 1180, height: 900, platform: "macos" });
    if (theme === "light") await app.press("id:theme");
    await app.press("id:fill");
    await shot(app, `${theme}-colour`);
    await app.keyboard.press("escape");
    await app.press("id:blend");
    await app.type("id:blend-search", "l");
    await shot(app, `${theme}-select`);
    await app.keyboard.press("escape");
    await app.press("id:font");
    await shot(app, `${theme}-fonts`);
    await app.keyboard.press("escape");
    await app.press("label:File");
    await app.hover("text:View");
    await shot(app, `${theme}-menu`);
    await app.keyboard.press("escape");
    await app.keyboard.press("escape");
    await app.keyboard.press("mod+k");
    await app.type("label:Search commands", "s");
    await shot(app, `${theme}-palette`);
    await app.keyboard.press("escape");
    await app.keyboard.press("escape");
    for (const kind of ["Error", "Info", "Success"]) await app.press(`label:${kind} toast`);
    await shot(app, `${theme}-toasts`);
    await app.press("id:x");
    await shot(app, `${theme}-editing`);
    await app.press("label:Open modal");
    await shot(app, `${theme}-modal`);
  });
}
