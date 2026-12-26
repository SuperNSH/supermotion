import { expect, open, test, type App } from "nsh/test";

import { DIALOGS, type Report, type Swept } from "./sweep.ts";

const SCENES = ["empty", "nothing selected", "playing", "a shape", "text", "media", "three", "a group", "a locked layer"];

const DOES: Record<string, readonly string[]> = {
  "tool": ["stage.tool.text", "stage.tool.shape", "stage.tool.badge", "stage.tool.hand", "timeline.razor", "timeline.slip"],
  "selectedIds+selection": ["stage.selectAll", "stage.invert", "stage.deselect", "edit.release"],
  "encloses": ["stage.enclose"],
  "mode": ["stage.mask"],
  "layers": ["stage.removeMask", "stage.align.left", "stage.align.centerH", "stage.align.right", "stage.align.top", "stage.align.centerV", "stage.align.bottom", "stage.flipHorizontal", "stage.flipVertical", "stage.order.front", "stage.order.up", "stage.order.down", "stage.order.back", "stage.nudge.left", "stage.nudge.left.big", "stage.nudge.right", "stage.nudge.right.big", "stage.nudge.up", "stage.nudge.up.big", "stage.nudge.down", "stage.nudge.down.big", "timeline.trimStart", "timeline.trimEnd", "timeline.visibility", "timeline.lock", "timeline.nudgeLeft", "timeline.nudgeRight", "timeline.nudgeLeftMore", "timeline.nudgeRightMore", "animation.paste", "animation.remove"],
  "zoom": ["stage.zoomIn", "stage.zoomOut", "stage.fill", "stage.zoom50", "stage.zoom100", "stage.zoom200"],
  "zoom+pan": ["stage.zoomSelection"],
  "fullscreen": ["stage.fullscreen"],
  "snapping": ["stage.snapping"],
  "rulers": ["stage.rulers"],
  "guidesShown": ["stage.guides"],
  "guidesLocked": ["stage.lockGuides"],
  "grid": ["stage.grid"],
  "safeAreas": ["stage.safe"],
  "checkerboard": ["stage.checkerboard"],
  "motionPath": ["stage.motionPath"],
  "exact": ["stage.exact"],
  "compare": ["stage.compare"],
  "selectedIds+layers+selection": ["timeline.split", "timeline.splitAll", "timeline.delete", "timeline.rippleDelete", "timeline.cut", "timeline.paste", "timeline.duplicate", "timeline.group", "add.title", "add.subtitle", "add.body", "add.outline", "add.neon", "add.rect", "add.ellipse", "add.triangle", "add.star", "add.line", "add.arrow", "add.frame", "add.quote", "add.badge", "add.badge-live", "add.badge-sale"],
  "renaming": ["timeline.rename"],
  "lanes": ["timeline.keyframes"],
  "frame": ["timeline.previousKeyframe", "timeline.nextKeyframe", "timeline.previousEdit", "timeline.nextEdit", "play.previous", "play.next", "play.back", "play.forward", "play.start", "play.end"],
  "goingTo": ["timeline.goTo"],
  "inFrame+outFrame": ["timeline.marksToSelection"],
  "timelineView": ["timeline.zoomIn", "timeline.zoomSelection"],
  "timelineSettings": ["timeline.snapping", "timeline.ripple", "timeline.follow.smooth", "timeline.follow.off", "timeline.format.frames", "timeline.format.seconds", "timeline.rows.compact", "timeline.rows.tall"],
  "dock": ["timeline.graph"],
  "dialog": ["file.versions", "file.copyOverlay", "file.export", "file.exportFrame", "app.preferences", "app.palette", "app.shortcuts", "app.help", "app.system"],
  "queue": ["file.queue"],
  "playing": ["play.toggle"],
  "loop": ["play.loop"],
  "inFrame": ["play.in"],
  "outFrame": ["play.out"],
  "markers": ["play.marker"],
  "selectedIds+frame+layers+selection": ["add.typewriter", "add.rise", "add.pop", "add.blur-in", "add.lower-third", "add.progress"],
  "layout": ["panel.text", "panel.shapes", "panel.elements", "panel.effects", "panel.captions", "panel.layers", "panel.left", "panel.right", "workspace.captions", "workspace.colour"],
  "activeTab": ["panel.animate", "panel.markers", "panel.history", "panel.problems"],
  "activeTab+layout": ["workspace.animate"],
  "prefs": ["view.theme"],
};

const MAY_REST: Record<string, readonly string[]> = {
  "the state it asks for is there": ["stage.tool.select", "stage.fit", "timeline.fit", "timeline.zoomOut", "timeline.zoomSelection", "stage.selectAll", "stage.align.centerV", "panel.media", "panel.inspector", "workspace.edit", "workspace.reset", "edit.release", "timeline.follow.page", "timeline.format.timecode", "timeline.rows.normal"],
  "the clip fills the composition": ["timeline.nudgeLeft", "timeline.nudgeRight", "timeline.nudgeLeftMore", "timeline.nudgeRightMore"],
  "it fills a clipboard or a file": ["timeline.copy", "style.copy", "style.paste", "animation.copy", "file.save", "file.copyTsx"],
};
const RESTS = new Set(Object.values(MAY_REST).flat());

async function sweep(app: App, scene: string): Promise<Swept[]> {
  const report = (): Report | null => JSON.parse(app.accessibility("id:at-sweep")?.name ?? "null") as Report | null;
  await app.press(`label:sweep: ${scene}`);
  await app.waitUntil(() => report()?.sweep === scene, { timeout: 20_000 });
  return report()!.swept;
}

test("every command does something where it is offered, in one step of undo, and says what it needs where it is not", async () => {
  const app = await open("./shell.tsx", { width: 1100, height: 760, platform: "macos" });
  const wrong: string[] = [];
  for (const scene of SCENES) {
    for (const { id, enabled, changed, steps, error, needs } of await sweep(app, scene)) {
      const edits = changed.some((part) => part === "layers" || part === "markers" || part === "guides");
      if (error !== null) wrong.push(`${scene}: ${id} throws ${error}`);
      if (!enabled && needs === null) wrong.push(`${scene}: ${id} is off without a reason`);
      if (enabled && changed.length === 0 && !RESTS.has(id)) wrong.push(`${scene}: ${id} is offered and does nothing`);
      if (steps !== (edits ? 1 : 0)) wrong.push(`${scene}: ${id} takes ${steps} steps of undo`);
    }
  }
  expect(wrong).toEqual([]);
});

test("each command changes the part of the studio its name speaks of, and nothing else", async () => {
  const app = await open("./shell.tsx", { width: 1100, height: 760, platform: "macos" });
  await sweep(app, "empty");
  const changed = new Map((await sweep(app, "a shape")).map((swept) => [swept.id, swept.changed.join("+")]));
  const wrong = Object.entries(DOES).flatMap(([parts, ids]) => ids.filter((id) => changed.get(id) !== parts).map((id) => `${id}: ${changed.get(id)}, not ${parts}`));
  expect(wrong).toEqual([]);
});

test("the command palette opens every dialog, Escape closes it, and a command that is off says why", async () => {
  const app = await open("./shell.tsx", { width: 1100, height: 760, platform: "macos" });
  await app.press("label:20 layers");
  const commands = await sweep(app, "a shape");
  for (const [id, title] of Object.entries(DIALOGS)) {
    const command = commands.find((candidate) => candidate.id === id)!;
    if (!command.enabled || id === "app.palette") continue;
    await app.keyboard.press("mod+k");
    await app.type("label:Search commands", command.title);
    await app.keyboard.press("enter");
    await app.waitUntil(() => app.count(`text:${title}`) > 0 && app.count("id:command-palette") === 0);
    await app.keyboard.press("escape");
    await app.waitUntil(() => app.count("role:dialog") === 0);
  }
  await app.keyboard.press("mod+k");
  await app.type("label:Search commands", "ungroup");
  expect(app.accessibility("id:needs-timeline.ungroup")?.name).toBe("Select a group that is not locked");
});
