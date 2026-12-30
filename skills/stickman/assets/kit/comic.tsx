import { Text, View } from "nsh";
import { AbsoluteFill, Sequence, Svg, useCurrentFrame } from "supermotion";
import { clamp, fixed, hash, overshoot, pen, type Pen, type Point } from "./pen";
import type { StickStyle } from "./styles";

const svg = (width: number, height: number, body: string) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${height}" width="${width}" height="${height}">${body}</svg>`;

export function Drawing(props: { style: StickStyle; draw: (p: Pen) => string }) {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <Svg src={() => svg(1080, 1920, props.draw(pen(props.style, frame())))} width={1080} height={1920} />
    </AbsoluteFill>
  );
}

export type Line = { id: string; from: number; to: number; text: string; x: number; y: number; width: number; tail: Point };

export function Bubble(props: { style: StickStyle; line: Line }) {
  return (
    <Sequence from={props.line.from} durationInFrames={props.line.to - props.line.from} name={props.line.id}>
      <BubbleShape style={props.style} line={props.line} />
    </Sequence>
  );
}

function BubbleShape(props: { style: StickStyle; line: Line }) {
  const frame = useCurrentFrame();
  const { style, line } = props;
  const rows = line.text.split("\n").length;
  const height = 60 + rows * 78;
  const tailY = line.tail[1] - line.y;
  const tailX = line.tail[0] - line.x;
  const boxHeight = Math.max(height, tailY) + 20;
  const frames = line.to - line.from;
  const pop = () => Math.max(0.01, Math.min(overshoot((frame() + 1) / 7), (frames - frame()) / 3));
  const outline = () => {
    const p = pen(style, frame() + line.from);
    const [w, r] = [line.width, 52];
    const root = clamp(tailX, 110, w - 110);
    const j = (i: number) => p.wobble(950 + i);
    return svg(w, boxHeight, p.shape(
      `M${r} 12H${w - r}Q${fixed(w - 10 + j(1))} 12 ${w - 10} ${r + 10}V${height - r}Q${w - 10} ${fixed(height + j(2))} ${w - r} ${height}H${root + 34}L${tailX} ${fixed(tailY + j(3))}L${root - 34} ${height}H${r}Q10 ${fixed(height + j(4))} 10 ${height - r}V${r + 10}Q${fixed(10 + j(5))} 12 ${r} 12Z`,
      style.card, 11, style.cardInk));
  };
  return (
    <View style={{ position: "absolute", left: line.x, top: line.y, width: line.width, height: boxHeight, transform: `scale(${pop()})` }}>
      <Svg src={outline} width={line.width} height={boxHeight} style={{ position: "absolute", left: 0, top: 0 }} />
      <Text style={{ position: "absolute", left: 10, top: 36, width: line.width - 20, textAlign: "center", color: style.cardInk, fontFamily: style.body, fontWeight: 700, fontSize: 64, lineHeight: 78 }}>{line.text}</Text>
    </View>
  );
}

export type Shout = { from: number; frames: number; text: string; x: number; y: number; size: number; tilt: number };

export function ShoutWord(props: { style: StickStyle; shout: Shout }) {
  return (
    <Sequence from={props.shout.from} durationInFrames={props.shout.frames} name="shout">
      <ShoutShape style={props.style} shout={props.shout} />
    </Sequence>
  );
}

const OUTLINE_OFFSETS = [[-8, 0], [8, 0], [0, -8], [0, 8], [-6, -6], [6, 6], [-6, 6], [14, 14]];

function ShoutShape(props: { style: StickStyle; shout: Shout }) {
  const frame = useCurrentFrame();
  const { style, shout } = props;
  const slam = () => (frame() < 3 ? 1.35 - frame() * 0.12 : 1) * clamp((shout.frames - frame()) / 3, 0.01, 1);
  const tilt = () => shout.tilt + (hash(shout.from, frame()) - 0.5) * 5;
  const word = (left: number, top: number, color: string) => (
    <Text style={{ position: "absolute", left, top, width: shout.size * shout.text.length * 0.7, color, fontFamily: style.display, fontWeight: 700, fontSize: shout.size, lineHeight: shout.size * 1.3 }}>{shout.text}</Text>
  );
  return (
    <View style={{ position: "absolute", left: shout.x, top: shout.y, width: shout.size * shout.text.length * 0.5, height: shout.size * 1.3, transform: `rotate(${tilt()}deg) scale(${slam()})` }}>
      {OUTLINE_OFFSETS.map(([left, top]) => word(left, top, style.id === "chalkboard" ? "#16261F" : style.ink))}
      {word(0, 0, style.flash)}
    </View>
  );
}

export type Card = { from: number; to: number; tag: [small: string, big: string]; title: string; size?: number };

export function HeadlineCard(props: { style: StickStyle; card: Card }) {
  return (
    <Sequence from={props.card.from} durationInFrames={props.card.to - props.card.from} name={props.card.tag.join("-")}>
      <CardShape style={props.style} card={props.card} />
    </Sequence>
  );
}

function CardShape(props: { style: StickStyle; card: Card }) {
  const frame = useCurrentFrame();
  const { style, card } = props;
  const drop = () => (card.from === 0 ? 1 : overshoot((frame() - 3) / 11));
  const size = card.size ?? 74;
  const paper = () => {
    const p = pen(style, frame());
    const j = (i: number) => fixed(p.wobble(900 + i));
    return svg(1000, 256,
      `<path d="M22 24H990V250H22Z" fill="${style.cardInk}"/>` +
      p.shape(`M10 ${j(1)}m0 10L978 ${10 + Number(j(2))}L${976 + Number(j(3))} 236L${10 + Number(j(4))} 238Z`, style.card, 9, style.cardInk) +
      p.shape("M10 10H206V238H10Z", style.accent, 9, style.cardInk) + p.line("M58 -4V26M158 -4V26", 13, style.cardInk));
  };
  return (
    <View style={{ position: "absolute", left: 40, top: 116, width: 1000, height: 256, transform: `translateY(${(drop() - 1) * 420}px) rotate(${(1 - drop()) * 7 - 0.6}deg)` }}>
      <Svg src={paper} width={1000} height={256} style={{ position: "absolute", left: 0, top: 0 }} />
      <Text style={{ position: "absolute", left: 10, top: 28, width: 196, textAlign: "center", color: "#FFF8EA", fontFamily: style.display, fontWeight: 700, fontSize: 44, lineHeight: 54 }}>{card.tag[0]}</Text>
      <Text style={{ position: "absolute", left: 10, top: 84, width: 196, textAlign: "center", color: "#FFF8EA", fontFamily: style.display, fontWeight: 700, fontSize: 112, lineHeight: 136 }}>{card.tag[1]}</Text>
      <View style={{ position: "absolute", left: 238, top: 14, width: 724, height: 220, justifyContent: "center" }}>
        <Text style={{ color: style.cardInk, fontFamily: style.display, fontWeight: 700, fontSize: size, lineHeight: size * 1.24 }}>{card.title}</Text>
      </View>
    </View>
  );
}
