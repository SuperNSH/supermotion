import { mount, Text } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";
import {
  Drawing, STICK_STYLES, aimedGun, backdrop, figure, floor, group, lollipop, notepad, place, questionMarks, splatter, sweat,
  type Figure, type Pen, type StickStyle, type StickStyleId,
} from "../kit/index";

const cast: Partial<Figure>[] = [
  { arms: "think", wear: "loops", face: { eyes: "calm", look: [0.6, -0.9], mouth: "flat" } },
  { arms: "hips", wear: "star", face: { eyes: "calm", look: [-0.4, 0], mouth: "flat" } },
  { arms: "folded", wear: "propeller", face: { eyes: "stern", mouth: "frown" } },
  { arms: "flinch", head: "box", face: { eyes: "squeeze", mouth: "wavy" } },
  { arms: "cheer", legs: { run: 0.9 }, face: { eyes: "wide", mouth: "smile", open: 0.8 } },
  { arms: "shrug", legs: { walk: 0.7 }, face: { eyes: "shut", mouth: "flat" } },
];

function sheet(p: Pen) {
  const ground = p.style.grounds[0];
  const face: [number, number] = [400, 500];
  const feet = face[1] + 430;
  const shot = aimedGun(p, { target: face, angle: 24, sinceShot: 1, seed: 5 });
  const hero = figure(p, { x: face[0], y: feet, head: "burst", soot: 1, arms: { right: { to: [shot.hand[0] - face[0], shot.hand[1] - feet], bend: -40 } }, face: { eyes: "wide", mouth: "wavy" } });
  const holding: Partial<Figure>[] = [
    { arms: { left: { to: [-104, -240], bend: 30, hold: group(place(0, -92), lollipop(p)) } }, face: { eyes: "goofy", mouth: "goofy" } },
    { arms: { left: { to: [-40, -200], bend: 30 }, right: { to: [40, -206], bend: -50, hold: group(place(-36, 6), notepad(p)) } }, face: { eyes: "calm", look: [0, 0.8], mouth: "flat" } },
  ];
  const crowd = [...cast, ...holding].map((one, i) => figure(p, { ...one, x: 150 + (i % 4) * 262, y: 1390 + Math.floor(i / 4) * 450, scale: 0.8, seed: 100 + i * 40 })).join("");
  return backdrop(p, ground, face, 980) + floor(p, ground, 980) + group(place(...face), splatter(p, 6, 24, 9)) + hero + shot.drawing + crowd + questionMarks(p, 30, [252, 1050]) + sweat(p, [1020, 1080]);
}

function Gallery(props: { style: StickStyle }) {
  return (
    <AbsoluteFill style={{ backgroundColor: props.style.grounds[0].base }}>
      <Drawing style={props.style} draw={sheet} />
      <Text style={{ position: "absolute", left: 60, top: 60, color: props.style.ink, fontFamily: props.style.display, fontWeight: 700, fontSize: 84, lineHeight: 104 }}>{props.style.id}</Text>
    </AbsoluteFill>
  );
}

mount(() => (
  <>
    {(Object.keys(STICK_STYLES) as StickStyleId[]).map((id) => (
      <Composition id={id} width={1080} height={1920} fps={30} durationInFrames={30} component={() => <Gallery style={STICK_STYLES[id]} />} />
    ))}
  </>
));
