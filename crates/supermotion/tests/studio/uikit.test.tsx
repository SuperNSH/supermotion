import { besideTrigger } from "../../../../tsx/native-studio-color";
import { expect, open, test, type App } from "nsh/test";
import { contrast } from "./contrast";

import { CURVE_PRESETS, colorAt, mixColors } from "../../../../tsx/native-studio-kit";
import { ICONS, ICON_NAMES } from "../../../../tsx/native-studio-icons";
import { evaluateEntry, numberModel } from "../../../../tsx/native-studio-number";
import { applicationMenu, fuzzyScore, searchCommands, type StudioCommand } from "../../../../tsx/native-studio-commands";
import { PALETTES, TRACK_PALETTES, TRACK_TONES, type Palette, type ThemeName } from "../../../../tsx/native-studio-theme";

const NO_KEYS = { shift: false, alt: false };

const SURFACES: (keyof Palette)[] = ["sunken", "base", "panel", "raised", "hover", "pressed", "highlight", "field", "overlay"];
const RESTING: (keyof Palette)[] = ["base", "panel", "raised", "field", "overlay"];

test("text meets WCAG AA on every surface it is used on, in both themes", () => {
  const low: string[] = [];
  const need = (name: string, ratio: number, least: number): void => {
    if (ratio < least) low.push(`${name} ${ratio.toFixed(2)}`);
  };
  for (const theme of ["dark", "light"] as ThemeName[]) {
    const palette = PALETTES[theme];
    for (const surface of SURFACES) for (const ink of ["text", "textSecondary"] as const) need(`${theme} ${ink} on ${surface}`, contrast(palette[ink], palette[surface]), 4.5);
    for (const surface of RESTING) need(`${theme} textTertiary on ${surface}`, contrast(palette.textTertiary, palette[surface]), 4.5);
    for (const surface of ["base", "panel", "overlay"] as const) {
      for (const ink of ["accent", "danger", "warning", "success"] as const) need(`${theme} ${ink} on ${surface}`, contrast(palette[ink], palette[surface]), 4.5);
      for (const mark of ["keyframe", "focus", "playhead"] as const) need(`${theme} ${mark} mark on ${surface}`, contrast(palette[mark], palette[surface]), 3);
      need(`${theme} accent on accentSoft over ${surface}`, contrast(palette.accent, palette.accentSoft, palette[surface]), 4.5);
    }
    for (const fill of ["accentFill", "accentFillHover"] as const) need(`${theme} onAccent on ${fill}`, contrast(palette.onAccent, palette[fill]), 4.5);
    for (const fill of ["dangerFill", "dangerFillHover"] as const) need(`${theme} onDanger on ${fill}`, contrast(palette.onDanger, palette[fill]), 4.5);
    need(`${theme} danger on highlight`, contrast(palette.danger, palette.highlight), 4.5);
    need(`${theme} segment text`, contrast(palette.text, palette.segment), 4.5);
    for (const tone of TRACK_TONES) {
      const track = TRACK_PALETTES[theme][tone];
      for (const fill of ["fill", "fillHover"] as const) need(`${theme} ${tone} text on ${fill}`, contrast(track.text, track[fill]), 4.5);
      need(`${theme} ${tone} line on the lane`, contrast(track.line, palette.sunken), 3);
    }
  }
  expect(low).toEqual([]);
});

test("every icon has path data inside its 16 point box", () => {
  expect(ICON_NAMES.length).toBeGreaterThan(100);
  for (const name of ICON_NAMES) {
    const glyph: { line?: string; fill?: string } = ICONS[name];
    const data = [glyph.line, glyph.fill].filter((path) => path !== undefined);
    expect(data.length, name).toBeGreaterThan(0);
    for (const path of data) {
      expect(path.startsWith("M"), name).toBe(true);
      expect(/^[MLHVCSAaZ0-9 .\-]+$/.test(path), `${name}: ${path}`).toBe(true);
      for (const [, x, y] of path.matchAll(/[ML](-?[\d.]+) (-?[\d.]+)/g)) expect(Number(x) >= 0 && Number(x) <= 16 && Number(y) >= 0 && Number(y) <= 16, name).toBe(true);
    }
  }
});

test("a number field reads arithmetic, relative entries, units and percentages", () => {
  const read = (text: string, current = 100, unit?: string) => evaluateEntry(text, current, unit);
  expect([read("1920/2"), read("=1+2*3"), read("(1+2)*3"), read("-4 - -6"), read("1,5"), read(".5")]).toEqual([960, 7, 9, 2, 1.5, 0.5]);
  expect([read("+=10"), read("-=10"), read("*=2"), read("/=4")]).toEqual([110, 90, 200, 25]);
  expect([read("*2+10"), read("/4"), read("*2", -5)], "a leading * or / carries on from the value").toEqual([210, 25, -10]);
  expect([read("120px"), read("45°"), read("10 px + 5px"), read("30fps")]).toEqual([120, 45, 15, 30]);
  expect([read("50%", 640), read("50%", 80, "%"), read("+=50%", 200)]).toEqual([320, 50, 300]);
  expect([read(""), read("abc"), read("1/0"), read("(1"), read("1 2"), read("4+")]).toEqual([null, null, null, null, null, null]);
});

test("steps are coarse with Shift, fine with Alt, held to the range and free of float noise", () => {
  let value = 0.3;
  const model = numberModel({ value: () => value, onChange: (next) => (value = next), min: 0, max: 1, step: 0.01, factor: 100, unit: "%" });
  model.nudge(1, NO_KEYS);
  expect([value, model.text()]).toEqual([0.31, "31"]);
  model.nudge(1, { shift: true, alt: false });
  expect(value).toBe(0.41);
  model.nudge(-1, { shift: false, alt: true });
  expect([value, model.text()]).toEqual([0.409, "40.9"]);
  model.nudge(90, NO_KEYS);
  expect(value).toBe(1);
  expect([model.enter("12.5"), value, model.enter("x"), value]).toEqual([true, 0.125, false, 0.125]);
});

test("a mixed number changes every value it stands for, and a number may read and write its own notation", () => {
  let values = [10, 40];
  const mixed = numberModel({ value: () => null, onChange: (next) => (values = values.map(() => next)), onEach: (map) => (values = values.map(map)), min: 0, max: 100, step: 1 });
  mixed.nudge(1, { shift: true, alt: false });
  expect(values).toEqual([20, 50]);
  expect([mixed.enter("*=3"), values]).toEqual([true, [60, 100]]);
  expect([mixed.enter("+=x"), values, mixed.enter("7"), values]).toEqual([false, [60, 100], true, [7, 7]]);
  let frame = 45;
  const clock = numberModel({ value: () => frame, onChange: (next) => (frame = next), format: (at) => `${Math.floor(at / 30)}:${at % 30}`, parse: (typed) => (typed.includes(":") ? Number(typed.split(":")[0]) * 30 + Number(typed.split(":")[1]) : null) });
  expect([clock.text(), clock.enter("2:5"), frame, clock.enter("+=10"), frame]).toEqual(["1:15", true, 65, true, 75]);
});

test("a gradient samples the colour between its stops", () => {
  const stops = [{ at: 0.25, color: "#000000" }, { at: 0.75, color: "#ffffff" }];
  expect([colorAt(stops, 0), colorAt(stops, 0.5), colorAt(stops, 1), mixColors("#ff000000", "#ff0000", 0.5)]).toEqual(["#000000", "#808080", "#ffffff", "#ff000080"]);
});

const plain = (id: string, title: string, more: Partial<StudioCommand> = {}): StudioCommand => ({ id, title, run: () => {}, ...more });

test("the palette finds commands by letters, word starts and keywords, best first", () => {
  const list = [plain("split", "Split at the playhead"), plain("select-all", "Select all"), plain("export", "Export video", { keywords: ["render"] }), plain("snap", "Snap to edges")];
  const ids = (query: string) => searchCommands(list, query).map((command) => command.id);
  expect(ids("")).toEqual(["split", "select-all", "export", "snap"]);
  expect(ids("sa")[0]).toBe("select-all");
  expect(ids("render")).toEqual(["export"]);
  expect(ids("play")).toEqual(["split"]);
  expect(ids("zzz")).toEqual([]);
  expect(fuzzyScore("ed", "Snap to edges")! > fuzzyScore("ed", "Reload")!).toBe(true);
});

test("the application menu carries the commands' state, and keys only with a modifier", () => {
  const list = [plain("snap", "Snap", { shortcut: "n", checked: () => true }), plain("save", "Save", { shortcut: "mod+s", enabled: () => false })];
  const menu = applicationMenu(list, [{ title: "File", items: ["save", "-", { title: "View", items: ["snap"] }] }]);
  expect(menu).toMatchObject([{ label: "File", submenu: [{ label: "Save", shortcut: "mod+s", disabled: true }, { type: "separator" }, { label: "View", submenu: [{ label: "Snap", checked: true, disabled: false }] }] }]);
  const view = (menu[0] as { submenu: { submenu: { shortcut?: string }[] }[] }).submenu[2].submenu[0];
  expect(view.shortcut).toBe(undefined);
  expect(() => applicationMenu(list, [{ title: "File", items: ["missing"] }])).toThrow('no studio command "missing"');
});

test("while a text field has the focus the Edit menu's keys edit its text, and go back to the commands after it", async () => {
  const app = await gallery();
  const roles = (): string | undefined => app.accessibility("id:menu-roles")?.name;
  const commands = "mod+a mod+x mod+c mod+v mod+b";
  const text = "selectAll cut copy paste mod+b";
  expect(roles()).toBe(commands);
  await app.type("id:title", "!");
  expect(roles()).toBe(text);
  await app.press("id:mixed");
  await app.type("id:mixed-input", "1");
  expect(roles()).toBe(text);
  await app.keyboard.press("escape");
  await app.waitUntil(() => app.count("id:mixed-input") === 0);
  expect(roles(), "Escape takes the field away without a blur").toBe(commands);
  await app.press("id:fill");
  await app.type("id:color-hex", "1");
  expect(roles()).toBe(text);
  await app.keyboard.press("escape");
  await app.waitUntil(() => app.count("id:color-popup") === 0);
  expect(roles()).toBe(commands);
});

const gallery = (): Promise<App> => open("./uikit.tsx", { width: 1180, height: 1400, platform: "macos" });
const name = (app: App, selector: string): string => app.accessibility(selector)?.name ?? "";
const valueOf = (app: App, selector: string): string | null | undefined => app.accessibility(selector)?.value;
const log = (app: App): string[] => name(app, "id:log").split(" ").filter(Boolean);

test("a button presses, a disabled one does not, and an icon button is a labelled toggle", async () => {
  const app = await gallery();
  await app.press("id:primary");
  expect(log(app)).toEqual(["primary"]);
  await expect(app.press("id:disabled-button")).rejects.toMatchObject({ code: "ERR_NSH_TEST_DISABLED" });
  expect(app.accessibility("id:icon-snap")).toMatchObject({ role: "button", label: "Snap", pressed: "true" });
  await app.press("id:icon-snap");
  expect(app.accessibility("id:icon-snap")?.pressed).toBe("false");
  expect(name(app, "id:icon-eye")).toBe("Hide");
  await app.press("id:icon-eye");
  expect(name(app, "id:icon-eye")).toBe("Show");
});

test("an icon button shows its name and shortcut after the pointer rests", async () => {
  const app = await gallery();
  await app.hover("id:icon-undo");
  expect(app.shows("text:⌘Z")).toBe(false);
  await app.waitFor("text:⌘Z");
});

test("a segmented control is a radio group for the pointer and the arrow keys", async () => {
  const app = await gallery();
  const checked = (option: string) => app.accessibility(`label:Align: ${option}`)?.checked;
  expect([app.accessibility("id:align")?.role, checked("Left"), checked("Right")]).toEqual(["radiogroup", "true", "false"]);
  await app.press("label:Align: Right");
  expect([checked("Left"), checked("Right")]).toEqual(["false", "true"]);
  await app.press("label:Align: Right");
  expect(log(app), "the chosen option reports nothing").toEqual(["align:right"]);
  for (let stops = 0; stops < 30 && log(app).length === 1; stops += 1) {
    await app.keyboard.press("tab");
    await app.keyboard.press("left");
  }
  expect([checked("Centre"), log(app)], "one Tab stop, whose arrows choose").toEqual(["true", ["align:right", "align:center"]]);
});

test("a switch and a keyframe toggle flip, and say what they will do", async () => {
  const app = await gallery();
  expect(app.accessibility("id:switch")).toMatchObject({ role: "switch", label: "Visible", checked: "true" });
  await app.press("id:switch");
  expect(app.accessibility("id:switch")?.checked).toBe("false");
  expect(name(app, "id:keyframe")).toBe("Add keyframe on Opacity");
  await app.press("id:keyframe");
  expect(app.accessibility("id:keyframe")).toMatchObject({ name: "Remove keyframe on Opacity", pressed: "true" });
});

test("a number field scrubs by its value and by its label as one gesture", async () => {
  const app = await gallery();
  await app.drag("id:x", { x: 30 });
  expect(valueOf(app, "id:x")).toBe("150px");
  const first = log(app);
  expect([first[0], first.at(-1), first.filter((event) => event.startsWith("x:")).length]).toEqual(["x:begin", "x:end", 2]);
  await app.drag("text:X", { x: -50 });
  expect(valueOf(app, "id:x")).toBe("100px");
  await app.keyboard.down("shift");
  await app.drag("id:x", { x: 20 });
  await app.keyboard.up("shift");
  expect(valueOf(app, "id:x")).toBe("300px");
  await app.keyboard.down("alt");
  await app.drag("id:x", { x: -20 });
  await app.keyboard.up("alt");
  expect(valueOf(app, "id:x")).toBe("298px");
  await app.drag("id:y", { x: 200 });
  expect(valueOf(app, "id:y"), "held to its maximum").toBe("100px");
  expect(app.count("id:x-input"), "a scrub does not open the field").toBe(0);
});

test("a press opens a number field, Return enters arithmetic, Escape leaves it as it was", async () => {
  const app = await gallery();
  await app.press("id:x");
  expect(app.value("id:x-input")).toBe("120");
  await app.type("id:x-input", "*2+10");
  await app.submit("id:x-input");
  expect([valueOf(app, "id:x"), log(app)]).toEqual(["250px", ["x=250"]]);
  await app.press("id:x");
  await app.type("id:x-input", "9");
  await app.keyboard.press("escape");
  expect([valueOf(app, "id:x"), app.count("id:x-input")]).toEqual(["250px", 0]);
  await app.press("id:x");
  await app.type("id:x-input", "+oops");
  await app.submit("id:x-input");
  expect(valueOf(app, "id:x"), "what does not read as a number changes nothing").toBe("250px");
});

test("the arrow keys step a focused number field, open or not, and a digit opens it", async () => {
  const app = await gallery();
  await app.press("id:x");
  await app.keyboard.press("up");
  await app.keyboard.press("shift+up");
  expect([valueOf(app, "id:x"), app.value("id:x-input")]).toEqual(["131px", "131"]);
  await app.keyboard.press("escape");
  await app.keyboard.press("down");
  expect([valueOf(app, "id:x"), app.count("id:x-input")]).toEqual(["130px", 0]);
  await app.keyboard.press("7");
  expect(app.value("id:x-input")).toBe("7");
  await app.type("id:x-input", "5");
  await app.submit("id:x-input");
  expect(valueOf(app, "id:x")).toBe("75px");
});

test("a mixed value shows a dash, does not scrub, and takes a typed value", async () => {
  const app = await gallery();
  expect(valueOf(app, "id:mixed")).toBe("Mixed");
  await app.drag("id:mixed", { x: 40 });
  expect(valueOf(app, "id:mixed")).toBe("Mixed");
  await app.press("id:mixed");
  await app.type("id:mixed-input", "12");
  await app.submit("id:mixed-input");
  expect(valueOf(app, "id:mixed")).toBe("12px");
  await app.drag("id:locked-number", { x: 40 });
  expect([valueOf(app, "id:locked-number"), log(app)]).toEqual(["12", []]);
});

test("a slider and its number share a value, a drag is one gesture, and the dot resets it", async () => {
  const app = await gallery();
  await app.drag("label:Opacity", { x: 10 });
  const events = log(app);
  expect([events[0], events.at(-1), events.length]).toEqual(["opacity:begin", "opacity:end", 2]);
  await app.press("id:opacity-number");
  await app.type("id:opacity-number-input", "%");
  await app.submit("id:opacity-number-input");
  await app.press("id:opacity-number");
  await app.keyboard.press("down");
  await app.keyboard.press("escape");
  await app.press("label:Reset Opacity");
  expect([valueOf(app, "id:opacity-number"), app.count("label:Reset Opacity")]).toEqual(["100%", 0]);
});

test("a select chooses with a press, and searches a long list", async () => {
  const app = await gallery();
  await app.press("id:font");
  await app.press("text:Georgia");
  expect(app.shows("text:Georgia")).toBe(true);
  expect(app.shows("text:Menlo"), "the list closed").toBe(false);
  await app.press("id:blend");
  await app.type("id:blend-search", "light");
  expect(app.shows("text:Multiply")).toBe(false);
  await app.press("text:Soft light");
  expect([log(app), app.shows("text:Soft light")]).toEqual([["blend=soft-light"], true]);
});

test("a colour field opens a picker whose drag is one gesture, reads hex, RGB and HSL, and keeps recent colours", async () => {
  const app = await gallery();
  await app.press("id:fill");
  await app.drag("id:color-area", { x: 30, y: 10 });
  expect(log(app).filter((event) => event.startsWith("fill"))).toEqual(["fill:begin", "fill:end"]);
  await app.press("label:Project colour #ff5f6d");
  expect(valueOf(app, "id:fill")).toBe("#ff5f6d");
  expect(app.value("id:color-hex")?.toLowerCase()).toBe("#ff5f6d");
  await app.press("label:Colour notation: RGB");
  expect([app.value("id:color-red"), app.value("id:color-green"), app.value("id:color-blue")]).toEqual(["255", "95", "109"]);
  await app.press("label:Colour notation: HSL");
  expect(app.value("id:color-hue")).not.toBe(null);
  await app.keyboard.press("escape");
  expect(app.count("id:color-area")).toBe(0);
  await app.press("id:fill");
  expect(app.count("label:Recent colour #ff5f6d")).toBe(1);
});

test("a gradient gains, moves, recolours and loses stops", async () => {
  const app = await gallery();
  const stops = () => [0, 1, 2, 3].map((index) => valueOf(app, `id:gradient-stop-${index}`)).filter((text) => text != null);
  const bar = app.layout("id:gradient-bar")!;
  await app.press("id:gradient-bar", { position: { x: bar.width / 4, y: 8 } });
  expect(stops().length).toBe(4);
  expect(stops()[1]).toContain("at 25%");
  await app.drag("id:gradient-stop-1", { x: bar.width / 4 });
  expect(stops()[1]).toContain("at 50%");
  expect(log(app)).toEqual(["gradient:begin", "gradient:end"]);
  await app.drag("id:gradient-stop-1", { x: bar.width / 4 });
  expect(stops()[2], "it passed the stop at 55%").toContain("at 75%");
  await app.drag("id:gradient-stop-2", { y: 60 });
  expect(stops().length, "dragged off the bar").toBe(3);
  await app.press("label:Delete the stop");
  expect(stops().length).toBe(2);
  await expect(app.press("label:Delete the stop")).rejects.toMatchObject({ code: "ERR_NSH_TEST_DISABLED" });
});

test("the angle dial turns to the pointer and its number follows", async () => {
  const app = await gallery();
  await app.drag("id:angle-dial", { x: 60 });
  expect(valueOf(app, "id:angle")).toBe("90°");
  await app.drag("id:angle-dial", { y: 60 });
  expect(valueOf(app, "id:angle")).toBe("180°");
  expect(log(app)).toEqual(["angle:begin", "angle:end", "angle:begin", "angle:end"]);
});

test("a curve takes a preset, a dragged handle and typed numbers", async () => {
  const app = await gallery();
  expect(name(app, "id:curve-name")).toBe("Ease in and out");
  for (const preset of CURVE_PRESETS) {
    await app.press(`label:Easing: ${preset.title}`);
    expect(name(app, "id:curve-name")).toBe(preset.title);
  }
  await app.press("label:Easing: Linear");
  await app.drag("id:curve-knob-1", { x: 40, y: -20 });
  expect(name(app, "id:curve-name")).toBe("Custom curve");
  expect(log(app)).toEqual(["curve:begin", "curve:end"]);
  await app.press("id:curve-y2");
  await app.type("id:curve-y2-input", "+=0.5");
  await app.submit("id:curve-y2-input");
  expect(valueOf(app, "id:curve-y2")).toBe("1.5");
});

test("a section keeps its state across launches", async () => {
  const app = await gallery();
  expect([app.count("id:advanced-body"), app.accessibility("id:section-advanced")?.expanded]).toEqual([0, false]);
  await app.press("id:section-advanced");
  await app.press("id:section-transform");
  expect([app.count("id:advanced-body"), app.count("id:x")]).toEqual([1, 0]);
  const again = await open("./uikit.tsx", { width: 1180, height: 1400, platform: "macos", storage: app.storage() });
  expect([again.count("id:advanced-body"), again.count("id:x")]).toEqual([1, 0]);
});

test("search clears with Escape or its button, and a text edit is one gesture", async () => {
  const app = await gallery();
  await app.type("id:search", "clip");
  await app.keyboard.press("escape");
  expect(app.value("id:search")).toBe("");
  await app.type("id:search", "clip");
  await app.press("label:Clear media");
  expect([app.value("id:search"), app.count("label:Clear media")]).toEqual(["", 0]);
  await app.type("id:title", "!!");
  await app.submit("id:title");
  expect([app.value("id:title"), log(app)]).toEqual(["Lower third!!", ["title:begin", "title:end"]]);
});

test("one command list drives the menu, the context menu, the keys and the palette", async () => {
  const app = await gallery();
  await app.press("label:File");
  expect(app.shows("text:⌘S")).toBe(true);
  await app.press("id:menu-save");
  await app.rightClick("id:clips");
  await app.press("id:menu-split");
  await app.keyboard.press("mod+e");
  expect(log(app)).toEqual(["save", "split", "export"]);
  await app.press("id:lock");
  await app.keyboard.press("mod+z");
  expect(log(app).length, "a command that is off does not run by its key").toBe(3);
  await app.rightClick("id:clips");
  await expect(app.press("id:menu-undo")).rejects.toMatchObject({ code: "ERR_NSH_TEST_DISABLED" });
  await app.keyboard.press("escape");
  await app.keyboard.press("mod+k");
  await app.type("label:Search commands", "rend");
  await app.keyboard.press("enter");
  expect([log(app).at(-1), log(app).length, app.count("id:command-palette")]).toEqual(["export", 4, 0]);
});

test("a menu item shows its check and its submenu", async () => {
  const app = await gallery();
  await app.press("label:File");
  await app.hover("text:View");
  await app.waitFor("id:menu-snap");
  expect(app.accessibility("id:menu-snap")).toMatchObject({ role: "menuitemcheckbox", checked: "true" });
  await app.press("id:menu-snap");
  expect(app.accessibility("id:icon-snap")?.pressed).toBe("false");
});

test("toasts stack, run their action, and leave on their own unless they report a failure", async () => {
  const app = await gallery();
  await app.press("label:Success toast");
  await app.press("label:Show");
  expect(log(app)).toEqual(["show"]);
  await app.wait(600);
  expect(app.shows("text:Exported")).toBe(false);
  await app.press("label:Info toast");
  await app.press("label:Error toast");
  await app.wait(6000);
  expect([app.shows("text:Marker added"), app.shows("text:The export failed")]).toEqual([false, true]);
  await app.press("label:Dismiss");
  await app.wait(600);
  expect(app.shows("text:The export failed")).toBe(false);
}, 20000);

test("a modal names itself, closes with Escape, and runs its action", async () => {
  const app = await gallery();
  await app.press("label:Open modal");
  expect(app.shows("text:Delete the project?")).toBe(true);
  await app.keyboard.press("escape");
  expect(app.shows("text:Delete the project?")).toBe(false);
  await app.press("label:Open modal");
  await app.press("label:Delete project");
  expect([log(app), app.count("id:modal")]).toEqual([["deleted"], 0]);
});

test("the arrow keys move a gradient stop, an angle, a curve handle and a select", async () => {
  const app = await gallery();
  await app.press("id:gradient-stop-1");
  await app.keyboard.press("right");
  await app.keyboard.press("shift+left");
  expect(valueOf(app, "id:gradient-stop-1")).toBe("#ffc371 at 46%");
  await app.keyboard.press("delete");
  expect(app.count("id:gradient-stop-2")).toBe(0);
  expect(log(app), "a key is one change, not a gesture").toEqual([]);
  await app.drag("id:angle-dial", { x: 60 });
  await app.keyboard.press("up");
  await app.keyboard.press("shift+left");
  expect(valueOf(app, "id:angle")).toBe("76°");
  await app.press("label:Easing: Linear");
  await app.drag("id:curve-knob-1", { y: 400 });
  await app.keyboard.press("right");
  await app.keyboard.press("shift+up");
  expect([valueOf(app, "id:curve-x1"), valueOf(app, "id:curve-y1")]).toEqual(["0.01", "-0.9"]);
  expect(log(app)).toEqual(["angle:begin", "angle:end", "curve:begin", "curve:end"]);
  await app.press("id:font");
  await app.keyboard.press("down");
  await app.keyboard.press("enter");
  expect([app.shows("text:Helvetica Neue"), app.shows("text:Menlo")]).toEqual([true, false]);
});

test("a locked control takes no press, no drag and no key", async () => {
  const app = await gallery();
  await app.press("id:lock");
  for (const target of ["id:primary", "id:icon-snap", "label:Align: Right", "id:switch", "id:keyframe", "id:x", "id:blend", "id:fill", "id:gradient-bar", "label:Easing: Linear"]) {
    await expect(app.press(target), target).rejects.toMatchObject({ code: "ERR_NSH_TEST_DISABLED" });
    expect(app.accessibility(target)?.disabled, target).toBe(true);
  }
  expect(app.count("label:Reset X"), "nothing to reset while locked").toBe(0);
  const shown = () => ["id:x", "id:opacity-number", "id:angle", "id:gradient-stop-1", "id:curve-x1"].map((target) => valueOf(app, target));
  const before = shown();
  for (const target of ["id:x", "text:X", "label:Opacity", "id:angle-dial", "id:gradient-stop-1", "id:curve-knob-1"]) {
    try {
      await app.drag(target, { x: 30, y: 5 });
    } catch (error) {
      expect((error as { code?: string }).code, target).toBe("ERR_NSH_TEST_DISABLED");
    }
  }
  expect([shown(), log(app)]).toEqual([before, []]);
  expect(app.enabled("id:title")).toBe(false);
});

test("a split pane resizes by its handle, held to its limits", async () => {
  const app = await gallery();
  const width = () => Math.round(app.layout("id:inspector")!.width);
  const before = width();
  await app.drag("label:Resize the inspector", { x: -40 });
  expect(width()).toBe(before + 40);
  await app.drag("label:Resize the inspector", { x: -400 });
  expect(width()).toBe(420);
});

test("progress reports its share", async () => {
  const app = await gallery();
  expect(app.accessibility("id:progress")).toMatchObject({ role: "progressbar", label: "Export" });
  expect(app.shows("text:42%")).toBe(true);
});

test("a change of one signal redraws only what reads it", async () => {
  const app = await gallery();
  const reads = async (): Promise<number> => {
    await app.press("id:count-reads");
    return (JSON.parse(name(app, "id:reads")) as { x: number }).x;
  };
  await reads();
  const before = await reads();
  const work = app.workCounts();
  await app.press("id:unrelated");
  const after = app.workCounts();
  expect(name(app, "id:unrelated")).toBe("Tick 1");
  expect(await reads(), "the X field did not read its value again").toBe(before);
  expect(after.ops - work.ops, "ops for one label").toBeLessThanOrEqual(12);
  expect(after.textMeasures - work.textMeasures, "one label, measured for its box and its lines").toBeLessThanOrEqual(2);
});

test("the theme follows its signal without rebuilding the controls", async () => {
  const app = await gallery();
  expect(app.viewStyle("id:gallery")?.backgroundColor).toBe(`${PALETTES.dark.base}ff`);
  await app.press("id:x");
  await app.type("id:x-input", "9");
  await app.press("id:theme");
  expect([app.viewStyle("id:gallery")?.backgroundColor, app.viewStyle("id:inspector")?.backgroundColor]).toEqual([`${PALETTES.light.base}ff`, `${PALETTES.light.panel}ff`]);
});

test("a colour popup opens under its button, above it when there is no room, and never past the window", () => {
  const room = { width: 1000, height: 700 };
  expect(besideTrigger({ x: 700, y: 100, width: 200, height: 28 }, room)).toEqual({ marginLeft: 660, marginTop: 134 });
  expect(besideTrigger({ x: 700, y: 600, width: 200, height: 28 }, room)).toEqual({ marginLeft: 660, marginTop: "auto", marginBottom: 106 });
  expect(besideTrigger({ x: 2, y: 100, width: 28, height: 28 }, room)).toMatchObject({ marginLeft: 8 });
  expect(besideTrigger({ x: 960, y: 100, width: 40, height: 28 }, room)).toMatchObject({ marginLeft: 752 });
});
