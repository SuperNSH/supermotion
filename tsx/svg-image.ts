import { readXml, type XmlNode } from "./svg-xml";

export const ANIMATION_ELEMENTS = new Set(["animate", "animateTransform", "animateMotion", "animateColor", "set", "discard"]);
export const OLD_INERT_ELEMENTS = new Set(["defs", "title", "desc", "metadata"]);
export const INERT_ELEMENTS = new Set([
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
const SHAPE_ELEMENTS = new Set(["path", "line", "polyline", "polygon", "rect", "circle", "ellipse"]);
export const NEWER_PROPERTIES = [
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

// why: most of an SVG scan goes into paths, which an SVG that plain shapes cannot draw throws away for an image.
export function drawsAsImage(source: string): boolean {
  if (typeof source !== "string") return false;
  const root = readXml(source);
  return root.name === "svg" && (root.attributes.has("transform") || hasNewer(root) || root.children.some(isBeyondPlain));
}

function hasNewer(node: XmlNode): boolean {
  return NEWER_PROPERTIES.some((name) => node.attributes.has(name));
}

function isBeyondPlain(node: XmlNode): boolean {
  if (INERT_ELEMENTS.has(node.name) || node.name.includes(":")) return !OLD_INERT_ELEMENTS.has(node.name);
  if (node.name !== "g") return !SHAPE_ELEMENTS.has(node.name) || hasNewer(node);
  return hasNewer(node) || node.children.some(isBeyondPlain);
}
