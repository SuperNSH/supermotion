import { Canvas, computed, OffscreenCanvas, Text, View, type CanvasRenderingContext2D, type JSX, type TextStyle, type ViewStyle } from "nsh";

import type { EasingFunction } from "./easing";
import { FrameContext, isLive } from "./host";
import { useKit } from "./kit";
import { fail, kitArgs, ONE_TEXT, positive, resolveFont, setCanvasFont, textStyle, type Font, type TextFont, type TextLayout } from "./text-layout";
import {
  combinePoses,
  CUE_STYLES,
  cueAt,
  cueSpans,
  edgePose,
  motionUnit,
  REST_POSE,
  TEXT_MOTION_KINDS,
  TEXT_MOTION_UNITS,
  textUnits,
  wordLit,
  wordScale,
  type Cue,
  type CueSpan,
  type CueStyle,
  type TextMotion,
  type TextMotionKind,
  type TextMotionUnit,
  type TextUnitPose,
} from "./text-motion";

export type { Cue, CueStyle, CueWord, TextMotionKind, TextMotionUnit } from "./text-motion";

export type MotionTextStyle = TextFont & {
  width?: number;
  textTransform?: "none" | "uppercase" | "lowercase" | "capitalize";
  textDecorationLine?: "none" | "underline" | "line-through";
  textShadow?: string;
};

export type TextOutline = { color: string; width: number };

export type TextMotionStep = { kind: TextMotionKind; unit?: TextMotionUnit; duration: number; stagger?: number; easing?: EasingFunction };

export type MotionTextProps = {
  children: string;
  style?: MotionTextStyle;
  outline?: TextOutline;
  enter?: TextMotionStep;
  leave?: TextMotionStep;
  durationInFrames?: number;
};

export type CueTextProps = {
  cues: readonly Cue[];
  mode?: CueStyle;
  activeColor?: string;
  style?: MotionTextStyle;
  outline?: TextOutline;
};

type Glyph = { text: string; start: number; end: number; line: number; x: number; y: number; width: number; height: number };
type Unit = { index: number; x: number; y: number; width: number; height: number };
type Units = { of: Map<Glyph, Unit>; count: number };
type Look = { font: Font; style: MotionTextStyle; outline: TextOutline | null };
type Motion = TextMotion<EasingFunction>;
type Edge = { edge: "in" | "out"; motion: Motion };
type PlacedPose = TextUnitPose & { dx: number };
type Piece = { text: string; advance?: number; style: () => ViewStyle; color?: () => string | undefined };
type Segment = { text: string; start: number; end: number; span: CueSpan | null };

const NO_STYLE = (): ViewStyle => ({});
const OUTLINE_PAD_EM = 0.5;
const LIVE_SPACE_EM = 0.28;
const LIVE_BASELINE_EM = 0.36;
const DEFAULT_LINE_HEIGHT = 1.2;
const FULL_TURN = Math.PI * 2;
const OPAQUE_COLOR = /^#(?:[0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{6}ff)$/i;
const FINENESS: Record<TextMotionUnit, number> = { character: 0, word: 1, line: 2 };
const NO_TEXT: TextLayout = { by: "char", width: 0, height: 0, ascent: 0, descent: 0, units: [] };

function easeOut(p: number): number {
  return 1 - (1 - p) ** 3;
}

function motionOf(name: "enter" | "leave", step: TextMotionStep | undefined): Motion | null {
  if (step === undefined) return null;
  const { kind, unit = "character", stagger = 0, easing = easeOut } = step;
  if (!TEXT_MOTION_KINDS.includes(kind)) fail("MotionText", `${name}.kind must be one of ${TEXT_MOTION_KINDS.join(", ")}, not "${kind}"`);
  if (!TEXT_MOTION_UNITS.includes(unit)) fail("MotionText", `${name}.unit must be one of ${TEXT_MOTION_UNITS.join(", ")}, not "${unit}"`);
  if (!(Number.isFinite(stagger) && stagger >= 0)) fail("MotionText", `${name}.stagger must be a number from 0, not ${stagger}`);
  return { kind, unit, duration: positive("MotionText", `${name}.duration`, step.duration), stagger, easing };
}

function transformed(text: string, transform: MotionTextStyle["textTransform"]): string {
  if (transform === "uppercase") return text.toUpperCase();
  if (transform === "lowercase") return text.toLowerCase();
  if (transform === "capitalize") return text.replace(/(^|\s)(\S)/gu, (_, before: string, letter: string) => before + letter.toUpperCase());
  return text;
}

function lookOf(component: string, style: MotionTextStyle | undefined, outline: TextOutline | undefined): Look {
  return { font: resolveFont(component, style ?? {}), style: style ?? {}, outline: outline !== undefined && outline.width > 0 ? outline : null };
}

function flowStyle(look: Look): TextStyle {
  return { ...textStyle(look.font), width: look.style.width, textDecorationLine: look.style.textDecorationLine };
}

function runStyle(look: Look): TextStyle {
  return { ...textStyle(look.font), numberOfLines: 1, textAlign: "left", textDecorationLine: look.style.textDecorationLine };
}

function shadowFilter(look: Look): string | undefined {
  return look.style.textShadow === undefined ? undefined : `drop-shadow(${look.style.textShadow})`;
}

function layoutOf(look: Look, text: string): TextLayout | null {
  return text.trim() === "" ? NO_TEXT : useKit<TextLayout | null>("text-units", kitArgs(look.font, text, { by: "char", maxWidth: look.style.width }), null)();
}

function glyphsOf(layout: TextLayout, text: string): Glyph[] {
  let at = 0;
  return layout.units.flatMap((unit) => {
    const start = unit.text.trim() === "" ? -1 : text.indexOf(unit.text, at);
    if (start < 0) return [];
    at = start + unit.text.length;
    return [{ ...unit, start, end: at }];
  });
}

function unitsOf(glyphs: readonly Glyph[], text: string, unit: TextMotionUnit): Units {
  const wordEnds = unit === "word" ? [...text.matchAll(/\S+/g)].map((match) => match.index + match[0].length) : [];
  const of = new Map<Glyph, Unit>();
  const seen = new Map<number, Unit>();
  let word = 0;
  glyphs.forEach((glyph, order) => {
    while (word < wordEnds.length && glyph.start >= wordEnds[word]) word += 1;
    const key = unit === "character" ? order : unit === "word" ? word : glyph.line;
    const known = seen.get(key);
    const made = known ?? { index: seen.size, x: glyph.x, y: glyph.y, width: glyph.width, height: glyph.height };
    if (known === undefined) seen.set(key, made);
    const right = Math.max(made.x + made.width, glyph.x + glyph.width);
    const bottom = Math.max(made.y + made.height, glyph.y + glyph.height);
    made.x = Math.min(made.x, glyph.x);
    made.y = Math.min(made.y, glyph.y);
    made.width = right - made.x;
    made.height = bottom - made.y;
    of.set(glyph, made);
  });
  return { of, count: seen.size };
}

function runsOf(glyphs: readonly Glyph[], keyOf: (glyph: Glyph) => unknown): Glyph[][] {
  const runs: Glyph[][] = [];
  for (const glyph of glyphs) {
    const run = runs[runs.length - 1];
    if (run !== undefined && run[0].line === glyph.line && keyOf(run[0]) === keyOf(glyph)) run.push(glyph);
    else runs.push([glyph]);
  }
  return runs;
}

function boxOf(run: readonly Glyph[], text: string): Glyph {
  const x = Math.min(...run.map((glyph) => glyph.x));
  const right = Math.max(...run.map((glyph) => glyph.x + glyph.width));
  const { start, line, y, height } = run[0];
  const { end } = run[run.length - 1];
  return { text: text.slice(start, end), start, end, line, x, y, width: right - x, height };
}

function scaledAbout(pose: TextUnitPose, unit: Unit, box: Glyph): PlacedPose {
  const away = 1 - pose.scale;
  return {
    ...pose,
    dx: away * (unit.x + unit.width / 2 - (box.x + box.width / 2)),
    dy: pose.dy + away * (unit.y + unit.height / 2 - (box.y + box.height / 2)),
  };
}

function poseStyle(pose: PlacedPose, box?: Glyph): ViewStyle {
  return {
    opacity: pose.opacity,
    translate: [(box?.x ?? 0) + pose.dx, (box?.y ?? 0) + pose.dy],
    transform: pose.scale === 1 ? undefined : `scale(${pose.scale})`,
    filter: pose.blur > 0 ? `blur(${pose.blur}px)` : undefined,
  };
}

function placedAt(box: Glyph): ViewStyle {
  return { position: "absolute", left: 0, top: 0, width: box.width, height: box.height };
}

function strokeWith(context: CanvasRenderingContext2D, look: Look): void {
  if (look.outline === null) return;
  setCanvasFont(context, look.font);
  context.textBaseline = "alphabetic";
  context.lineJoin = "round";
  context.lineWidth = look.outline.width * 2;
  context.strokeStyle = look.outline.color;
}

function outlinePad(look: Look): number {
  return Math.ceil((look.outline?.width ?? 0) + look.font.fontSize * OUTLINE_PAD_EM);
}

function Outline(props: { look: Look; layout: TextLayout; glyphs: readonly Glyph[]; origin?: Glyph }) {
  const originX = () => props.origin?.x ?? 0;
  const originY = () => props.origin?.y ?? 0;
  const reach = (edge: (glyph: Glyph) => number): number => props.glyphs.reduce((most, glyph) => Math.max(most, edge(glyph)), 0);
  const pad = () => outlinePad(props.look);
  // why: layout.ascent is line 0's baseline from y = 0, while glyph.y starts at line 0's top (which can be negative under lineHeight).
  const firstLineY = () => props.layout.units[0]?.y ?? 0;
  return (
    <Canvas
      style={{
        position: "absolute",
        left: -pad(),
        top: -pad(),
        width: reach((glyph) => glyph.x + glyph.width - originX()) + 2 * pad(),
        height: reach((glyph) => glyph.y + glyph.height - originY()) + 2 * pad(),
      }}
      draw={(context: CanvasRenderingContext2D) => {
        strokeWith(context, props.look);
        const baseline = props.layout.ascent - firstLineY();
        for (const glyph of props.glyphs) context.strokeText(glyph.text, pad() + glyph.x - originX(), pad() + glyph.y - originY() + baseline);
      }}
    />
  );
}

function Run(props: { look: Look; text: string; firstLineY: number; color?: string }) {
  // why: Skia's CSS letter-spacing offsets the first glyph by half the spacing, and line 0 starts at firstLineY; box already includes both.
  const lead = () => -props.look.font.letterSpacing / 2;
  return (
    <View style={{ position: "absolute", left: 0, top: 0, translate: [lead(), -props.firstLineY], width: 100000 }}>
      <Text style={{ ...runStyle(props.look), ...(props.color === undefined ? {} : { color: props.color }) }}>{props.text}</Text>
    </View>
  );
}

function Block(props: { look: Look; layout: TextLayout | null; children: JSX.Element }) {
  const left = (): number => {
    const { font, style } = props.look;
    const room = style.width === undefined || props.layout === null ? 0 : style.width - props.layout.width;
    return font.align === "center" ? room / 2 : font.align === "right" ? room : 0;
  };
  return <View style={{ position: "absolute", left: 0, top: 0, translate: [left(), 0], width: props.layout?.width ?? 0, height: props.layout?.height ?? 0 }}>{props.children}</View>;
}

const meter = computed(() => new OffscreenCanvas(1, 1).getContext("2d"));

function measured(font: Font, text: string): number {
  const context = meter();
  setCanvasFont(context, font);
  return context.measureText(text).width;
}

function advancesOf(font: Font, pieces: readonly string[]): (number | undefined)[] {
  const context = meter();
  setCanvasFont(context, font);
  let before = 0;
  let shown = "";
  return pieces.map((piece) => {
    shown += piece;
    const upTo = context.measureText(shown).width;
    const advance = upTo - before;
    before = upTo;
    return advance > 0 ? advance + font.letterSpacing * [...piece].length : undefined;
  });
}

function spaceOf(font: Font): number {
  const space = measured(font, "n n") - measured(font, "nn");
  return space > 0 ? space : font.fontSize * LIVE_SPACE_EM;
}

function drawLiveOutline(context: CanvasRenderingContext2D, look: Look, text: string, x: number, y: number): void {
  strokeWith(context, look);
  const { color, width } = look.outline as TextOutline;
  if (!OPAQUE_COLOR.test(color)) {
    context.strokeText(text, x, y);
    return;
  }
  // why: AppKit's text stroke ignores lineJoin and draws miters, so the round outline is the text filled around a circle.
  context.fillStyle = color;
  const steps = Math.min(32, Math.max(12, Math.ceil(width * FULL_TURN)));
  for (let step = 0; step < steps; step++) {
    const angle = (step / steps) * FULL_TURN;
    context.fillText(text, x + Math.cos(angle) * width, y + Math.sin(angle) * width);
  }
}

function LiveOutline(props: { look: Look; text: string }) {
  const pad = () => outlinePad(props.look);
  return (
    <Canvas
      style={{ position: "absolute", left: -pad(), right: -pad(), top: -pad(), bottom: -pad() }}
      draw={(context: CanvasRenderingContext2D) => {
        const { fontSize, lineHeight } = props.look.font;
        drawLiveOutline(context, props.look, props.text, pad(), pad() + (lineHeight || fontSize * DEFAULT_LINE_HEIGHT) / 2 + fontSize * LIVE_BASELINE_EM);
      }}
    />
  );
}

function LiveFlow(props: { look: Look; lines: { style: () => ViewStyle; words: { style: () => ViewStyle; pieces: Piece[] }[] }[] }) {
  const justify = (): ViewStyle["justifyContent"] => (props.look.font.align === "center" ? "center" : props.look.font.align === "right" ? "flex-end" : "flex-start");
  const gap = () => spaceOf(props.look.font) + props.look.font.letterSpacing;
  const lineHeight = () => props.look.font.lineHeight || props.look.font.fontSize * DEFAULT_LINE_HEIGHT;
  return (
    <View style={{ width: props.look.style.width }}>
      {props.lines.map((line) => (
        <View style={{ flexDirection: "row", flexWrap: "wrap", justifyContent: justify(), columnGap: gap(), minHeight: lineHeight(), ...line.style() }}>
          {line.words.map((word) => (
            <View style={{ flexDirection: "row", ...word.style() }}>
              {word.pieces.map((piece) => (
                <View style={{ width: piece.advance, height: lineHeight(), ...piece.style() }}>
                  <If when={props.look.outline !== null}>{() => <LiveOutline look={props.look} text={piece.text} />}</If>
                  <View style={piece.advance === undefined ? {} : { width: piece.advance + props.look.font.fontSize }}>
                    <Text style={{ ...runStyle(props.look), color: piece.color?.() ?? props.look.font.color }}>{piece.text}</Text>
                  </View>
                </View>
              ))}
            </View>
          ))}
        </View>
      ))}
    </View>
  );
}

export function MotionText(props: MotionTextProps): JSX.Element {
  const info = FrameContext();
  const look = () => lookOf("MotionText", props.style, props.outline);
  const text = () => transformed(props.children, props.style?.textTransform);
  const edges = computed((): Edge[] => {
    const enter = motionOf("enter", props.enter);
    const leave = motionOf("leave", props.leave);
    return [...(enter === null ? [] : [{ edge: "in" as const, motion: enter }]), ...(leave === null ? [] : [{ edge: "out" as const, motion: leave }])];
  });
  const duration = () => props.durationInFrames ?? (info.end - info.start) * info.rate;
  const poseOf = ({ edge, motion }: Edge, index: number, count: number): TextUnitPose =>
    edgePose(motion, edge, index, count, info.frame(), duration(), look().font.fontSize, (easing, p) => easing(p));
  const moving = () => edges().length > 0;

  const live = (): JSX.Element => {
    const liveUnit = (unit: TextMotionUnit): TextMotionUnit => motionUnit(unit, text());
    const styleOf = (unit: TextMotionUnit, index: number, count: number) => (): ViewStyle => {
      const own = edges().filter((item) => liveUnit(item.motion.unit) === unit);
      return own.length === 0 ? {} : poseStyle({ ...own.reduce((sum, item) => combinePoses(sum, poseOf(item, index, count)), REST_POSE), dx: 0 });
    };
    const split = edges().some((item) => liveUnit(item.motion.unit) === "character") || look().font.letterSpacing !== 0;
    const lines = text().split("\n");
    const counts = { character: textUnits(text(), "character").length, word: textUnits(text(), "word").length, line: textUnits(text(), "line").length };
    const next = { character: 0, word: 0, line: 0 };
    return (
      <LiveFlow
        look={look()}
        lines={lines.map((line) => ({
          style: line.trim() === "" ? NO_STYLE : styleOf("line", next.line++, counts.line),
          words: textUnits(line, "word").map((word) => {
            const parts = split ? textUnits(word, "character") : [word];
            const advances = advancesOf(look().font, parts);
            return {
              style: styleOf("word", next.word++, counts.word),
              pieces: parts.map((piece, index) => ({ text: piece, advance: advances[index], style: split ? styleOf("character", next.character++, counts.character) : NO_STYLE })),
            };
          }),
        }))}
      />
    );
  };

  const layout = computed(() => layoutOf(look(), text()));
  const glyphs = computed(() => glyphsOf(layout() ?? NO_TEXT, text()));
  const pieces = computed(() => {
    if (!moving()) return [];
    const placed = edges().map((edge) => ({ edge, units: unitsOf(glyphs(), text(), edge.motion.unit) }));
    const finest = placed.reduce((best, item) => (FINENESS[item.edge.motion.unit] < FINENESS[best.edge.motion.unit] ? item : best));
    return runsOf(glyphs(), (glyph) => finest.units.of.get(glyph)).map((run) => {
      const box = boxOf(run, text());
      const pose = (): PlacedPose =>
        placed.reduce<PlacedPose>(
          (sum, { edge, units }) => {
            const unit = units.of.get(run[0]) as Unit;
            const own = scaledAbout(poseOf(edge, unit.index, units.count), unit, box);
            return { ...combinePoses({ ...sum, dy: sum.dy * own.scale }, own), dx: sum.dx * own.scale + own.dx };
          },
          { ...REST_POSE, dx: 0 },
        );
      let lastPose: PlacedPose | undefined;
      let lastStyle: ViewStyle | undefined;
      const base = placedAt(box);
      const style = (): ViewStyle => {
        const current = pose();
        if (
          lastStyle !== undefined &&
          lastPose !== undefined &&
          lastPose.opacity === current.opacity &&
          lastPose.dx === current.dx &&
          lastPose.dy === current.dy &&
          lastPose.scale === current.scale &&
          lastPose.blur === current.blur
        ) {
          return lastStyle;
        }
        lastPose = current;
        lastStyle = { ...base, ...poseStyle(current, box) };
        return lastStyle;
      };
      return { run, box, style };
    });
  });

  if (isLive()) return <View style={{ filter: shadowFilter(look()) }}>{() => (moving() || look().outline !== null ? live() : <Text style={flowStyle(look())}>{text()}</Text>)}</View>;
  return (
    <View nativeID={ONE_TEXT} style={{ width: look().style.width, height: moving() ? layout()?.height : undefined, filter: shadowFilter(look()) }}>
      <Block look={look()} layout={layout()}>
        <If when={look().outline !== null && !moving()}>{() => <Outline look={look()} layout={layout() ?? NO_TEXT} glyphs={glyphs()} />}</If>
        {(look().outline === null ? [] : pieces()).map(({ run, box, style }) => (
          <View style={style()}>
            <Outline look={look()} layout={layout() ?? NO_TEXT} glyphs={run} origin={box} />
          </View>
        ))}
        {pieces().map(({ box, style }) => (
          <View style={style()}>
            <Run look={look()} text={box.text} firstLineY={layout()?.units[0]?.y ?? 0} />
          </View>
        ))}
      </Block>
      <If when={!moving()}>{() => <Text style={flowStyle(look())}>{text()}</Text>}</If>
    </View>
  );
}

function segmentsOf(cue: Cue, transform: MotionTextStyle["textTransform"]): Segment[] {
  const shownAt = (offset: number): number => transformed(cue.text.slice(0, offset), transform).length;
  const shown = transformed(cue.text, transform);
  const segments: Segment[] = [];
  const push = (from: number, to: number, span: CueSpan | null): void => {
    const [start, end] = [shownAt(from), shownAt(to)];
    if (end > start) segments.push({ text: shown.slice(start, end), start, end, span });
  };
  let at = 0;
  for (const span of cueSpans(cue)) {
    push(at, span.start, null);
    push(span.start, span.end, span);
    at = span.end;
  }
  push(at, cue.text.length, null);
  return segments;
}

function CueLine(props: { cue: Cue; mode: CueStyle; activeColor: string; look: Look }) {
  const frame = FrameContext().frame;
  const look = () => props.look;
  const text = () => transformed(props.cue.text, look().style.textTransform);
  const segments = computed(() => segmentsOf(props.cue, look().style.textTransform));
  const lit = (segment: Segment): boolean => segment.span !== null && wordLit(segment.span, props.mode, frame());
  const popped = (segment: Segment): boolean => props.mode === "pop" && lit(segment);
  const scaleOf = (segment: Segment): string => `scale(${segment.span === null ? 1 : wordScale(segment.span, props.mode, frame())})`;
  const colorOf = (segment: Segment): string | undefined => (lit(segment) ? props.activeColor : look().font.color);

  const live = (): JSX.Element => {
    const words = [...text().matchAll(/\S+|\n/g)];
    const lines: (typeof words)[] = [[]];
    for (const word of words) {
      if (word[0] === "\n") lines.push([]);
      else lines[lines.length - 1].push(word);
    }
    return (
      <LiveFlow
        look={look()}
        lines={lines.map((line) => ({
          style: NO_STYLE,
          words: line.map((word) => ({
            style: NO_STYLE,
            pieces: segments().flatMap((segment) => {
              const shown = text().slice(Math.max(segment.start, word.index), Math.min(segment.end, word.index + word[0].length));
              return segment.start >= word.index + word[0].length || shown === "" ? [] : [{ text: shown, advance: advancesOf(look().font, [shown])[0], style: () => ({ transform: scaleOf(segment) }), color: () => colorOf(segment) }];
            }),
          })),
        }))}
      />
    );
  };
  const spans = (hidePopped: boolean): JSX.Element => (
    <Text style={flowStyle(look())}>
      {segments().map((segment) => (
        <Text style={{ color: hidePopped && popped(segment) ? "transparent" : colorOf(segment) }}>{segment.text}</Text>
      ))}
    </Text>
  );
  if (isLive()) return <View>{() => (props.mode === "pop" || look().outline !== null ? live() : spans(false))}</View>;

  const layout = computed(() => layoutOf(look(), text()));
  const glyphs = computed(() => glyphsOf(layout() ?? NO_TEXT, text()));
  const within = (segment: Segment): Glyph[] => glyphs().filter((glyph) => glyph.start >= segment.start && glyph.start < segment.end);
  const still = () => segments().flatMap((segment) => (popped(segment) ? [] : within(segment)));
  return (
    <View nativeID={ONE_TEXT} style={{ width: look().style.width }}>
      <Block look={look()} layout={layout()}>
        <If when={look().outline !== null}>{() => <Outline look={look()} layout={layout() ?? NO_TEXT} glyphs={still()} />}</If>
      </Block>
      {spans(true)}
      <Block look={look()} layout={layout()}>
        <Each of={segments().filter(popped)} key={(segment) => segment.start}>
          {(segment) => () =>
            runsOf(within(segment()), () => null).map((run) => {
              const box = boxOf(run, text());
              return (
                <View style={{ ...placedAt(box), translate: [box.x, box.y], transform: scaleOf(segment()) }}>
                  <If when={look().outline !== null}>{() => <Outline look={look()} layout={layout() ?? NO_TEXT} glyphs={run} origin={box} />}</If>
                  <Run look={look()} text={box.text} firstLineY={layout()?.units[0]?.y ?? 0} color={props.activeColor} />
                </View>
              );
            })
          }
        </Each>
      </Block>
    </View>
  );
}

export function CueText(props: CueTextProps): JSX.Element {
  const frame = FrameContext().frame;
  const mode = () => props.mode ?? "plain";
  if (!CUE_STYLES.includes(mode())) fail("CueText", `mode must be one of ${CUE_STYLES.join(", ")}, not "${mode()}"`);
  const look = () => lookOf("CueText", props.style, props.outline);
  const active = () => cueAt(props.cues, frame());
  return (
    <View style={{ width: look().style.width, filter: shadowFilter(look()) }}>
      <Each of={active() < 0 ? [] : [active()]} key={(index) => index}>
        {(index) => <CueLine cue={props.cues[index()]} mode={mode()} activeColor={props.activeColor ?? "#ffd54a"} look={look()} />}
      </Each>
    </View>
  );
}
