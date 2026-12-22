import { CENTRE, clamp, DEFAULT_FRAMING, MAX_FRAMING_ZOOM, MIN_FRAMING_ZOOM, type LayerBounds, type StudioFraming, type StudioLayer } from "./native-studio-state";
import type { Box } from "./native-studio-stage-geometry";
import { borderOf } from "./native-studio-stage-style";

const PRECISION = 1e5;
const SAME_SIZE = 0.01;
const CROP_BLOCKERS = ["x", "y", "width", "height", "framingX", "framingY", "framingZoom"] as const;

export function isFramed({ framing }: StudioLayer): boolean {
  return framing.x !== DEFAULT_FRAMING.x || framing.y !== DEFAULT_FRAMING.y || framing.zoom !== DEFAULT_FRAMING.zoom;
}

export function framesItsCrop(layer: StudioLayer, natural: Box | undefined): boolean {
  return natural !== undefined && layer.mask === null && layer.fit !== "fill" && CROP_BLOCKERS.every((prop) => (layer.keyframes[prop]?.length ?? 0) === 0);
}

function fitted(layer: StudioLayer, room: Box, natural: Box): Box {
  if (layer.fit === "fill") return room;
  const across = room.width / natural.width;
  const down = room.height / natural.height;
  const inside = Math.min(across, down);
  const k = { cover: Math.max(across, down), contain: inside, none: 1, "scale-down": Math.min(1, inside) }[layer.fit];
  return { width: natural.width * k, height: natural.height * k };
}

function roomOf(layer: StudioLayer, { width, height }: Box): Box {
  const border = borderOf(layer);
  return { width: Math.max(0, width - 2 * border), height: Math.max(0, height - 2 * border) };
}

export function pictureWithin(layer: StudioLayer, room: Box, natural: Box): { base: Box; left: number; top: number } {
  const base = fitted(layer, room, natural);
  const { x, y, zoom } = layer.framing;
  return { base, left: (room.width - base.width * zoom) * x, top: (room.height - base.height * zoom) * y };
}

export function pictureArea(layer: StudioLayer, size: Box, natural: Box): LayerBounds {
  const border = borderOf(layer);
  const { base, left, top } = pictureWithin(layer, roomOf(layer, size), natural);
  const { zoom } = layer.framing;
  return { left: border + left, top: border + top, right: border + left + base.width * zoom, bottom: border + top + base.height * zoom };
}

function rounded(value: number): number {
  return Math.round(value * PRECISION) / PRECISION;
}

export function framingFor(layer: StudioLayer, picture: LayerBounds, box: LayerBounds, natural: Box): StudioFraming {
  const border = borderOf(layer);
  const room = roomOf(layer, { width: box.right - box.left, height: box.bottom - box.top });
  const [width, height] = [picture.right - picture.left, picture.bottom - picture.top];
  const share = (from: number, space: number): number => (Math.abs(space) < SAME_SIZE ? CENTRE.x : rounded(clamp(from / space, 0, 1)));
  return {
    x: share(picture.left - box.left - border, room.width - width),
    y: share(picture.top - box.top - border, room.height - height),
    zoom: rounded(clamp(width / fitted(layer, room, natural).width, MIN_FRAMING_ZOOM, MAX_FRAMING_ZOOM)),
  };
}
