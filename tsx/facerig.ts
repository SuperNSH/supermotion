import { parseColor } from "./color-parse";
import { type MouthShape, mouthWeights, type VisemeCue } from "./lipsync";
import { createRandom } from "./noise";
import { finite, within } from "./shot3d";
import { lookAtAngles, type Material3D, svgTexture, type Vec2, type Vec3 } from "./three";

export type FaceMood3D = "neutral" | "happy" | "sad" | "angry" | "wow" | "sleepy";

export type FaceLook3D = Vec2 | { from: Vec3; to: Vec3; facing?: number };

export type FaceRigOptions3D = {
  part: string;
  frame: number;
  fps: number;
  cues?: readonly VisemeCue[];
  look?: FaceLook3D;
  mood?: FaceMood3D | Readonly<Partial<Record<FaceMood3D, number>>>;
  seed?: string | number;
  alive?: boolean;
  skin?: string;
  pupil?: string;
  brow?: string;
  size?: number;
};

type MoodPose = {
  browLift: number;
  browTilt: number;
  upperLid: number;
  lowerLid: number;
  eye: number;
  smile: number;
  mouth: Vec2;
};

const MOODS: Readonly<Record<FaceMood3D, MoodPose>> = {
  neutral: { browLift: 0, browTilt: 0, upperLid: 0, lowerLid: 0, eye: 1, smile: 3, mouth: [22, 3] },
  happy: { browLift: 5, browTilt: -1, upperLid: 0, lowerLid: 0.24, eye: 1, smile: 15, mouth: [31, 5] },
  sad: { browLift: 1, browTilt: -11, upperLid: 0.22, lowerLid: 0, eye: 0.96, smile: -11, mouth: [20, 2] },
  angry: { browLift: -7, browTilt: 12, upperLid: 0.2, lowerLid: 0.14, eye: 1, smile: -7, mouth: [24, 3] },
  wow: { browLift: 15, browTilt: -2, upperLid: 0, lowerLid: 0, eye: 1.14, smile: 0, mouth: [13, 17] },
  sleepy: { browLift: -2, browTilt: -4, upperLid: 0.55, lowerLid: 0.06, eye: 1, smile: 0, mouth: [15, 2] },
};

const SPOKEN: Readonly<Record<Exclude<MouthShape, "rest">, Vec2>> = {
  open: [20, 22],
  wide: [30, 12],
  round: [12, 15],
  closed: [20, 2],
  teeth: [24, 8],
};

const VIEW = 256;
const EYES_X = [88, 168] as const;
const EYE_Y = 100;
const EYE_RADII: Vec2 = [19, 25];
const LID_MEETS = 9;
const MOUTH_Y = 170;
const PUPIL_TRAVEL = 0.6;
const FULL_LOOK_DEGREES = 45;
const BLINK = { shut: 0.07, held: 0.04, open: 0.15, again: 0.32, twice: 0.16, shortestGap: 1.7, spread: 3.8 };
const DART = { travel: 0.05, shortestHold: 0.45, spread: 1.9, home: 0.4, reach: [0.3, 0.18] as Vec2 };

function shown(value: number): string {
  return (Math.round(value * 100) / 100 || 0).toString();
}

function clamp(value: number, low: number, high: number): number {
  return Math.min(high, Math.max(low, value));
}

function mix(from: number, to: number, amount: number): number {
  return from + (to - from) * amount;
}

function moodPose(component: string, mood: FaceRigOptions3D["mood"] = "neutral"): MoodPose {
  const weights = typeof mood === "string" ? { [mood]: 1 } : mood;
  const parts = Object.entries(weights).map(([name, weight = 0]) => {
    if (!Object.hasOwn(MOODS, name)) {
      throw new Error(`${component}: unknown mood "${name}"; use one of ${Object.keys(MOODS).join(", ")}`);
    }
    return { pose: MOODS[name as FaceMood3D], weight: within(component, `mood.${name}`, weight, 0, 1) };
  });
  const given = parts.reduce((sum, part) => sum + part.weight, 0);
  if (given < 1) parts.push({ pose: MOODS.neutral, weight: 1 - given });
  const total = Math.max(1, given);
  const blend = (of: (pose: MoodPose) => number) => parts.reduce((sum, { pose, weight }) => sum + of(pose) * weight, 0) / total;
  return {
    browLift: blend((pose) => pose.browLift),
    browTilt: blend((pose) => pose.browTilt),
    upperLid: blend((pose) => pose.upperLid),
    lowerLid: blend((pose) => pose.lowerLid),
    eye: blend((pose) => pose.eye),
    smile: blend((pose) => pose.smile),
    mouth: [blend((pose) => pose.mouth[0]), blend((pose) => pose.mouth[1])],
  };
}

function lidAfter(since: number): number {
  const { shut, held, open } = BLINK;
  if (since <= 0 || since >= shut + held + open) return 0;
  if (since < shut) return since / shut;
  return since < shut + held ? 1 : 1 - (since - shut - held) / open;
}

function blinkAt(seed: string | number, seconds: number): number {
  const random = createRandom(`${seed}:blink`);
  let shutAt = 0;
  let lid = 0;
  while (true) {
    shutAt += BLINK.shortestGap + random.next() * BLINK.spread;
    if (shutAt > seconds) return lid;
    const twice = random.next() < BLINK.twice;
    lid = Math.max(lidAfter(seconds - shutAt), twice ? lidAfter(seconds - shutAt - BLINK.again) : 0);
  }
}

function dartAt(seed: string | number, seconds: number): Vec2 {
  const random = createRandom(`${seed}:dart`);
  let from: Vec2 = [0, 0];
  let to: Vec2 = [0, 0];
  let movedAt = 0;
  while (true) {
    const next = movedAt + DART.shortestHold + random.next() ** 2 * DART.spread;
    if (next > seconds) break;
    from = to;
    const aim: Vec2 = [(random.next() * 2 - 1) * DART.reach[0], (random.next() * 2 - 1) * DART.reach[1]];
    to = random.next() < DART.home ? [0, 0] : aim;
    movedAt = next;
  }
  const moved = clamp((seconds - movedAt) / DART.travel, 0, 1);
  return [mix(from[0], to[0], moved), mix(from[1], to[1], moved)];
}

function gazeOf(component: string, look: FaceLook3D = [0, 0]): Vec2 {
  if ("from" in look) {
    const [pitch, yaw] = lookAtAngles(look.from, look.to);
    const ahead = yaw + 180 - finite(component, "look.facing", look.facing ?? 0);
    const turn = ahead - 360 * Math.round(ahead / 360);
    return [clamp(turn / FULL_LOOK_DEGREES, -1, 1), clamp(-pitch / FULL_LOOK_DEGREES, -1, 1)];
  }
  const [right, up] = look;
  return [within(component, "look[0]", right, -1, 1), -within(component, "look[1]", up, -1, 1)];
}

function withinEye([x, y]: Vec2): Vec2 {
  const far = Math.max(1, Math.hypot(x, y));
  return [x / far, y / far];
}

function eyeSvg(x: number, index: number, pose: MoodPose, gaze: Vec2, blink: number, colors: { skin: string; pupil: string; brow: string }): string {
  const [rx, ry] = EYE_RADII;
  const upper = mix(-ry - 3, LID_MEETS, Math.max(pose.upperLid, blink));
  const lower = mix(ry + 3, LID_MEETS, Math.max(pose.lowerLid, blink));
  const px = gaze[0] * rx * PUPIL_TRAVEL;
  const py = gaze[1] * ry * PUPIL_TRAVEL;
  const wide = rx + 3;
  const lash = (y: number, bow: number) =>
    `<path d="M${-rx - 1} ${shown(y)}Q0 ${shown(y + bow)} ${rx + 1} ${shown(y)}" stroke="${colors.brow}" stroke-width="4.5" fill="none" stroke-linecap="round"/>`;
  const lids = [
    upper > -ry - 2 ? `<path d="M${-wide} ${-ry - 3}H${wide}V${shown(upper)}Q0 ${shown(upper + 7)} ${-wide} ${shown(upper)}Z" fill="${colors.skin}"/>${lash(upper, 7)}` : "",
    lower < ry + 2 ? `<path d="M${-wide} ${ry + 3}H${wide}V${shown(lower)}Q0 ${shown(lower + mix(-16, 7, blink))} ${-wide} ${shown(lower)}Z" fill="${colors.skin}"/>` : "",
  ];
  const clip = `eye${index}`;
  return (
    `<clipPath id="${clip}"><ellipse rx="${rx}" ry="${ry}"/></clipPath>` +
    `<g transform="translate(${x} ${EYE_Y}) scale(${shown(pose.eye)})"><ellipse rx="${rx}" ry="${ry}" fill="#ffffff"/>` +
    `<g clip-path="url(#${clip})"><circle cx="${shown(px)}" cy="${shown(py + 2)}" r="12" fill="${colors.pupil}"/>` +
    `<circle cx="${shown(px + 4)}" cy="${shown(py - 4)}" r="4" fill="#ffffff"/></g>${lids[1]}${lids[0]}</g>`
  );
}

function browsSvg({ browLift, browTilt }: MoodPose, color: string): string {
  const outer = 62 - browLift - browTilt * 0.5;
  const inner = 58 - browLift + browTilt;
  const arch = Math.min(outer, inner) - 9 + Math.abs(browTilt) * 0.5;
  const one = (from: number, peak: number, to: number) => `M${from} ${shown(outer)}Q${peak} ${shown(arch)} ${to} ${shown(inner)}`;
  return `<path d="${one(68, 88, 106)}${one(188, 168, 150)}" stroke="${color}" stroke-width="7" fill="none" stroke-linecap="round"/>`;
}

function mouthSvg(half: number, height: number, smile: number, teeth: number): string {
  const x = VIEW / 2;
  const corner = MOUTH_Y - smile * 0.6;
  const bend = (middle: number) => shown((middle - corner * 0.25) / 0.75);
  const top = MOUTH_Y + smile * 0.4 - height;
  const bottom = MOUTH_Y + smile * 0.4 + height;
  const [left, right] = [shown(x - half), shown(x + half)];
  const between = (upper: number, lower: number) =>
    `M${left} ${shown(corner)}C${left} ${bend(upper)} ${right} ${bend(upper)} ${right} ${shown(corner)}C${right} ${bend(lower)} ${left} ${bend(lower)} ${left} ${shown(corner)}Z`;
  const lips = `<path d="${between(top, bottom)}" fill="#5a1220" stroke="#5a1220" stroke-width="3" stroke-linejoin="round"/>`;
  if (height < 4) return lips;
  const inside = `<clipPath id="mouth"><path d="${between(top, bottom)}"/></clipPath>`;
  const tongue = `<ellipse cx="${x}" cy="${shown(mix(top, bottom, 0.86))}" rx="${shown(half * 0.55)}" ry="${shown(height * 0.42)}" fill="#f07a80"/>`;
  const bite = `<rect x="${left}" y="${shown(Math.min(top, corner) - 2)}" width="${shown(half * 2)}" height="${shown(Math.max(0, top - Math.min(top, corner)) + 2 + height * 0.55 * teeth)}" fill="#ffffff"/>`;
  return `${inside}${lips}<g clip-path="url(#mouth)">${tongue}${teeth > 0.05 ? bite : ""}</g>`;
}

export function faceRig(options: FaceRigOptions3D): Record<string, Material3D> {
  const component = "faceRig";
  const { part, cues = [], seed = 0, alive = true, size = VIEW } = options;
  if (typeof part !== "string" || part === "") throw new Error(`${component}: part must name a material, mesh or node of the model`);
  if (!Number.isInteger(size)) throw new Error(`${component}: size must be a whole number of pixels, got ${size}`);
  within(component, "size", size, 16, 4096);
  const fps = within(component, "fps", options.fps, 1e-3);
  const frame = finite(component, "frame", options.frame);
  const colors = { skin: options.skin ?? "#c98a62", pupil: options.pupil ?? "#1a1020", brow: options.brow ?? "#2a1410" };
  for (const color of Object.values(colors)) {
    if (parseColor(color, component)[3] < 1) throw new Error(`${component}: ${color} is see-through; the face needs solid colors`);
  }
  const seconds = Math.max(0, frame) / fps;
  const pose = moodPose(component, options.mood);
  const aim = gazeOf(component, options.look);
  const dart = alive ? dartAt(seed, seconds) : [0, 0];
  const gaze = withinEye([aim[0] + dart[0], aim[1] + dart[1]]);
  const blink = alive ? blinkAt(seed, seconds) : 0;
  const { rest, ...spoken } = mouthWeights(cues, frame, { fps });
  const shapes = Object.entries(spoken) as [keyof typeof SPOKEN, number][];
  const mouth = (axis: 0 | 1) => shapes.reduce((sum, [shape, weight]) => sum + SPOKEN[shape][axis] * weight, pose.mouth[axis] * rest);
  const teeth = clamp(spoken.teeth + spoken.wide * 0.9 + spoken.open * 0.35, 0, 1);
  const eyes = EYES_X.map((x, index) => eyeSvg(x, index, pose, gaze, blink, colors)).join("");
  const svg =
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${VIEW} ${VIEW}"><rect width="${VIEW}" height="${VIEW}" fill="${colors.skin}"/>` +
    `${eyes}${browsSvg(pose, colors.brow)}${mouthSvg(mouth(0), mouth(1), pose.smile * mix(0.45, 1, rest), teeth)}</svg>`;
  return { [part]: { map: svgTexture(svg, size, size) } };
}
