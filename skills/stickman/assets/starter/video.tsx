import { mount } from "nsh";
import { AbsoluteFill, Audio, Composition } from "supermotion";
import {
  Bubble, Drawing, HeadlineCard, STICK_STYLES, ShoutWord, backdrop, bigButton, cameraAt, clamp, distant, figure, filmed, floor, group, hit, impactFrame, mouthOpen, place, shockRing, smoke, smooth,
  type CameraKey, type Card, type Line, type Pen, type Shout, type StickStyleId,
} from "../kit/index";
import { LOUDNESS } from "./loudness";

const STYLE: StickStyleId = "pop-panel";
const style = STICK_STYLES[STYLE];
const ground = style.grounds[0];
const DURATION = 240;
const FLOOR = 1430;
const FEET = 1560;
const SIZE = 1.4;
const BUTTON: [number, number] = [545, FEET - 120];

const ARRIVE = 44;
const PRESS = 97;
const BOOM = 105;
const lines: Line[] = [
  { id: "v1", from: 52, to: 92, text: "Tiny change.", x: 70, y: 560, width: 560, tail: [330, 880] },
  { id: "v2", from: 166, to: 240, text: "Define tiny.", x: 450, y: 560, width: 560, tail: [790, 775] },
];
const [tiny, define] = lines;
const card: Card = { from: 0, to: DURATION, tag: ["DAY", "1"], title: "Quick fix before\nthe weekend" };
const shout: Shout = { from: BOOM, frames: 26, text: "BOOM!", x: 215, y: 1490, size: 220, tilt: -7 };
const camera: CameraKey[] = [
  { frame: 0, x: 540, y: 960, zoom: 1 },
  { frame: 92, x: 540, y: 1000, zoom: 1.03 },
  { frame: BOOM, x: 540, y: 1060, zoom: 1.12 },
  { frame: BOOM + 14, x: 540, y: 960, zoom: 1 },
  { frame: DURATION, x: 545, y: 965, zoom: 1.03 },
];

function dev(p: Pen) {
  const f = p.frame;
  const since = f - BOOM;
  const walking = f < ARRIVE;
  const x = -160 + smooth(f / ARRIVE) * 480 - (since >= 0 ? 90 * (1 - Math.exp(-since / 5)) : 0);
  const reach = smooth((f - PRESS + 9) / 8);
  const pressing = f >= PRESS - 9 && since < 0;
  return figure(p, {
    x, y: FEET, scale: SIZE, head: "box", seed: 40,
    legs: walking ? { walk: f * 0.42 } : "stand",
    lean: pressing ? reach * 26 : -hit(since) * 46,
    tilt: -hit(since) * 22,
    squash: 1 + hit(since) * 0.12,
    soot: since >= 0 ? 1 : 0,
    arms: pressing ? { right: { to: [74 + reach * 70, -150 + reach * 34], bend: -20 } } : since >= 0 && since < 40 ? "flinch" : "rest",
    face: {
      eyes: since >= 0 && since < 40 ? "wide" : since >= 40 ? "calm" : "open",
      look: since >= 60 ? [0.9, -0.1] : pressing ? [0.6, 0.7] : [0.3, 0],
      mouth: since >= 0 ? "wavy" : "smile",
      open: mouthOpen(tiny, f, LOUDNESS),
    },
  });
}

function boss(p: Pen) {
  const f = p.frame;
  const since = f - BOOM;
  return figure(p, {
    x: 800, y: FEET, scale: SIZE, wear: "propeller", seed: 70,
    lean: hit(since) * 20,
    arms: since > 44 ? "folded" : since >= 0 ? "flinch" : "rest",
    face: { eyes: since > 44 ? "stern" : since >= 0 ? "squeeze" : "goofy", look: [-0.8, 0], mouth: since > 44 ? "frown" : since >= 0 ? "wavy" : "goofy", open: mouthOpen(define, f, LOUDNESS) },
  });
}

function world(p: Pen) {
  const f = p.frame;
  const since = f - BOOM;
  const view = cameraAt(camera, f, [BOOM], 34);
  if (since === 0 || since === 1) return impactFrame(p, BUTTON) + filmed(view, dev(p) + boss(p));
  const pressed = clamp((f - PRESS) / 3) * (since < 0 ? 1 : 0.7);
  const puffs = [0, 1, 2].map((i) => smoke(p, since - i * 5, [BUTTON[0] + (i - 1) * 90, BUTTON[1]], 80 + i, 2)).join("");
  return filmed(distant(view), backdrop(p, ground, [540, 1150], FLOOR)) +
    filmed(view, floor(p, ground, FLOOR) + boss(p) + group(place(BUTTON[0], FEET + 6, 0, 1.25), bigButton(p, pressed)) + dev(p) + shockRing(p, since, BUTTON) + puffs);
}

function Short() {
  return (
    <AbsoluteFill style={{ backgroundColor: ground.base, overflow: "hidden" }}>
      <Drawing style={style} draw={world} />
      <ShoutWord style={style} shout={shout} />
      <HeadlineCard style={style} card={card} />
      {lines.map((line) => <Bubble style={style} line={line} />)}
      <Audio src="assets/sfx.wav" />
      {lines.filter((line) => LOUDNESS[line.id]).map((line) => <Audio src={`assets/${line.id}.wav`} from={line.from} voice />)}
    </AbsoluteFill>
  );
}

mount(() => <Composition id="main" width={1080} height={1920} fps={30} durationInFrames={DURATION} component={Short} background={style.ink} audio={{ loudness: -14 }} />);
