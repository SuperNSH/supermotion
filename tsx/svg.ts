import {
  parsePath,
  pathBounds,
  pathLength,
  reversePath,
  transformPath,
  type AffineMatrix,
  type PathBounds,
  type PathData,
} from "./path";
import { determinant, IDENTITY, keepsCircles, mapped, multiply } from "./affine";
import { fadedColor } from "./color-parse";
import { declaredOn, readStyleSheet, SvgUnsupported, type StyleSheet } from "./svg-css";
import { bisector, verticesOf, type Vertex } from "./svg-vertices";
import { readXml, type XmlNode } from "./svg-xml";

export type LineCap = "butt" | "round" | "square";

export type LineJoin = "miter" | "round" | "bevel";

export type FillRule = "nonzero" | "evenodd";

export type SvgStop = { readonly offset: number; readonly color: string; readonly opacity: number };

export type SvgGradient = {
  readonly kind: "linear" | "radial";
  readonly from: { readonly x: number; readonly y: number; readonly r: number };
  readonly to: { readonly x: number; readonly y: number; readonly r: number };
  readonly matrix: AffineMatrix;
  readonly stops: readonly SvgStop[];
  readonly spread: "pad" | "reflect" | "repeat";
};

export type SvgClip = { readonly data: PathData; readonly rule: FillRule };

export type SvgShape = {
  readonly data: PathData;
  readonly fill: string;
  readonly fillGradient?: SvgGradient;
  readonly fillOpacity: number;
  readonly fillRule: FillRule;
  readonly stroke: string;
  readonly strokeGradient?: SvgGradient;
  readonly strokeOpacity: number;
  readonly strokeWidth: number;
  readonly cap: LineCap;
  readonly join: LineJoin;
  readonly miterLimit: number;
  readonly dash: readonly number[];
  readonly dashOffset: number;
  readonly clips: readonly SvgClip[];
  readonly markers?: readonly SvgMarker[];
};

export type SvgMarker = { readonly at: number; readonly shapes: readonly SvgShape[] };

export type SvgViewBox = { readonly x: number; readonly y: number; readonly width: number; readonly height: number };

export type SvgPaths = { readonly viewBox: SvgViewBox; readonly shapes: readonly SvgShape[] };

export type SvgScan =
  | { readonly paths: SvgPaths; readonly animated: boolean; readonly plain: boolean }
  | { readonly unsupported: string };

type Viewport = { readonly width: number; readonly height: number };

type Style = {
  readonly fill: string;
  readonly fillOpacity: number;
  readonly fillRule: FillRule;
  readonly clipRule: FillRule;
  readonly stroke: string;
  readonly strokeOpacity: number;
  readonly strokeWidth: number;
  readonly cap: LineCap;
  readonly join: LineJoin;
  readonly miterLimit: number;
  readonly dash: readonly number[];
  readonly dashOffset: number;
  readonly color: string;
  readonly visible: boolean;
  readonly opacity: number;
  readonly matrix: AffineMatrix;
  readonly clips: readonly SvgClip[];
  readonly variables: ReadonlyMap<string, string>;
  readonly viewport: Viewport;
  readonly markerStart: string;
  readonly markerMid: string;
  readonly markerEnd: string;
  readonly context?: { readonly fill: string; readonly stroke: string };
};

type Drawn = { readonly node: XmlNode; readonly local: PathData; readonly style: Style };

type Document = {
  readonly ids: ReadonlyMap<string, XmlNode>;
  readonly sheet: StyleSheet;
  readonly view: SvgViewBox;
  readonly using: XmlNode[];
  plain: boolean;
};

type Read = (name: string) => string | undefined;

const CACHE_LIMIT = 256;
const MAX_NESTED_USES = 32;
const LENGTH = /^\s*([+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)\s*([a-zA-Z]*|%)\s*$/;
const UNIT_POINTS: Readonly<Record<string, number>> = {
  "": 1,
  px: 1,
  pt: 4 / 3,
  pc: 16,
  in: 96,
  cm: 96 / 2.54,
  mm: 96 / 25.4,
  q: 96 / 101.6,
};
const TRANSFORM_ITEM = /([A-Za-z]+)\s*\(([^()]*)\)/g;
const CSS_ANGLE = /^([+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?)(deg|rad|grad|turn)?$/i;
const ANGLE_DEGREES: Readonly<Record<string, number>> = { deg: 1, rad: 180 / Math.PI, grad: 0.9, turn: 360 };
const REFERENCE = /^url\(\s*["']?#([^"')]+)["']?\s*\)\s*(.*)$/;
const VARIABLE = /var\(\s*(--[\w-]+)\s*(?:,((?:[^()]|\([^()]*\))*))?\)/;
const KEYFRAMES = /@(?:-webkit-)?keyframes/;
const XML_COMMENT = /<!--[^]*?-->/g;
const ANIMATION_ELEMENTS = new Set(["animate", "animateTransform", "animateMotion", "animateColor", "set", "discard"]);
const OLD_INERT_ELEMENTS = new Set(["defs", "title", "desc", "metadata"]);
const INERT_ELEMENTS = new Set([
  ...OLD_INERT_ELEMENTS,
  ...ANIMATION_ELEMENTS,
  "style",
  "script",
  "view",
  "linearGradient",
  "radialGradient",
  "clipPath",
  "symbol",
  "mask",
  "pattern",
  "filter",
  "marker",
]);
const NEWER_PROPERTIES = [
  "opacity",
  "fill-opacity",
  "stroke-opacity",
  "fill-rule",
  "clip-rule",
  "clip-path",
  "mask",
  "filter",
  "display",
  "visibility",
  "stroke-miterlimit",
  "stroke-dasharray",
  "stroke-dashoffset",
];
const REFUSED_PROPERTIES: readonly (readonly [string, readonly string[]])[] = [
  ["mask", ["none"]],
  ["mask-image", ["none"]],
  ["filter", ["none"]],
  ["mix-blend-mode", ["normal"]],
  ["vector-effect", ["none"]],
  ["paint-order", ["normal", "fill", "fill stroke", "fill stroke markers"]],
];
const LINE_CAPS: readonly LineCap[] = ["butt", "round", "square"];
const LINE_JOINS: readonly LineJoin[] = ["miter", "round", "bevel"];
const FILL_RULES: readonly FillRule[] = ["nonzero", "evenodd"];
const SPREADS: readonly SvgGradient["spread"][] = ["pad", "reflect", "repeat"];
const ALIGNMENTS: Readonly<Record<string, number>> = { Min: 0, Mid: 0.5, Max: 1 };

const scanCache = new Map<string, SvgScan>();

export function svgPaths(source: string): SvgPaths {
  const scan = scanSvg(source);
  if ("unsupported" in scan) throw new Error(scan.unsupported);
  return scan.paths;
}

export function scanSvg(source: string): SvgScan {
  if (typeof source !== "string") throw new Error(`svgPaths: source must be an SVG string, got ${String(source)}`);
  const hit = scanCache.get(source);
  if (hit !== undefined) return hit;
  let scan: SvgScan;
  try {
    const root = readXml(source);
    const animated = hasAnimation(root) || KEYFRAMES.test(source.replace(XML_COMMENT, ""));
    scan = { ...readSvg(root), animated };
  } catch (error) {
    if (!(error instanceof SvgUnsupported)) throw error;
    scan = { unsupported: error.message };
  }
  if (scanCache.size >= CACHE_LIMIT) scanCache.clear();
  scanCache.set(source, scan);
  return scan;
}

function hasAnimation(node: XmlNode): boolean {
  return ANIMATION_ELEMENTS.has(node.name) || node.children.some(hasAnimation);
}

function readSvg(root: XmlNode): { paths: SvgPaths; plain: boolean } {
  if (root.name !== "svg") throw new SvgUnsupported(`svgPaths: the root element <${root.name}> is not supported; use <svg>`);
  const ids = new Map<string, XmlNode>();
  const sheets: string[] = [];
  const index = (node: XmlNode): void => {
    const id = node.attributes.get("id");
    if (id !== undefined && !ids.has(id)) ids.set(id, node);
    if (node.name === "style") sheets.push(node.text);
    node.children.forEach(index);
  };
  index(root);
  const view = viewBoxOf(root);
  const doc: Document = { ids, sheet: readStyleSheet(sheets.join("\n")), view, using: [], plain: true };
  if (root.attributes.has("transform") || sheets.length > 0) doc.plain = false;
  const drawn: Drawn[] = [];
  const rootStyle = styleOf(doc, root, initialStyle(view), { x: view.x + view.width / 2, y: view.y + view.height / 2 });
  if (rootStyle !== null) for (const child of root.children) visit(doc, child, rootStyle, drawn);
  const shapes = drawn.flatMap((item) => shapeOf(doc, item));
  return { paths: { viewBox: view, shapes }, plain: doc.plain };
}

function initialStyle(viewport: Viewport): Style {
  return {
    fill: "#000000",
    fillOpacity: 1,
    fillRule: "nonzero",
    clipRule: "nonzero",
    stroke: "none",
    strokeOpacity: 1,
    strokeWidth: 1,
    cap: "butt",
    join: "miter",
    miterLimit: 4,
    dash: [],
    dashOffset: 0,
    color: "#000000",
    visible: true,
    opacity: 1,
    matrix: IDENTITY,
    clips: [],
    variables: new Map(),
    viewport,
    markerStart: "none",
    markerMid: "none",
    markerEnd: "none",
  };
}

function viewBoxOf(root: XmlNode): SvgViewBox {
  const declared = declaredViewBox(root);
  if (declared !== null) return declared;
  const width = root.attributes.get("width");
  const height = root.attributes.get("height");
  if (width === undefined || height === undefined) {
    throw new SvgUnsupported("svgPaths: an <svg> without a viewBox needs both width and height");
  }
  return { x: 0, y: 0, width: numberIn(width, "width", root), height: numberIn(height, "height", root) };
}

function declaredViewBox(node: XmlNode): SvgViewBox | null {
  const raw = node.attributes.get("viewBox");
  if (raw === undefined) return null;
  const values = numbersOf(raw, "viewBox");
  if (values.length !== 4 || !(values[2] > 0) || !(values[3] > 0)) {
    throw new Error(`svgPaths: viewBox "${raw}" needs four numbers with a positive width and height`);
  }
  return { x: values[0], y: values[1], width: values[2], height: values[3] };
}

function visit(doc: Document, node: XmlNode, parent: Style, out: Drawn[]): void {
  if (INERT_ELEMENTS.has(node.name) || node.name.includes(":")) {
    if (!OLD_INERT_ELEMENTS.has(node.name)) doc.plain = false;
    return;
  }
  const style = styleOf(doc, node, parent);
  if (style === null) return;
  switch (node.name) {
    case "g":
      for (const child of node.children) visit(doc, child, style, out);
      return;
    case "a":
      doc.plain = false;
      for (const child of node.children) visit(doc, child, style, out);
      return;
    case "switch": {
      doc.plain = false;
      const chosen = node.children.find(
        (child) => !child.attributes.has("requiredExtensions") && !child.attributes.has("systemLanguage"),
      );
      if (chosen !== undefined) visit(doc, chosen, style, out);
      return;
    }
    case "svg":
      doc.plain = false;
      visitViewport(doc, node, node, style, out);
      return;
    case "use":
      doc.plain = false;
      visitUse(doc, node, style, out);
      return;
  }
  const local = geometryOf(doc, node, style.viewport);
  if (local !== null && style.visible) out.push({ node, local, style });
}

function visitUse(doc: Document, node: XmlNode, style: Style, out: Drawn[]): void {
  const href = (node.attributes.get("href") ?? node.attributes.get("xlink:href"))?.trim();
  if (href === undefined || href === "") return;
  if (!href.startsWith("#")) throw new SvgUnsupported(`svgPaths: <use href="${href}"> of another file is not supported`);
  const target = doc.ids.get(href.slice(1));
  if (target === undefined) return;
  if (doc.using.includes(target) || doc.using.length >= MAX_NESTED_USES) {
    throw new Error(`svgPaths: <use href="${href}"> draws itself`);
  }
  const x = lengthOf(node, "x", style.viewport.width) ?? 0;
  const y = lengthOf(node, "y", style.viewport.height) ?? 0;
  const moved: Style = { ...style, matrix: multiply(style.matrix, [1, 0, 0, 1, x, y]) };
  doc.using.push(target);
  if (target.name === "symbol" || target.name === "svg") {
    const inner = styleOf(doc, target, moved);
    if (inner !== null) visitViewport(doc, target, node, inner, out);
  } else {
    visit(doc, target, moved, out);
  }
  doc.using.pop();
}

function visitViewport(doc: Document, node: XmlNode, sized: XmlNode, style: Style, out: Drawn[]): void {
  const own = (name: "width" | "height"): number =>
    lengthOf(sized, name, style.viewport[name]) ?? lengthOf(node, name, style.viewport[name]) ?? style.viewport[name];
  const width = own("width");
  const height = own("height");
  if (!(width > 0) || !(height > 0)) return;
  const x = node.name === "svg" ? (lengthOf(node, "x", style.viewport.width) ?? 0) : 0;
  const y = node.name === "svg" ? (lengthOf(node, "y", style.viewport.height) ?? 0) : 0;
  const placed = multiply(style.matrix, [1, 0, 0, 1, x, y]);
  const view = declaredViewBox(node);
  const overflow = declaredOn(node, doc.sheet).get("overflow") ?? node.attributes.get("overflow");
  const clips =
    overflow === "visible" || overflow === "auto"
      ? style.clips
      : [...style.clips, { data: transformPath(rectPath(0, 0, width, height), placed), rule: "nonzero" as const }];
  const inner: Style = {
    ...style,
    clips,
    matrix: view === null ? placed : multiply(placed, fitMatrix(node, view, width, height)),
    viewport: view ?? { width, height },
  };
  for (const child of node.children) visit(doc, child, inner, out);
}

function fitMatrix(node: XmlNode, view: SvgViewBox, width: number, height: number): AffineMatrix {
  const raw = (node.attributes.get("preserveAspectRatio") ?? "xMidYMid").trim();
  const scaleX = width / view.width;
  const scaleY = height / view.height;
  if (raw === "none") return [scaleX, 0, 0, scaleY, -view.x * scaleX, -view.y * scaleY];
  const match = /^x(Min|Mid|Max)Y(Min|Mid|Max)(?:\s+(meet|slice))?$/.exec(raw);
  if (match === null) throw new Error(`svgPaths: preserveAspectRatio "${raw}" on <${node.name}> is not a known alignment`);
  const scale = match[3] === "slice" ? Math.max(scaleX, scaleY) : Math.min(scaleX, scaleY);
  return [
    scale,
    0,
    0,
    scale,
    (width - view.width * scale) * ALIGNMENTS[match[1]] - view.x * scale,
    (height - view.height * scale) * ALIGNMENTS[match[2]] - view.y * scale,
  ];
}

function styleOf(doc: Document, node: XmlNode, parent: Style, center?: { x: number; y: number }): Style | null {
  const declared = declaredOn(node, doc.sheet);
  if ([...declared.keys()].some((name) => name === "transform" || NEWER_PROPERTIES.includes(name))) doc.plain = false;
  if (NEWER_PROPERTIES.some((name) => node.attributes.has(name))) doc.plain = false;
  const custom = [...declared].filter(([name]) => name.startsWith("--"));
  const variables = custom.length === 0 ? parent.variables : new Map([...parent.variables, ...custom]);
  const read: Read = (name) => {
    const raw = declared.get(name) ?? node.attributes.get(name);
    if (raw === undefined) return undefined;
    const value = substituted(doc, raw, variables, node).trim();
    return value === "" ? undefined : value;
  };
  for (const [name, harmless] of REFUSED_PROPERTIES) {
    const value = read(name);
    if (value !== undefined && !harmless.includes(value.toLowerCase())) {
      throw new SvgUnsupported(`svgPaths: \`${name}\` on <${node.name}> is not supported`);
    }
  }
  if (read("display") === "none") return null;
  const inherited: Read = (name) => {
    const value = read(name);
    return value === "inherit" || value === "unset" ? undefined : value;
  };
  const colorValue = inherited("color");
  const color = colorValue === undefined || colorValue === "currentColor" ? parent.color : colorValue;
  const diagonal = Math.hypot(parent.viewport.width, parent.viewport.height) / Math.SQRT2;
  const length = (name: string, fallback: number): number => {
    const raw = inherited(name);
    if (raw === undefined) return fallback;
    noteUnit(doc, raw);
    return lengthIn(raw, name, node, diagonal);
  };
  const visibility = inherited("visibility");
  const matrix = multiply(parent.matrix, transformOf(doc, node, declared, read, parent.viewport, center));
  const everyMarker = inherited("marker");
  const marker = (name: string, above: string): string => {
    const value = inherited(name) ?? everyMarker;
    if (value === undefined) return above;
    if (value !== "none") doc.plain = false;
    return value;
  };
  const style: Style = {
    fill: paintOf(inherited("fill"), parent.fill, color, parent.context),
    fillOpacity: alphaOf("fill-opacity", inherited("fill-opacity"), parent.fillOpacity, node),
    fillRule: keywordOf("fill-rule", inherited("fill-rule"), FILL_RULES, parent.fillRule, node),
    clipRule: keywordOf("clip-rule", inherited("clip-rule"), FILL_RULES, parent.clipRule, node),
    stroke: paintOf(inherited("stroke"), parent.stroke, color, parent.context),
    strokeOpacity: alphaOf("stroke-opacity", inherited("stroke-opacity"), parent.strokeOpacity, node),
    strokeWidth: length("stroke-width", parent.strokeWidth),
    cap: keywordOf("stroke-linecap", inherited("stroke-linecap"), LINE_CAPS, parent.cap, node),
    join: keywordOf("stroke-linejoin", inherited("stroke-linejoin"), LINE_JOINS, parent.join, node),
    miterLimit: Math.max(1, length("stroke-miterlimit", parent.miterLimit)),
    dash: dashOf(inherited("stroke-dasharray"), parent.dash, node, diagonal),
    dashOffset: length("stroke-dashoffset", parent.dashOffset),
    color,
    visible: visibility === undefined ? parent.visible : visibility === "visible",
    opacity: parent.opacity * alphaOf("opacity", read("opacity"), 1, node),
    matrix,
    clips: parent.clips,
    variables,
    viewport: parent.viewport,
    markerStart: marker("marker-start", parent.markerStart),
    markerMid: marker("marker-mid", parent.markerMid),
    markerEnd: marker("marker-end", parent.markerEnd),
    context: parent.context,
  };
  const clip = read("clip-path");
  if (clip === undefined || clip === "none") return style;
  return { ...style, clips: [...parent.clips, ...clipsOf(doc, node, clip, style)] };
}

function substituted(doc: Document, raw: string, variables: ReadonlyMap<string, string>, node: XmlNode): string {
  let value = raw;
  for (let round = 0; value.includes("var("); round++) {
    doc.plain = false;
    const match = VARIABLE.exec(value);
    if (match === null || round > variables.size + 8) {
      throw new SvgUnsupported(`svgPaths: ${raw} on <${node.name}> is not supported`);
    }
    const found = variables.get(match[1]) ?? match[2];
    if (found === undefined) return "";
    value = value.slice(0, match.index) + found.trim() + value.slice(match.index + match[0].length);
  }
  return value;
}

function keywordOf<T extends string>(
  name: string,
  value: string | undefined,
  allowed: readonly T[],
  inherited: T,
  node: XmlNode,
): T {
  if (value === undefined) return inherited;
  const match = allowed.find((option) => option === value);
  if (match === undefined) throw new Error(`svgPaths: ${name} on <${node.name}> must be one of ${allowed.join(", ")}, got ${value}`);
  return match;
}

function alphaOf(name: string, value: string | undefined, inherited: number, node: XmlNode): number {
  if (value === undefined || value === "inherit") return inherited;
  const alpha = lengthIn(value, name, node, 1);
  return Math.min(1, Math.max(0, alpha));
}

function paintOf(value: string | undefined, inherited: string, color: string, context?: Style["context"]): string {
  if (value === "context-fill") return context?.fill ?? inherited;
  if (value === "context-stroke") return context?.stroke ?? inherited;
  if (value === undefined) return inherited;
  return value === "currentColor" || value === "currentcolor" ? color : value;
}

function dashOf(value: string | undefined, inherited: readonly number[], node: XmlNode, diagonal: number): readonly number[] {
  if (value === undefined) return inherited;
  if (value === "none") return [];
  const dash = value.split(/[\s,]+/).map((word) => lengthIn(word, "stroke-dasharray", node, diagonal));
  if (dash.some((length) => length < 0)) throw new Error(`svgPaths: stroke-dasharray "${value}" on <${node.name}> has a negative length`);
  return dash.every((length) => length === 0) ? [] : dash;
}

function transformOf(
  doc: Document,
  node: XmlNode,
  declared: ReadonlyMap<string, string>,
  read: Read,
  viewport: Viewport,
  center: { x: number; y: number } | undefined,
): AffineMatrix {
  const css = declared.has("transform") ? read("transform") : undefined;
  const raw = css ?? node.attributes.get("transform");
  if (raw === undefined || raw.trim() === "none" || raw.trim() === "") return IDENTITY;
  const matrix = matrixOf(raw, css !== undefined);
  const originText = read("transform-origin");
  if (originText === undefined && center === undefined) return matrix;
  const origin = originText === undefined ? center : originOf(doc, node, originText, read("transform-box"), viewport);
  const { x, y } = origin ?? { x: 0, y: 0 };
  return multiply(multiply([1, 0, 0, 1, x, y], matrix), [1, 0, 0, 1, -x, -y]);
}

function originOf(
  doc: Document,
  node: XmlNode,
  text: string,
  box: string | undefined,
  viewport: Viewport,
): { x: number; y: number } {
  doc.plain = false;
  let area: PathBounds = { x: 0, y: 0, width: doc.view.width, height: doc.view.height };
  if (box === "fill-box" || box === "content-box") {
    const local = ["g", "svg", "use", "a", "switch"].includes(node.name) ? null : geometryOf(doc, node, viewport);
    if (local === null) throw new SvgUnsupported(`svgPaths: transform-box: ${box} on <${node.name}> is not supported`);
    area = pathBounds(local);
  }
  const words = text.split(/\s+/);
  if (words[0] === "top" || words[0] === "bottom" || words[1] === "left" || words[1] === "right") words.reverse();
  const place = (word: string | undefined, start: number, size: number): number => {
    if (word === undefined || word === "center") return start + size / 2;
    if (word === "left" || word === "top") return start;
    if (word === "right" || word === "bottom") return start + size;
    return start + lengthIn(word, "transform-origin", node, size);
  };
  return { x: place(words[0], area.x, area.width), y: place(words[1], area.y, area.height) };
}

function clipsOf(doc: Document, node: XmlNode, value: string, style: Style): SvgClip[] {
  const reference = REFERENCE.exec(value);
  if (reference === null) throw new SvgUnsupported(`svgPaths: clip-path: ${value} on <${node.name}> is not supported`);
  const target = doc.ids.get(reference[1]);
  if (target === undefined) return [];
  if (target.name !== "clipPath") throw new Error(`svgPaths: clip-path on <${node.name}> names <${target.name}>, not a <clipPath>`);
  if (doc.using.includes(target)) throw new Error(`svgPaths: <clipPath id="${reference[1]}"> clips itself`);
  doc.using.push(target);
  let matrix = style.matrix;
  if (target.attributes.get("clipPathUnits") === "objectBoundingBox") {
    const local = ["g", "svg", "use", "a", "switch"].includes(node.name) ? null : geometryOf(doc, node, style.viewport);
    if (local === null) {
      throw new SvgUnsupported(`svgPaths: clipPathUnits="objectBoundingBox" on <${node.name}> is not supported`);
    }
    const box = pathBounds(local);
    matrix = multiply(matrix, [box.width, 0, 0, box.height, box.x, box.y]);
  }
  const base: Style = { ...initialStyle(style.viewport), matrix, variables: style.variables };
  const clipStyle = styleOf(doc, target, base);
  const drawn: Drawn[] = [];
  if (clipStyle !== null) for (const child of target.children) visit(doc, child, { ...clipStyle, clips: [] }, drawn);
  doc.using.pop();
  if (drawn.some((item) => item.style.clips.length > 0)) {
    throw new SvgUnsupported(`svgPaths: clip-path inside <clipPath id="${reference[1]}"> is not supported`);
  }
  if (drawn.length > 1 && drawn.some((item) => item.style.clipRule === "evenodd")) {
    throw new SvgUnsupported(`svgPaths: clip-rule evenodd on one of several shapes in <clipPath id="${reference[1]}"> is not supported`);
  }
  const pieces = drawn.map((item) => transformPath(item.local, item.style.matrix));
  const own: SvgClip = {
    data: pieces.length === 1 ? pieces[0] : pieces.flatMap(clockwise),
    rule: drawn[0]?.style.clipRule ?? "nonzero",
  };
  return [...(clipStyle?.clips ?? []), own];
}

function clockwise(data: PathData): PathData {
  const area = data.reduce((sum, sub) => {
    let [x, y, total] = [sub.x, sub.y, 0];
    for (const curve of sub.curves) {
      for (let at = 0; at < 6; at += 2) {
        total += x * curve[at + 1] - curve[at] * y;
        [x, y] = [curve[at], curve[at + 1]];
      }
    }
    return sum + total + x * sub.y - sub.x * y;
  }, 0);
  return area < 0 ? reversePath(data) : data;
}

function shapeOf(doc: Document, { node, local, style }: Drawn): SvgShape[] {
  if (style.clips.some((clip) => clip.data.length === 0)) return [];
  const scale = Math.sqrt(Math.abs(determinant(style.matrix)));
  const fill = inkOf(doc, node, "fill", style.fill, local, style);
  const stroke = inkOf(doc, node, "stroke", style.stroke, local, style);
  const markers = markersOf(doc, node, style);
  return [
    {
      ...(markers.length === 0 ? {} : { markers }),
      data: transformPath(local, style.matrix),
      fill: fill.color,
      ...(fill.gradient === undefined ? {} : { fillGradient: fill.gradient }),
      fillOpacity: style.fillOpacity * style.opacity,
      fillRule: style.fillRule,
      stroke: stroke.color,
      ...(stroke.gradient === undefined ? {} : { strokeGradient: stroke.gradient }),
      strokeOpacity: style.strokeOpacity * style.opacity,
      strokeWidth: style.strokeWidth * scale,
      cap: style.cap,
      join: style.join,
      miterLimit: style.miterLimit,
      dash: style.dash.map((length) => length * scale),
      dashOffset: style.dashOffset * scale,
      clips: style.clips,
    },
  ];
}

function markersOf(doc: Document, node: XmlNode, style: Style): SvgMarker[] {
  const references = [style.markerStart, style.markerMid, style.markerEnd];
  if (references.every((value) => value === "none")) return [];
  const commands = commandsOf(doc, node, style.viewport);
  if (commands === null) return [];
  const targets = references.map((value) => markerNamed(doc, node, value));
  const { vertices, curves } = verticesOf(commands);
  const lengths = curves.map(([x, y, curve]) => pathLength(transformPath([{ x, y, curves: [curve], closed: false }], style.matrix)));
  const walked = [0];
  for (const length of lengths) walked.push(walked[walked.length - 1] + length);
  const total = walked[walked.length - 1];
  const out: SvgMarker[] = [];
  vertices.forEach((vertex, index) => {
    const places = [index === 0, index > 0 && index < vertices.length - 1, index === vertices.length - 1];
    places.forEach((here, place) => {
      const target = targets[place];
      if (!here || target === undefined) return;
      const shapes = markerShapes(doc, target, vertex, place === 0, style);
      if (shapes.length > 0) out.push({ at: total > 0 ? walked[vertex.before] / total : 0, shapes });
    });
  });
  return out;
}

function markerNamed(doc: Document, node: XmlNode, value: string): XmlNode | undefined {
  if (value === "none") return undefined;
  const reference = REFERENCE.exec(value);
  if (reference === null) throw new SvgUnsupported(`svgPaths: marker ${value} on <${node.name}> is not supported`);
  const target = doc.ids.get(reference[1]);
  if (target !== undefined && target.name !== "marker") {
    throw new SvgUnsupported(`svgPaths: a marker on <${node.name}> names <${target.name}>, not a <marker>`);
  }
  return target;
}

function markerShapes(doc: Document, marker: XmlNode, vertex: Vertex, first: boolean, referrer: Style): SvgShape[] {
  if (doc.using.includes(marker)) throw new SvgUnsupported("svgPaths: a <marker> that draws itself is not supported");
  const { viewport } = referrer;
  const width = lengthOf(marker, "markerWidth", viewport.width) ?? 3;
  const height = lengthOf(marker, "markerHeight", viewport.height) ?? 3;
  const unit = marker.attributes.get("markerUnits") === "userSpaceOnUse" ? 1 : referrer.strokeWidth;
  if (!(width > 0 && height > 0 && unit > 0)) return [];
  const view = declaredViewBox(marker);
  const fit = view === null ? IDENTITY : fitMatrix(marker, view, width, height);
  const reference = mapped(
    fit,
    lengthOf(marker, "refX", view?.width ?? width) ?? 0,
    lengthOf(marker, "refY", view?.height ?? height) ?? 0,
  );
  const radians = turnOf(marker.attributes.get("orient")?.trim() ?? "0", vertex, first);
  const [cos, sin] = [Math.cos(radians), Math.sin(radians)];
  const turned = multiply(multiply(referrer.matrix, [1, 0, 0, 1, vertex.x, vertex.y]), [cos, sin, -sin, cos, 0, 0]);
  const frame = multiply(multiply(turned, [unit, 0, 0, unit, 0, 0]), [1, 0, 0, 1, -reference.x, -reference.y]);
  const overflow = declaredOn(marker, doc.sheet).get("overflow") ?? marker.attributes.get("overflow");
  const clips =
    overflow === "visible" || overflow === "auto"
      ? referrer.clips
      : [...referrer.clips, { data: transformPath(rectPath(0, 0, width, height), frame), rule: "nonzero" as const }];
  const base: Style = {
    ...initialStyle(view ?? { width, height }),
    matrix: multiply(frame, fit),
    variables: referrer.variables,
    opacity: referrer.opacity,
    clips,
    context: { fill: referrer.fill, stroke: referrer.stroke },
  };
  const style = styleOf(doc, marker, base);
  if (style === null) return [];
  doc.using.push(marker);
  const drawn: Drawn[] = [];
  for (const child of marker.children) visit(doc, child, style, drawn);
  const shapes = drawn.flatMap((item) => shapeOf(doc, item));
  doc.using.pop();
  return shapes;
}

function turnOf(orient: string, vertex: Vertex, first: boolean): number {
  if (orient === "auto") return bisector(vertex);
  if (orient === "auto-start-reverse") return bisector(vertex) + (first ? Math.PI : 0);
  return (cssNumber("rotate", orient) * Math.PI) / 180;
}

function inkOf(
  doc: Document,
  node: XmlNode,
  name: "fill" | "stroke",
  paint: string,
  local: PathData,
  style: Style,
): { color: string; gradient?: SvgGradient } {
  if (!paint.startsWith("url(")) return { color: paint };
  doc.plain = false;
  const reference = REFERENCE.exec(paint);
  if (reference === null) throw new SvgUnsupported(`svgPaths: ${name} ${paint} on <${node.name}> is not supported`);
  const target = doc.ids.get(reference[1]);
  if (target === undefined) return { color: reference[2] === "" ? "none" : paintOf(reference[2], "none", style.color) };
  if (target.name !== "linearGradient" && target.name !== "radialGradient") {
    throw new SvgUnsupported(`svgPaths: ${name} with <${target.name}> on <${node.name}> is not supported`);
  }
  const gradient = gradientOf(doc, target, local, style);
  if (gradient === null || gradient.stops.length === 0) return { color: "none" };
  const last = gradient.stops[gradient.stops.length - 1];
  const { from, to } = gradient;
  const collapsed = gradient.kind === "linear" ? from.x === to.x && from.y === to.y : to.r <= 0;
  if (gradient.stops.length === 1 || collapsed) return { color: fadedColor(last.color, last.opacity) };
  if (name === "stroke" && gradient.kind === "radial" && !keepsCircles(gradient.matrix)) {
    throw new SvgUnsupported(`svgPaths: a stretched <radialGradient> stroke on <${node.name}> is not supported`);
  }
  return { color: gradient.stops[0].color, gradient };
}

function gradientOf(doc: Document, target: XmlNode, local: PathData, style: Style): SvgGradient | null {
  const chain: XmlNode[] = [];
  for (let node: XmlNode | undefined = target; node !== undefined && !chain.includes(node); ) {
    chain.push(node);
    const href: string | undefined = node.attributes.get("href") ?? node.attributes.get("xlink:href");
    node = href?.startsWith("#") === true ? doc.ids.get(href.slice(1)) : undefined;
  }
  const attribute = (name: string): string | undefined =>
    chain.find((node) => node.attributes.has(name))?.attributes.get(name);
  const onBox = attribute("gradientUnits") !== "userSpaceOnUse";
  const box = pathBounds(local);
  if (onBox && (box.width === 0 || box.height === 0)) return null;
  const { width, height } = onBox ? { width: 1, height: 1 } : style.viewport;
  const across = { x: width, y: height, r: Math.hypot(width, height) / Math.SQRT2 };
  const at = (name: string, along: "x" | "y" | "r", fallback: string): number =>
    lengthIn(attribute(name) ?? fallback, name, target, across[along]);
  const units: AffineMatrix = onBox ? [box.width, 0, 0, box.height, box.x, box.y] : IDENTITY;
  const matrix = multiply(multiply(style.matrix, units), matrixOf(attribute("gradientTransform") ?? "", false));
  const spread = keywordOf("spreadMethod", attribute("spreadMethod"), SPREADS, "pad", target);
  const stops = stopsOf(doc, chain, style);
  if (target.name === "linearGradient") {
    const from = { x: at("x1", "x", "0%"), y: at("y1", "y", "0%"), r: 0 };
    const to = { x: at("x2", "x", "100%"), y: at("y2", "y", "0%"), r: 0 };
    return { kind: "linear", from, to, matrix, stops, spread };
  }
  const to = { x: at("cx", "x", "50%"), y: at("cy", "y", "50%"), r: at("r", "r", "50%") };
  const focus = { x: attribute("fx"), y: attribute("fy") };
  const from = {
    x: focus.x === undefined ? to.x : lengthIn(focus.x, "fx", target, across.x),
    y: focus.y === undefined ? to.y : lengthIn(focus.y, "fy", target, across.y),
    r: at("fr", "r", "0%"),
  };
  return { kind: "radial", from, to, matrix, stops, spread };
}

function stopsOf(doc: Document, chain: readonly XmlNode[], style: Style): SvgStop[] {
  const holder = chain.find((node) => node.children.some((child) => child.name === "stop"));
  let least = 0;
  return (holder?.children ?? [])
    .filter((child) => child.name === "stop")
    .map((stop) => {
      const declared = declaredOn(stop, doc.sheet);
      const read = (name: string): string | undefined => {
        const raw = declared.get(name) ?? stop.attributes.get(name);
        return raw === undefined ? undefined : substituted(doc, raw, style.variables, stop).trim();
      };
      const offset = alphaOf("offset", stop.attributes.get("offset"), 0, stop);
      least = Math.max(least, offset);
      return {
        offset: least,
        color: paintOf(read("stop-color") ?? "#000000", "#000000", read("color") ?? style.color),
        opacity: alphaOf("stop-opacity", read("stop-opacity"), 1, stop),
      };
    });
}

function geometryOf(doc: Document, node: XmlNode, viewport: Viewport): PathData | null {
  const x = (name: string): number => lengthOf(node, name, viewport.width, doc) ?? 0;
  const y = (name: string): number => lengthOf(node, name, viewport.height, doc) ?? 0;
  const radius = (name: string, whole: number): number | undefined => {
    if (node.attributes.get(name)?.trim() === "auto") return undefined;
    return lengthOf(node, name, whole, doc);
  };
  switch (node.name) {
    case "path":
    case "line":
    case "polyline":
    case "polygon": {
      const d = commandsOf(doc, node, viewport);
      if (d === null) return null;
      const data = parsePath(d);
      return data.length === 0 ? null : data;
    }
    case "rect": {
      const width = x("width");
      const height = y("height");
      if (width <= 0 || height <= 0) return null;
      const rxValue = radius("rx", viewport.width);
      const ryValue = radius("ry", viewport.height);
      const rx = Math.min(Math.max(rxValue ?? ryValue ?? 0, 0), width / 2);
      const ry = Math.min(Math.max(ryValue ?? rxValue ?? 0, 0), height / 2);
      return parsePath(roundedRectPath(x("x"), y("y"), width, height, rx, ry));
    }
    case "circle": {
      const r = radius("r", Math.hypot(viewport.width, viewport.height) / Math.SQRT2) ?? 0;
      return r <= 0 ? null : parsePath(ellipsePath(x("cx"), y("cy"), r, r));
    }
    case "ellipse": {
      const rxValue = radius("rx", viewport.width);
      const ryValue = radius("ry", viewport.height);
      const rx = rxValue ?? ryValue ?? 0;
      const ry = ryValue ?? rxValue ?? 0;
      return rx <= 0 || ry <= 0 ? null : parsePath(ellipsePath(x("cx"), y("cy"), rx, ry));
    }
    default:
      throw new SvgUnsupported(`svgPaths: <${node.name}> is not supported`);
  }
}

function commandsOf(doc: Document, node: XmlNode, viewport: Viewport): string | null {
  const x = (name: string): number => lengthOf(node, name, viewport.width, doc) ?? 0;
  const y = (name: string): number => lengthOf(node, name, viewport.height, doc) ?? 0;
  switch (node.name) {
    case "path":
      return node.attributes.get("d") ?? null;
    case "line":
      return `M ${x("x1")} ${y("y1")} L ${x("x2")} ${y("y2")}`;
    case "polyline":
    case "polygon": {
      const values = numbersOf(node.attributes.get("points") ?? "", "points");
      if (values.length % 2 !== 0) throw new Error(`svgPaths: points on <${node.name}> needs x and y pairs, got ${values.length} numbers`);
      if (values.length < 4) return null;
      const pairs: string[] = [];
      for (let i = 0; i < values.length; i += 2) pairs.push(`${values[i]} ${values[i + 1]}`);
      const closing = node.name === "polygon" ? " Z" : "";
      return `M ${pairs.join(" L ")}${closing}`;
    }
    default:
      return null;
  }
}

function rectPath(x: number, y: number, width: number, height: number): PathData {
  return parsePath(`M ${x} ${y} h ${width} v ${height} h ${-width} Z`);
}

function roundedRectPath(x: number, y: number, w: number, h: number, rx: number, ry: number): string {
  return `M ${x + rx} ${y} H ${x + w - rx} A ${rx} ${ry} 0 0 1 ${x + w} ${y + ry} V ${y + h - ry} A ${rx} ${ry} 0 0 1 ${x + w - rx} ${y + h} H ${x + rx} A ${rx} ${ry} 0 0 1 ${x} ${y + h - ry} V ${y + ry} A ${rx} ${ry} 0 0 1 ${x + rx} ${y} Z`;
}

function ellipsePath(cx: number, cy: number, rx: number, ry: number): string {
  return `M ${cx + rx} ${cy} A ${rx} ${ry} 0 1 0 ${cx - rx} ${cy} A ${rx} ${ry} 0 1 0 ${cx + rx} ${cy} Z`;
}

function lengthOf(node: XmlNode, name: string, whole: number, doc?: Document): number | undefined {
  const raw = node.attributes.get(name);
  if (raw === undefined) return undefined;
  if (doc !== undefined) noteUnit(doc, raw);
  return lengthIn(raw, name, node, whole);
}

function noteUnit(doc: Document, raw: string): void {
  if (/(?:%|[a-z])\s*$/i.test(raw) && !/px\s*$/.test(raw)) doc.plain = false;
}

function numberIn(raw: string, name: string, node: XmlNode): number {
  return lengthIn(raw, name, node, Number.NaN);
}

function lengthIn(raw: string, name: string, node: XmlNode, whole: number): number {
  const match = LENGTH.exec(raw);
  const unit = match?.[2].toLowerCase() ?? "";
  const factor = unit === "%" ? whole / 100 : UNIT_POINTS[unit];
  if (match === null || factor === undefined || Number.isNaN(factor)) {
    throw new SvgUnsupported(`svgPaths: ${name}="${raw}" on <${node.name}> is not a length it can read`);
  }
  return Number(match[1]) * factor;
}

function numbersOf(raw: string, name: string): number[] {
  const text = raw.trim();
  const values = text.match(/[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/g) ?? [];
  const rest = text.replace(/[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/g, "").replace(/[\s,]+/g, "");
  if (rest !== "") throw new Error(`svgPaths: ${name} "${raw}" has the non-number ${rest}`);
  return values.map(Number);
}

function matrixOf(raw: string, css: boolean): AffineMatrix {
  const items = [...raw.matchAll(TRANSFORM_ITEM)];
  const stripped = (text: string) => text.replace(/[\s,]/g, "");
  if (stripped(items.map((item) => item[0]).join("")) !== stripped(raw)) {
    throw new SvgUnsupported(`svgPaths: transform="${raw}" is not a list of supported transforms`);
  }
  const numbers = (name: string, args: string): number[] => {
    if (!css) return numbersOf(args, name);
    return args.split(/[\s,]+/).filter((word) => word !== "").map((word) => cssNumber(name, word));
  };
  return items.reduce<AffineMatrix>((matrix, item) => multiply(matrix, operationOf(item[1], numbers(item[1], item[2]))), IDENTITY);
}

function cssNumber(name: string, word: string): number {
  if (/^(?:rotate|skew)/.test(name)) {
    const match = CSS_ANGLE.exec(word);
    if (match !== null) return Number(match[1]) * ANGLE_DEGREES[(match[2] ?? "deg").toLowerCase()];
  }
  const match = LENGTH.exec(word);
  const factor = UNIT_POINTS[match?.[2].toLowerCase() ?? ""];
  if (match === null || factor === undefined) throw new SvgUnsupported(`svgPaths: transform ${name}(${word}) is not supported`);
  return Number(match[1]) * factor;
}

function operationOf(name: string, args: readonly number[]): AffineMatrix {
  const arity = (low: number, high: number) => {
    if (args.length < low || args.length > high) {
      throw new Error(`svgPaths: ${name}() takes ${low === high ? low : `${low} to ${high}`} numbers, got ${args.length}`);
    }
  };
  switch (name) {
    case "matrix":
      arity(6, 6);
      return [args[0], args[1], args[2], args[3], args[4], args[5]];
    case "translate":
      arity(1, 2);
      return [1, 0, 0, 1, args[0], args[1] ?? 0];
    case "scale":
      arity(1, 2);
      return [args[0], 0, 0, args[1] ?? args[0], 0, 0];
    case "rotate": {
      arity(1, 3);
      const radians = (args[0] * Math.PI) / 180;
      const cx = args[1] ?? 0;
      const cy = args[2] ?? 0;
      const turn: AffineMatrix = [Math.cos(radians), Math.sin(radians), -Math.sin(radians), Math.cos(radians), 0, 0];
      return multiply(multiply([1, 0, 0, 1, cx, cy], turn), [1, 0, 0, 1, -cx, -cy]);
    }
    case "skewX":
      arity(1, 1);
      return [1, 0, Math.tan((args[0] * Math.PI) / 180), 1, 0, 0];
    case "translateX":
      arity(1, 1);
      return [1, 0, 0, 1, args[0], 0];
    case "translateY":
      arity(1, 1);
      return [1, 0, 0, 1, 0, args[0]];
    case "scaleX":
      arity(1, 1);
      return [args[0], 0, 0, 1, 0, 0];
    case "scaleY":
      arity(1, 1);
      return [1, 0, 0, args[0], 0, 0];
    case "skewY":
      arity(1, 1);
      return [1, Math.tan((args[0] * Math.PI) / 180), 0, 1, 0, 0];
    default:
      throw new SvgUnsupported(`svgPaths: transform ${name}() is not supported`);
  }
}
