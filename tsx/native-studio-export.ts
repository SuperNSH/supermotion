import {
  BASE_KEYFRAME_PROPS,
  baseColor,
  baseValue,
  BLUR_SIGMA,
  castsAsAWhole,
  COLOR_PROPS,
  CORNER_KEYFRAME_PROPS,
  cornerOf,
  CSS_BLUR_RADIUS_PER_SIGMA,
  DEFAULT_FILTERS,
  EMPTY_DOCUMENT,
  isCentre,
  isCornerProp,
  KEYFRAME_PROPS,
  keyframeRange,
  MAX_SIZE,
  ownShadow,
  parseBezier,
  solidFill,
  type ColorProp,
  type FilterName,
  type KeyframeProp,
  type StudioBoxStyle,
  type StudioCaption,
  type StudioEasing,
  type StudioGradient,
  type StudioLayer,
  type StudioMask,
  type StudioMedia,
  type StudioShadow,
  type StudioShape,
  type StudioTextMotion,
  type StudioTextStyle,
  type StudioTransition,
} from "./native-studio-model";
import { ancestorsOf, isSilent, transitionSpan } from "./native-studio-eval";
import type { StudioState } from "./native-studio-reducer";

const LINE_WIDTH = 4;
const LINE_COLOR = "#ffffff";
const TSX_INDENT = "    ";
const MASK_REACH = 1.5;
const INVERTED_MASK_MARGIN = 256;

function num(value: number): string {
  const single = Math.fround(value);
  if (single === 0) return "0";
  for (let precision = 1; precision <= 9; precision += 1) {
    const text = single.toPrecision(precision);
    if (Math.fround(Number(text)) === single) return positional(text);
  }
  return positional(single.toPrecision(9));
}

// why: Rust prints every sidecar number as an f32 in positional notation, and Copy TSX is that export.
function positional(text: string): string {
  const at = text.indexOf("e");
  if (at < 0) return text;
  const sign = text.startsWith("-") ? "-" : "";
  const [base, exponent] = text.slice(sign.length).split("e");
  const [whole, fraction = ""] = base.split(".");
  const digits = whole + fraction;
  const point = whole.length + Number(exponent);
  if (point <= 0) return `${sign}0.${"0".repeat(-point)}${digits}`;
  if (point >= digits.length) return `${sign}${digits}${"0".repeat(point - digits.length)}`;
  return `${sign}${digits.slice(0, point)}.${digits.slice(point)}`;
}

type Value = { constant: number | null; code: string };
type Color = { css: string; attribute: string };
type Shown = {
  value: (prop: KeyframeProp) => Value;
  color: (prop: ColorProp) => Color | null;
  gradient: StudioGradient | null;
};

function fixed(value: number): Value {
  return { constant: value, code: num(value) };
}

function half(value: Value): Value {
  return value.constant === null ? { constant: null, code: `${value.code} / 2` } : fixed(value.constant / 2);
}

function smaller(...values: Value[]): Value {
  const constants = values.flatMap((value) => (value.constant === null ? [] : [value.constant]));
  return constants.length === values.length ? fixed(Math.min(...constants)) : { constant: null, code: `Math.min(${[...new Set(values.map((value) => value.code))].join(", ")})` };
}

function animated(layer: StudioLayer, prop: KeyframeProp): boolean {
  return (layer.keyframes[prop]?.length ?? 0) > 0;
}

function animatedColor(layer: StudioLayer, prop: ColorProp): boolean {
  return (layer.colorKeyframes[prop]?.length ?? 0) > 0;
}

function fixedColor(color: string): Color {
  return { css: `"${color}"`, attribute: `"${color}"` };
}

function clamp01(expression: string): string {
  return `Math.max(0, Math.min(1, ${expression}))`;
}

function slide(offset: string, extent: number, progress: string): string {
  return offset === "0" ? `(1 - ${progress}) * ${num(extent)}` : `${offset} + (1 - ${progress}) * (${num(extent)} - ${offset})`;
}

function slideBack(offset: string, extent: string, progress: string): string {
  return offset === "0" ? `-(1 - ${progress}) * ${extent}` : `${offset} - (1 - ${progress}) * (${offset} + ${extent})`;
}

function literal(expression: string): string {
  return Number.isFinite(Number(expression)) ? expression : `\${${expression}}`;
}

function shapeTag(shape: StudioShape): string {
  return shape === "rect" ? "Rect" : shape === "ellipse" ? "Ellipse" : shape === "triangle" ? "Triangle" : shape === "star" ? "Star" : shape === "line" ? "Line" : "Arrow";
}

function borderOf(layer: StudioLayer, shown: Shown): { color: Color; width: Value } | null {
  const color = shown.color("stroke");
  const width = shown.value("strokeWidth");
  return color === null || width.constant === 0 ? null : { color, width };
}

function strokeLine(layer: StudioLayer, shown: Shown): { color: Color; width: Value } {
  const border = borderOf(layer, shown);
  const color = shown.color("stroke") ?? shown.color("fill") ?? fixedColor(LINE_COLOR);
  if (border === null) return { color, width: fixed(LINE_WIDTH) };
  return { color, width: border.width.constant === null ? { constant: null, code: `${border.width.code} || ${LINE_WIDTH}` } : border.width };
}

export function gradientCss(gradient: StudioGradient): string {
  const stops = gradient.stops.map((stop) => `${stop.color} ${num(Math.fround(stop.at) * 100)}%`).join(", ");
  return `linear-gradient(${num(gradient.angle)}deg, ${stops})`;
}

function effectiveRadius(shown: Shown): Value {
  return smaller(shown.value("radius"), half(shown.value("width")), half(shown.value("height")));
}

function hasRadius(layer: StudioLayer): boolean {
  return (layer.box?.radius ?? null) !== null || animated(layer, "radius");
}

function shadowCss(shadow: StudioShadow): string {
  return `${shadow.inset ? "inset " : ""}${num(shadow.x)}px ${num(shadow.y)}px ${num(shadow.blur)}px ${shadow.color}`;
}

function boxShadow(shadows: readonly StudioShadow[]): string[] {
  return shadows.length === 0 ? [] : [`boxShadow: "${shadows.map(shadowCss).join(", ")}"`];
}

function percentages(x: Value, y: Value): string {
  const percent = (value: Value): string => (value.constant === null ? `\${${value.code} * 100}%` : `${num(value.constant * 100)}%`);
  const both = `${percent(x)} ${percent(y)}`;
  const quote = both.includes("${") ? "`" : '"';
  return quote + both + quote;
}

const CORNER_STYLES = ["borderTopLeftRadius", "borderTopRightRadius", "borderBottomRightRadius", "borderBottomLeftRadius"];

function radiusProps(layer: StudioLayer, shown: Shown, border: Value): string[] {
  if (!hasRadius(layer)) return [];
  const inside = (radius: Value): string => {
    if (border.constant === 0) return radius.code;
    return radius.constant !== null && border.constant !== null ? num(Math.max(radius.constant - border.constant, 0)) : `Math.max(${radius.code} - ${border.code}, 0)`;
  };
  const apart = (layer.box?.corners ?? null) !== null || CORNER_KEYFRAME_PROPS.some((prop) => animated(layer, prop));
  return apart ? CORNER_KEYFRAME_PROPS.map((prop, index) => `${CORNER_STYLES[index]}: ${inside(shown.value(prop))}`) : [`borderRadius: ${inside(effectiveRadius(shown))}`];
}

function componentNames(layers: readonly StudioLayer[]): string[] {
  const names: string[] = [];
  for (const layer of layers) {
    const stem = layer.name.replace(/[^a-zA-Z0-9]/gu, "_").replace(/_+$/, "") || "Unnamed";
    let name = `Layer_${stem}`;
    for (let suffix = 2; names.includes(name); suffix += 1) name = `Layer_${stem}_${suffix}`;
    names.push(name);
  }
  return names;
}

function textProps(layer: StudioLayer, shown: Shown, wrap: boolean): string[] {
  const text = layer.text as StudioTextStyle;
  const props: string[] = [];
  const size = shown.value("fontSize");
  const spacing = shown.value("letterSpacing");
  // why: the painter lays a text out at its max width inside the layer's own box and transforms that box.
  if (wrap) props.push(`width: ${(text.maxWidth === null ? shown.value("width") : smaller(shown.value("width"), fixed(text.maxWidth))).code}`);
  props.push(`fontSize: ${size.code}`, `fontFamily: ${JSON.stringify(text.fontFamily)}`, `fontWeight: ${text.fontWeight}`);
  if (text.fontStyle !== "normal") props.push(`fontStyle: "${text.fontStyle}"`);
  if (text.textTransform !== "none") props.push(`textTransform: "${text.textTransform}"`);
  if (text.textDecoration !== "none") props.push(`textDecorationLine: "${text.textDecoration}"`);
  if (spacing.constant !== 0) props.push(`letterSpacing: ${spacing.code}`);
  // why: nsh reads a numeric lineHeight as points (nsh-core's line_height_numbers_are_points); f32 operands, as Rust multiplies them.
  props.push(`lineHeight: ${size.constant === null ? `${size.code} * ${num(text.lineHeight)}` : num(Math.fround(size.constant) * Math.fround(text.lineHeight))}`);
  props.push(`textAlign: "${text.align}"`);
  props.push(`color: ${(shown.color("color") as Color).css}`);
  const shadow = ownShadow(layer);
  if (shadow !== null) props.push(`textShadow: "${shadowCss(shadow)}"`);
  return props;
}

function outlineProp(layer: StudioLayer, shown: Shown): string {
  if (layer.box === null) {
    const outline = borderOf(layer, shown);
    return outline === null ? "" : ` outline={{ color: ${outline.color.css}, width: ${outline.width.code} }}`;
  }
  const { stroke, strokeWidth } = layer.text as StudioTextStyle;
  return stroke === null || strokeWidth === 0 ? "" : ` outline={{ color: "${stroke}", width: ${num(strokeWidth)} }}`;
}

function motionProp(name: "enter" | "leave", motion: StudioTextMotion | null | undefined): string {
  if (motion === null || motion === undefined) return "";
  return ` ${name}={{ kind: "${motion.kind}", unit: "${motion.unit}", duration: ${motion.duration}, stagger: ${motion.stagger}, easing: ${easingCode(motion.easing)} }}`;
}

function textJsx(layer: StudioLayer, shown: Shown, imports: Set<string>): string {
  const text = layer.text as StudioTextStyle;
  const outline = outlineProp(layer, shown);
  const motion = layer.textAnimation;
  const moves = motionProp("enter", motion?.in) + motionProp("leave", motion?.out);
  if (outline === "" && moves === "") {
    return `<Text style={{ ${textProps(layer, shown, layer.kind === "text" && text.maxWidth !== null).join(", ")} }}>{${JSON.stringify(text.text)}}</Text>`;
  }
  imports.add("MotionText");
  const length = motion?.out ? ` durationInFrames={${layer.duration}}` : "";
  return `<MotionText style={{ ${textProps(layer, shown, layer.kind === "text").join(", ")} }}${outline}${moves}${length}>{${JSON.stringify(text.text)}}</MotionText>`;
}

function captionJsx(layer: StudioLayer, shown: Shown, imports: Set<string>): string {
  imports.add("CueText");
  const { cues, style, activeColor } = layer.caption as StudioCaption;
  const timed = (item: { from: number; to: number; text: string }): string => `from: ${num(item.from)}, to: ${num(item.to)}, text: ${JSON.stringify(item.text)}`;
  const list = cues.map((cue) => `{ ${timed(cue)}${cue.words === undefined ? "" : `, words: [${cue.words.map((word) => `{ ${timed(word)} }`).join(", ")}]`} }`);
  return `<CueText cues={[${list.join(", ")}]} mode="${style}" activeColor="${activeColor}" style={{ ${textProps(layer, shown, true).join(", ")} }}${outlineProp(layer, shown)} />`;
}

function shapeJsx(layer: StudioLayer, shown: Shown, imports: Set<string>): string {
  const shape = layer.shape ?? "rect";
  imports.add(shapeTag(shape));
  const strokeShape = shape === "line" || shape === "arrow";
  const line = strokeShape ? strokeLine(layer, shown) : borderOf(layer, shown);
  const fill = strokeShape ? fixedColor("none") : (shown.color("fill") ?? fixedColor("none"));
  const width = shown.value("width");
  const height = shown.value("height");
  const halfW = half(width).code;
  const halfH = half(height).code;
  let props: string[];
  switch (shape) {
    case "ellipse":
      props = [`cx={${halfW}} cy={${halfH}} radiusX={${halfW}} radiusY={${halfH}}`];
      break;
    case "star": {
      const outer = half(smaller(width, height));
      const inner = outer.constant === null ? `(${outer.code}) * ${num(layer.starInner)}` : num(Math.fround(outer.constant) * Math.fround(layer.starInner));
      props = [`cx={${halfW}} cy={${halfH}} outerRadius={${outer.code}} innerRadius={${inner}}`, `points={${layer.starPoints}}`];
      break;
    }
    case "line":
    case "arrow":
      props = [`from={[0, ${halfH}]} to={[${width.code}, ${halfH}]}`];
      break;
    default:
      props = [`x={0} y={0} width={${width.code}} height={${height.code}}`];
  }
  if (shape === "arrow") props.push(`headLength={${num(layer.headLength)}} headAngle={${num(layer.headAngle)}}`);
  props.unshift(`fill=${fill.attribute}`);
  if (line !== null) props.push(`stroke=${line.color.attribute}`, `strokeWidth={${line.width.code}}`);
  else props.push('stroke="none"');
  if (strokeShape) props.push('cap="round"');
  if (shape === "arrow") props.push('join="round"');
  const shadow = ownShadow(layer);
  if (shadow !== null) props.push(`style={{ filter: "drop-shadow(${shadowCss(shadow)})" }}`);
  return `<${shapeTag(shape)} ${props.join(" ")} />`;
}

function pictureRadius(layer: StudioLayer, shown: Shown): string[] {
  return radiusProps(layer, shown, borderOf(layer, shown)?.width ?? fixed(0));
}

function framedJsx(layer: StudioLayer, shown: Shown, picture: (framing: string[]) => string): string[] {
  const [x, y, zoom] = [shown.value("framingX"), shown.value("framingY"), shown.value("framingZoom")];
  const at = percentages(x, y);
  const position = x.constant === 0.5 && y.constant === 0.5 ? [] : [`objectPosition: ${at}`];
  const whole = ['width: "100%"', 'height: "100%"', 'overflow: "hidden"', ...pictureRadius(layer, shown)];
  const shadow = boxShadow(layer.shadows.filter((item) => item.inset));
  const over = ['position: "absolute", left: 0, top: 0, right: 0, bottom: 0', ...pictureRadius(layer, shown), ...shadow];
  const drawn =
    zoom.constant === 1
      ? picture([...pictureRadius(layer, shown), ...position])
      : `<View style={{ ${whole.join(", ")} }}>${picture([...position, `transform: \`scale(${literal(zoom.code)})\``, `transformOrigin: ${at}`])}</View>`;
  return [drawn, ...(shadow.length === 0 ? [] : [`<View style={{ ${over.join(", ")} }} />`])];
}

function imageJsx(layer: StudioLayer, framing: string[]): string {
  const style = ["width: \"100%\"", "height: \"100%\"", `objectFit: "${layer.fit}"`, ...framing];
  return `<Img src=${JSON.stringify(`asset:/${layer.src ?? ""}`)} style={{ ${style.join(", ")} }} />`;
}

function fadeCode(frames: string, fade: number): string {
  return ` * (${frames} < ${fade} ? 0.5 - 0.5 * Math.cos((Math.PI * ${frames.includes(" ") ? `(${frames})` : frames}) / ${fade}) : 1)`;
}

function soundProps(layer: StudioLayer, silent: boolean, consts: string[], imports: Set<string>): string[] {
  const media = layer.media as StudioMedia;
  const props: string[] = [];
  if (media.trim !== 0) props.push(`trimStart={${num(media.trim)}}`);
  if (media.rate !== 1) props.push(`playbackRate={${num(media.rate)}}`);
  if (media.loop) props.push("loop");
  if (media.reverse) {
    if (!media.loop) {
      imports.add("useVideoConfig");
      props.push(`trimEnd={${media.trim === 0 ? "" : `${num(media.trim)} + `}${num(layer.duration * media.rate)} / useVideoConfig().fps}`);
    }
    props.push("reverse");
  }
  if (silent || isSilent(media)) {
    props.push(layer.kind === "video" ? "muted" : "volume={0}");
    return props;
  }
  const level = animated(layer, "volume") ? "volumeAt(f)" : num(media.volume);
  if (media.fadeIn > 0 || media.fadeOut > 0) {
    const fades = (media.fadeIn > 0 ? fadeCode("f", media.fadeIn) : "") + (media.fadeOut > 0 ? fadeCode(`${layer.duration - 1} - f`, media.fadeOut) : "");
    consts.push(`  const volume = (f: number) => ${level}${fades};\n`);
    props.push("volume={volume}");
  } else if (animated(layer, "volume")) props.push("volume={volumeAt}");
  else if (media.volume !== 1) props.push(`volume={${level}}`);
  if (media.pan !== 0) props.push(`pan={${num(media.pan)}}`);
  for (const name of ["lowpass", "highpass"] as const) {
    const cutoff = media[name];
    if (cutoff !== null) props.push(`${name}={${num(cutoff)}}`);
  }
  return props;
}

function mediaSource(layer: StudioLayer): string {
  return JSON.stringify(`asset:/${layer.src ?? ""}`);
}

function videoJsx(layer: StudioLayer, framing: string[], silent: boolean, consts: string[], imports: Set<string>): string {
  imports.add("Video");
  const props = [`src=${mediaSource(layer)}`, ...soundProps(layer, silent, consts, imports), `resizeMode="${layer.fit}"`];
  if (layer.media?.toneMapping === "none") props.push('toneMapping="none"');
  if (framing.length > 0) props.push(`style={{ ${framing.join(", ")} }}`);
  return `<Video ${props.join(" ")} />`;
}

type TsxClip =
  | { kind: "wipe"; expression: string }
  | { kind: "iris"; name: string; progress: string }
  | { kind: "mask"; left: Value; top: Value; width: Value; height: Value; matte: string };
type Offset = { constant: number; terms: [plus: boolean, term: string][] };

const offset = (constant: number, ...terms: [plus: boolean, term: string][]): Offset => ({ constant, terms });
const sum = (a: Offset, b: Offset): Offset => ({ constant: a.constant + b.constant, terms: [...a.terms, ...b.terms] });

function placed(origin: Offset): string {
  let out = origin.constant === 0 && origin.terms.length > 0 ? "" : num(origin.constant);
  origin.terms.forEach(([plus, term], index) => {
    out += index > 0 || origin.constant !== 0 ? (plus ? " + " : " - ") : plus ? "" : "-";
    out += term;
  });
  return out;
}

function offsetOf(value: Value): Offset {
  return value.constant === null ? offset(0, [true, value.code]) : offset(value.constant);
}

function negated(origin: Offset): Offset {
  return { constant: origin.constant === 0 ? 0 : -origin.constant, terms: origin.terms.map(([plus, term]) => [!plus, term]) };
}

function alignProp(layer: StudioLayer): string[] {
  if (layer.kind === "shape" || layer.kind === "group") return [];
  const align = layer.kind === "text" || layer.kind === "caption" ? (layer.text as StudioTextStyle).verticalAlign : "middle";
  return [`justifyContent: "${align === "top" ? "flex-start" : align === "bottom" ? "flex-end" : "center"}"`];
}

function boxProps(layer: StudioLayer, shown: Shown): string[] {
  const props: string[] = [];
  const styled = layer.box as StudioBoxStyle | null;
  const labelled = layer.kind === "badge" && layer.text !== null && layer.text.text !== "";
  if (styled !== null) {
    const line = borderOf(layer, shown);
    const border = line === null ? [] : [`borderWidth: ${line.width.code}`, `borderColor: ${line.color.css}`];
    const radius = radiusProps(layer, shown, fixed(0));
    if ((layer.kind === "shape" && layer.shape === "rect") || labelled) {
      const fill = shown.color("fill");
      if (fill !== null) props.push(`backgroundColor: ${fill.css}`);
      else if (shown.gradient !== null) props.push(`backgroundImage: "${gradientCss(shown.gradient)}"`);
      props.push(...radius, ...border, ...boxShadow(layer.shadows));
      if (layer.backdropBlur > 0) props.push(`backdropFilter: "blur(${num(layer.backdropBlur * CSS_BLUR_RADIUS_PER_SIGMA)}px)"`);
    }
    if (labelled) {
      props.push(`padding: ${num(layer.padding ?? 0)}`);
      if (layer.text?.maxWidth != null) props.push(`maxWidth: ${num(layer.text.maxWidth)}`);
    }
    if (layer.kind === "image" || layer.kind === "video") {
      props.push('overflow: "hidden"', ...radius, ...border, ...boxShadow(layer.shadows.filter((shadow) => !shadow.inset)));
    }
  }
  return [...props, ...alignProp(layer)];
}

function viewJsx(indent: string, props: string[], children: string[] | null): string {
  let out = `<View\n${indent}  style={{\n`;
  for (const prop of props) out += `${indent}    ${prop},\n`;
  out += `${indent}  }}\n${indent}`;
  if (children === null) return `${out}/>`;
  out += ">\n";
  for (const child of children) out += `${indent}  ${child}\n`;
  return `${out}${indent}</View>`;
}

function filterParts(layer: StudioLayer, shown: Shown): string[] {
  const parts: string[] = [];
  if (castsAsAWhole(layer)) parts.push(...layer.shadows.map((shadow) => `drop-shadow(${shadowCss(shadow)})`));
  const filters = layer.filters ?? DEFAULT_FILTERS;
  const valueOf = (name: FilterName): Value => (name === "grayscale" || name === "sepia" || name === "invert" ? fixed(filters[name]) : shown.value(name));
  for (const name of layer.filterOrder) {
    const value = valueOf(name);
    if (value.constant === DEFAULT_FILTERS[name]) continue;
    parts.push(name === "hue" ? `hue-rotate(${literal(value.code)}deg)` : `${name}(${literal(value.code)})`);
  }
  return parts;
}

function maskSpan(name: string, start: number, extent: number, size: Value, mask: StudioMask, consts: string[]): { from: Value; length: Value; at: string; extent: Value } {
  const spread = mask.feather * MASK_REACH;
  if (size.constant !== null) {
    const from = mask.invert ? -INVERTED_MASK_MARGIN : Math.floor(size.constant * start - spread);
    const to = mask.invert ? Math.ceil(size.constant) + INVERTED_MASK_MARGIN : Math.ceil(size.constant * (start + extent) + spread);
    return { from: fixed(from), length: fixed(to - from), at: num(size.constant * start - from), extent: fixed(size.constant * extent) };
  }
  const from = mask.invert ? `-${INVERTED_MASK_MARGIN}` : `Math.floor(${size.code} * ${num(start)} - ${num(spread)})`;
  const to = mask.invert ? `Math.ceil(${size.code}) + ${INVERTED_MASK_MARGIN}` : `Math.ceil(${size.code} * ${num(start + extent)} + ${num(spread)})`;
  consts.push(`  const mask${name}From = () => ${from};\n`, `  const mask${name}Length = () => ${to} - mask${name}From();\n`);
  return {
    from: { constant: null, code: `mask${name}From()` },
    length: { constant: null, code: `mask${name}Length()` },
    at: `${size.code} * ${num(start)} - mask${name}From()`,
    extent: { constant: null, code: `${size.code} * ${num(extent)}` },
  };
}

function maskClip(mask: StudioMask, shown: Shown, consts: string[], imports: Set<string>): TsxClip {
  const x = maskSpan("X", mask.x, mask.width, shown.value("width"), mask, consts);
  const y = maskSpan("Y", mask.y, mask.height, shown.value("height"), mask, consts);
  const blur = mask.feather > 0 ? `filter: "blur(${num((mask.feather / 2) * CSS_BLUR_RADIUS_PER_SIGMA)}px)"` : null;
  imports.add("Layer");
  const placed = `position: "absolute", left: ${x.at}, top: ${y.at}, width: ${x.extent.code}, height: ${y.extent.code}`;
  let element: string;
  if (mask.shape === "ellipse") {
    imports.add("Ellipse");
    const [halfW, halfH] = [half(x.extent).code, half(y.extent).code];
    element = `<View style={{ ${[placed, ...(blur === null ? [] : [blur])].join(", ")} }}><Ellipse cx={${halfW}} cy={${halfH}} radiusX={${halfW}} radiusY={${halfH}} fill="#ffffff" stroke="none" /></View>`;
  } else {
    const radius = mask.radius > 0 ? [`borderRadius: ${smaller(fixed(mask.radius), half(x.extent), half(y.extent)).code}`] : [];
    element = `<View style={{ ${[placed, 'backgroundColor: "#ffffff"', ...radius, ...(blur === null ? [] : [blur])].join(", ")} }} />`;
  }
  return { kind: "mask", left: x.from, top: y.from, width: x.length, height: y.length, matte: `{ element: ${element}${mask.invert ? ", invert: true" : ""} }` };
}

function layerJsx(indent: string, frame: string[], clips: TsxClip[], content: string[], children: string[], size: { width: Value; height: Value }): string {
  let out = `${indent}<View\n${indent}  style={{\n`;
  for (const prop of clips.length === 0 ? [...frame, ...content] : frame) out += `${indent}    ${prop},\n`;
  out += `${indent}  }}\n${indent}`;
  if (children.length === 0 && clips.length === 0) return `${out}/>\n`;
  out += ">\n";
  let origin = [offset(0), offset(0)];
  let level = indent;
  const closing: string[] = [];
  for (const clip of clips) {
    const inner = `${level}  `;
    if (clip.kind === "wipe") {
      out += `${inner}<View style={{ position: "absolute", left: ${placed(origin[0])}, top: ${placed(origin[1])}, width: ${size.width.code}, height: ${size.height.code}, clipPath: ${clip.expression} }}>\n`;
      origin = [offset(0), offset(0)];
    } else if (clip.kind === "iris") {
      const call = `${clip.name}()`;
      const back = offset(0, [false, call]);
      const left = sum(sum(origin[0], offsetOf(half(size.width))), back);
      const top = sum(sum(origin[1], offsetOf(half(size.height))), back);
      out += `${inner}<View style={{ position: "absolute", left: ${placed(left)}, top: ${placed(top)}, borderRadius: ${call}, width: ${call} * 2, height: ${call} * 2, overflow: ${clip.progress} < 1 ? "hidden" : "visible" }}>\n`;
      origin = [sum(negated(offsetOf(half(size.width))), offset(0, [true, call])), sum(negated(offsetOf(half(size.height))), offset(0, [true, call]))];
    } else {
      const left = sum(origin[0], offsetOf(clip.left));
      const top = sum(origin[1], offsetOf(clip.top));
      out += `${inner}<Layer style={{ position: "absolute", left: ${placed(left)}, top: ${placed(top)}, width: ${clip.width.code}, height: ${clip.height.code} }} matte={${clip.matte}}>\n`;
      origin = [negated(offsetOf(clip.left)), negated(offsetOf(clip.top))];
    }
    closing.push(clip.kind === "mask" ? "</Layer>" : "</View>");
    level = `${inner}  `;
  }
  const inner = `${level}  `;
  if (clips.length === 0) {
    for (const child of children) out += `${reindented(child, inner)}\n`;
  } else {
    const style = ['position: "absolute"', `left: ${placed(origin[0])}`, `top: ${placed(origin[1])}`, `width: ${size.width.code}`, `height: ${size.height.code}`, ...content];
    out += `${inner}<View\n${inner}  style={{\n`;
    for (const prop of style) out += `${inner}    ${prop},\n`;
    out += `${inner}  }}\n`;
    if (children.length === 0) out += `${inner}/>\n`;
    else {
      out += `${inner}>\n`;
      for (const child of children) out += `${reindented(child, `${inner}  `)}\n`;
      out += `${inner}</View>\n`;
    }
    for (const tag of closing.reverse()) {
      level = level.slice(2);
      out += `${level}${tag}\n`;
    }
  }
  return `${out}${indent}</View>\n`;
}

function reindented(child: string, indent: string): string {
  return child.split("\n").map((line) => indent + line).join("\n");
}

// why: only the painter measures a badge, so the copied TSX grows its plate by layout inside the frame view and clips with the stage's formula from the stored halves.
function badgeJsx(layer: StudioLayer, shown: Shown, indent: string, frame: string[], innerClip: string | null, mask: TsxClip | null, filter: string[], imports: Set<string>): string {
  const inner = `${indent}  `;
  const deep = innerClip === null ? inner : `${inner}  `;
  const plateIndent = mask === null ? deep : `${deep}    `;
  const least = [`minWidth: ${shown.value("width").code}`, `minHeight: ${shown.value("height").code}`];
  const plate = viewJsx(plateIndent, [...least, ...boxProps(layer, shown)], [textJsx(layer, shown, imports)]);
  const cover = 'position: "absolute", left: 0, top: 0, width: "100%", height: "100%"';
  const outer = mask === null ? frame : [...frame, ...least];
  let body = plate;
  if (mask !== null && mask.kind === "mask") {
    const at = `left: ${placed(negated(offsetOf(mask.left)))}, top: ${placed(negated(offsetOf(mask.top)))}`;
    body = `<Layer style={{ position: "absolute", left: ${mask.left.code}, top: ${mask.top.code}, width: ${mask.width.code}, height: ${mask.height.code} }} matte={${mask.matte}}>\n${deep}  <View style={{ ${['position: "absolute"', at, ...filter].join(", ")} }}>\n${plateIndent}${plate}\n${deep}  </View>\n${deep}</Layer>`;
  }
  const innerStyle = mask === null ? `clipPath: ${innerClip}` : `${cover}, clipPath: ${innerClip}`;
  const child = innerClip === null ? body : `<View style={{ ${innerStyle} }}>\n${deep}${body}\n${inner}</View>`;
  return `${indent}${viewJsx(indent, outer, [child])}\n`;
}

function easingCode(easing: StudioEasing): string {
  const points = parseBezier(easing);
  return points === null ? `EASE.${easing}` : `Easing.bezier(${points.join(", ")})`;
}

function overshoots(easing: StudioEasing): boolean {
  return easing === "spring" || easing === "elasticOut" || parseBezier(easing) !== null;
}

function keyframeList(frames: readonly { frame: number; value: number | string; easing: StudioEasing }[]): string {
  const items = frames.map(({ frame, value, easing }) => `{ at: ${frame}, value: ${typeof value === "number" ? num(value) : JSON.stringify(value)}${easing === "linear" ? "" : `, easing: ${easingCode(easing)}`} }`);
  return `keyframes([${items.join(", ")}])`;
}

function readerOf(layer: StudioLayer, silent: boolean, consts: string[], imports: Set<string>): { shown: Shown; needsFrame: boolean } {
  let needsFrame = false;
  const codes = new Map<string, string>();
  for (const prop of KEYFRAME_PROPS) {
    const frames = layer.keyframes[prop];
    if (frames === undefined || frames.length === 0 || (prop === "volume" && silent)) continue;
    imports.add("keyframes");
    imports.add("Easing");
    let read = keyframeList(frames);
    if (!(BASE_KEYFRAME_PROPS as readonly string[]).includes(prop) && frames.some((keyframe) => overshoots(keyframe.easing))) {
      imports.add("held");
      const [min, max] = keyframeRange(layer.kind, prop);
      read = `held(${read}, ${num(min)}, ${max >= MAX_SIZE ? "Infinity" : num(max)})`;
    }
    consts.push(`  const ${prop}At = ${read};\n`);
    codes.set(prop, `${prop}At(frame())`);
    if (prop !== "volume") needsFrame = true;
  }
  for (const prop of COLOR_PROPS) {
    const frames = layer.colorKeyframes[prop];
    if (frames === undefined || frames.length === 0) continue;
    imports.add("keyframes");
    imports.add("Easing");
    consts.push(`  const ${prop}At = ${keyframeList(frames)};\n`);
    codes.set(prop, `${prop}At(frame())`);
    needsFrame = true;
  }
  if (needsFrame) imports.add("useCurrentFrame");
  const fill = layer.box?.fill ?? null;
  const valueOf = (prop: KeyframeProp): Value => {
    const code = codes.get(prop);
    if (code !== undefined) return { constant: null, code };
    if (isCornerProp(prop) && layer.box?.corners?.[cornerOf(prop)] === undefined) return valueOf("radius");
    return fixed(baseValue(layer, prop));
  };
  return {
    needsFrame,
    shown: {
      value: valueOf,
      color: (prop) => {
        const code = codes.get(prop);
        if (code !== undefined) return { css: code, attribute: `{${code}}` };
        const color = prop === "fill" ? solidFill(fill) : baseColor(layer, prop);
        return color === null ? null : fixedColor(color);
      },
      gradient: fill === null || typeof fill === "string" ? null : fill,
    },
  };
}

function audioComponent(layer: StudioLayer, name: string, silent: boolean, imports: Set<string>): string {
  imports.add("Audio");
  const consts: string[] = [];
  readerOf(layer, silent || (layer.media as StudioMedia).muted, consts, imports);
  const props = [`src=${mediaSource(layer)}`, ...soundProps(layer, silent, consts, imports)];
  return `function ${name}() {\n${consts.join("")}  return (\n${TSX_INDENT}<Audio ${props.join(" ")} />\n  );\n}\n\n`;
}

function layerComponent(layer: StudioLayer, name: string, width: number, height: number, imports: Set<string>, silent: boolean, nested: string[]): string {
  if (layer.kind === "audio") return audioComponent(layer, name, silent, imports);
  const badge = layer.kind === "badge";
  const consts: string[] = [];
  const reader = readerOf(layer, silent || (layer.media !== null && isSilent(layer.media)), consts, imports);
  const { shown } = reader;
  let { needsFrame } = reader;
  const size = { width: shown.value("width"), height: shown.value("height") };
  const progress = (transition: StudioTransition, out: boolean): string => {
    const { start, length: window } = transitionSpan(transition, layer.duration, out);
    const label = out ? "leave" : "enter";
    needsFrame = true;
    for (const item of ["interpolate", "Easing", "useCurrentFrame"]) imports.add(item);
    const eased = `{ easing: ${easingCode(transition.easing)}, extrapolateLeft: "clamp", extrapolateRight: "clamp" }`;
    consts.push(`  const ${label} = () => ${out ? "1 - " : ""}interpolate(frame(), [${start}, ${start + window}], [0, 1], ${eased});\n`);
    return `${label}()`;
  };
  let left = shown.value("x").code;
  let top = shown.value("y").code;
  const scale = shown.value("scale").code;
  const scaleX = shown.value("scaleX").code;
  const scaleY = shown.value("scaleY").code;
  const rotation = shown.value("rotation").code;
  const opacity = shown.value("opacity").code;
  const factors: string[] = [];
  const scales: string[] = [];
  const blurs: string[] = [];
  const clips: TsxClip[] = [];
  let clipIn: string | null = null;
  let clipOut: string | null = null;
  const clip = (out: boolean, text: string): void => {
    if (out) clipOut = text;
    else clipIn = text;
  };
  for (const [transition, out] of [[layer.transitionIn, false], [layer.transitionOut, true]] as const) {
    if (transition === null) continue;
    const p = progress(transition, out);
    switch (transition.kind) {
      case "fade":
        factors.push(p);
        break;
      case "slideUp":
        top = slide(top, height, p);
        factors.push(clamp01(`2 * ${p}`));
        break;
      case "slideDown":
        top = slideBack(top, size.height.code, p);
        factors.push(clamp01(`2 * ${p}`));
        break;
      case "slideLeft":
        left = slide(left, width, p);
        factors.push(clamp01(`2 * ${p}`));
        break;
      case "slideRight":
        left = slideBack(left, size.width.code, p);
        factors.push(clamp01(`2 * ${p}`));
        break;
      case "scalePop": {
        const pop = `pop${out ? "Leave" : "Enter"}`;
        consts.push(`  const ${pop} = () => 1 + 2.70158 * Math.pow(${p} - 1, 3) + 1.70158 * Math.pow(${p} - 1, 2);\n`);
        scales.push(`${pop}()`);
        factors.push(clamp01(`2.5 * ${p}`));
        break;
      }
      case "blur":
        blurs.push(`(1 - ${p}) * ${num(BLUR_SIGMA * CSS_BLUR_RADIUS_PER_SIGMA)}`);
        factors.push(clamp01(`1.5 * ${p}`));
        break;
      case "wipe": {
        const wipe = `${p} < 1 ? \`inset(0 \${(1 - ${p}) * 100}% 0 0)\` : "none"`;
        if (badge) clip(out, wipe);
        else clips.push({ kind: "wipe", expression: wipe });
        break;
      }
      case "circleIris": {
        const iris = `iris${out ? "Leave" : "Enter"}`;
        const halfW = half(size.width).code;
        const halfH = half(size.height).code;
        consts.push(`  const ${iris} = () => ${p} * Math.hypot(${halfW}, ${halfH});\n`);
        if (!badge) {
          clips.push({ kind: "iris", name: iris, progress: p });
          break;
        }
        const smaller = halfW === halfH ? halfW : `Math.min(${halfW}, ${halfH})`;
        consts.push(`  const ${iris}Round = () => { const r = ${iris}(); const m = ${smaller}; return Math.max(0, r <= m ? r : (m * (Math.hypot(${halfW}, ${halfH}) - r)) / (Math.hypot(${halfW}, ${halfH}) - m)); };\n`);
        const inset = (half: string): string => `${half} - Math.min(${half}, ${iris}())`;
        clip(out, `${p} < 1 ? \`inset(\${${inset(halfH)}}px \${${inset(halfW)}}px \${${inset(halfH)}}px \${${inset(halfW)}}px round \${${iris}Round()}px)\` : "none"`);
        break;
      }
    }
  }
  const box = badge ? [] : [`width: ${size.width.code}`, `height: ${size.height.code}`];
  const style = ["position: \"absolute\"", ...(layer.visible ? [] : ["display: \"none\""]), `left: ${left}`, `top: ${top}`, ...box];
  const opacityParts: string[] = [];
  if (opacity !== "1" || factors.length === 0) opacityParts.push(opacity);
  opacityParts.push(...factors);
  if (opacityParts.some((part) => part !== "1")) style.push(`opacity: ${opacityParts.join(" * ")}`);
  const rotate = rotation !== "0" ? [`rotate(${literal(rotation)}deg)`] : [];
  const scaleFactor = scales.length === 0 ? "" : ` * ${scales.join(" * ")}`;
  const scaled = scale !== "1" || scales.length > 0 ? [`scale(${literal(`${scale}${scaleFactor}`)})`] : [];
  const stretched = scaleX !== "1" || scaleY !== "1" ? [`scale(${literal(scaleX)}, ${literal(scaleY)})`] : [];
  const transform = [...rotate, ...scaled, ...stretched];
  if (transform.length > 0) {
    style.push(`transform: \`${transform.join(" ")}\``);
    if (!isCentre(layer.anchor)) style.push(`transformOrigin: ${percentages(fixed(layer.anchor.x), fixed(layer.anchor.y))}`);
  }
  const blur = shown.value("blur");
  const blurTerms = [...(blur.constant === 0 ? [] : [blur.constant === null ? blur.code : num(blur.constant * CSS_BLUR_RADIUS_PER_SIGMA)]), ...blurs];
  const filters = filterParts(layer, shown);
  if (blurTerms.length > 0) {
    filters.push(blurTerms.every((term) => !term.includes("(")) ? `blur(${blurTerms.join(" + ")}px)` : `blur(\${${blurTerms.join(" + ")}}px)`);
  }
  const quote = filters.some((part) => part.includes("${")) ? "`" : '"';
  const filter = filters.length === 0 ? [] : [`filter: ${quote}${filters.join(" ")}${quote}`];
  const mask = layer.mask === null ? null : maskClip(layer.mask, shown, consts, imports);
  const inward = mask !== null || (clips.length > 0 && castsAsAWhole(layer));
  if (!inward) style.push(...filter);
  if (layer.blend !== "normal") style.push(`mixBlendMode: "${layer.blend}"`);
  let jsx: string;
  if (badge) {
    const outer = clipIn ?? clipOut;
    if (outer !== null) style.push(`clipPath: ${outer}`);
    jsx = badgeJsx(layer, shown, TSX_INDENT, style, clipIn !== null ? clipOut : null, mask, filter, imports);
  } else {
    const wrappers = mask === null ? clips : [...clips, mask];
    const content = [...(inward ? filter : []), ...boxProps(layer, shown)];
    jsx = layerJsx(TSX_INDENT, style, wrappers, content, contentOf(layer, shown, silent, nested, consts, imports), size);
  }
  let out = `function ${name}() {\n`;
  if (needsFrame) out += "  const frame = useCurrentFrame();\n";
  out += consts.join("");
  out += `  return (\n${jsx}  );\n}\n\n`;
  return out;
}

function contentOf(layer: StudioLayer, shown: Shown, silent: boolean, nested: string[], consts: string[], imports: Set<string>): string[] {
  switch (layer.kind) {
    case "shape":
      return layer.shape === "rect" ? [] : [shapeJsx(layer, shown, imports)];
    case "image":
      return framedJsx(layer, shown, (framing) => imageJsx(layer, framing));
    case "video":
      return framedJsx(layer, shown, (framing) => videoJsx(layer, framing, silent, consts, imports));
    case "caption":
      return [captionJsx(layer, shown, imports)];
    case "group":
      return nested;
    default:
      return [textJsx(layer, shown, imports)];
  }
}

function sequenceJsx(layer: StudioLayer, name: string): string {
  return `<Sequence from={${layer.from}} durationInFrames={${layer.duration}} name={${JSON.stringify(layer.name)}}>\n  <${name} />\n</Sequence>`;
}

const EXTRA_EASINGS = {
  hold: "(t: number) => (t < 1 ? 0 : 1)",
  bounceOut: "Easing.bounce",
  elasticOut: "(t: number) => (t <= 0 ? 0 : t >= 1 ? 1 : Math.pow(2, -10 * t) * Math.sin(((10 * t - 0.75) * 2 * Math.PI) / 3) + 1)",
};
const HELD = "const held = (at: (frame: number) => number, min: number, max: number) => (frame: number) => Math.min(max, Math.max(min, at(frame)));\n";

export const EMPTY_OVERLAY_TSX = "export function StudioOverlay() {\n  return null;\n}\n";

export function exportStudioTsx(state: Pick<StudioState, "comps" | "documents" | "activeCompId">, compName?: string): string {
  const comp = state.comps.find((item) => item.id === (compName ?? state.activeCompId)) ?? null;
  const doc = comp === null ? EMPTY_DOCUMENT : (state.documents[comp.id] ?? EMPTY_DOCUMENT);
  const layers = doc.layers;
  if (layers.length === 0) return EMPTY_OVERLAY_TSX;
  const width = comp?.width ?? 0;
  const height = comp?.height ?? 0;
  const imports = new Set<string>();
  const names = new Map(componentNames(layers).map((name, index) => [layers[index].id, name]));
  const nameOf = (layer: StudioLayer): string => names.get(layer.id) ?? "";
  const sequencesOf = (parent: string | null): string[] => layers.filter((layer) => layer.parent === parent).map((layer) => sequenceJsx(layer, nameOf(layer)));
  const usesImage = layers.some((layer) => layer.kind === "image");
  let body = "";
  for (const layer of layers) {
    const silent = !layer.visible || ancestorsOf(layers, layer).some((group) => !group.visible);
    body += layerComponent(layer, nameOf(layer), width, height, imports, silent, layer.kind === "group" ? sequencesOf(layer.id) : []);
  }
  const usesHeld = imports.delete("held");
  const native = ["Text", "View"].filter((tag) => body.includes(`<${tag}`));
  const motion = ["AbsoluteFill", "Sequence", ...(usesImage ? ["Img"] : []), ...[...imports].sort()];
  let out = native.length === 0 ? "" : `import { ${native.join(", ")} } from "nsh";\n`;
  out += `import { ${motion.join(", ")} } from "supermotion";\n`;
  if (imports.has("Easing")) {
    out += "\nconst EASE = {\n  linear: Easing.linear,\n  easeIn: Easing.in(Easing.cubic),\n  easeOut: Easing.out(Easing.cubic),\n  easeInOut: Easing.inOut(Easing.cubic),\n  spring: (t: number) => 1 - Math.exp(-6 * t) * Math.cos(2.5 * Math.PI * t),\n";
    for (const [name, code] of Object.entries(EXTRA_EASINGS)) if (body.includes(`EASE.${name}`)) out += `  ${name}: ${code},\n`;
    out += "};\n";
  }
  if (usesHeld) out += `\n${HELD}`;
  out += "\n";
  out += body;
  out += "export function StudioOverlay() {\n  return (\n    <AbsoluteFill>\n";
  for (const sequence of sequencesOf(null)) out += `${reindented(sequence, "      ")}\n`;
  out += "    </AbsoluteFill>\n  );\n}\n";
  return out;
}
