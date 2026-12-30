import { signal } from "nsh";
import { isLive } from "./host";
import { kitCall } from "./kit";
import { cancelRender, continueRender, delayRender } from "./index";

export type PixelImageOptions = {
  width: number;
  height: number;
  key: string;
  fill: (rgba: Uint8ClampedArray, width: number, height: number) => void;
};

export type PixelBuffer = {
  width: number;
  height: number;
  data: Uint8ClampedArray;
};

export type OffscreenCanvasLike = {
  convertToBlob: () => Promise<unknown>;
};

export type UsePixelsOptions = {
  src: string | OffscreenCanvasLike;
  width?: number;
  height?: number;
};

type DecodePixelsAnswer = {
  width: number;
  height: number;
  data: string;
};

type EncodePixelImageAnswer = {
  uri: string;
};

const MIN_DIMENSION = 1;
const MAX_DIMENSION = 8192;
const BASE64_CHARS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const BASE64_DECODE = buildDecodeTable();

const imageCache = new Map<string, () => string | undefined>();
const pixelCache = new Map<string, () => PixelBuffer | undefined>();
const canvasPixelCache = new WeakMap<object, Map<string, () => PixelBuffer | undefined>>();

function buildDecodeTable(): Int16Array {
  const table = new Int16Array(256);
  table.fill(-1);
  for (let i = 0; i < BASE64_CHARS.length; i += 1) {
    table[BASE64_CHARS.charCodeAt(i)] = i;
  }
  return table;
}

function bytesToBase64(bytes: Uint8Array | Uint8ClampedArray): string {
  const parts: string[] = [];
  const length = bytes.length;
  for (let i = 0; i < length; i += 3) {
    const a = bytes[i];
    const hasB = i + 1 < length;
    const hasC = i + 2 < length;
    const b = hasB ? bytes[i + 1] : 0;
    const c = hasC ? bytes[i + 2] : 0;
    const triplet = (a << 16) | (b << 8) | c;
    parts.push(
      BASE64_CHARS[(triplet >> 18) & 63],
      BASE64_CHARS[(triplet >> 12) & 63],
      hasB ? BASE64_CHARS[(triplet >> 6) & 63] : "=",
      hasC ? BASE64_CHARS[triplet & 63] : "=",
    );
  }
  return parts.join("");
}

function base64ToBytes(encoded: string): Uint8ClampedArray {
  const values: number[] = [];
  let padding = 0;
  for (let i = 0; i < encoded.length; i += 1) {
    const code = encoded.charCodeAt(i);
    if (code === 32 || code === 9 || code === 10 || code === 13) continue;
    if (code === 61) {
      padding += 1;
      values.push(0);
      continue;
    }
    const value = code < 256 ? BASE64_DECODE[code] : -1;
    if (value < 0) throw new Error(`usePixels: invalid base64 character at index ${i}`);
    if (padding > 0) throw new Error(`usePixels: unexpected base64 data after padding at index ${i}`);
    values.push(value);
  }
  if (values.length % 4 !== 0) {
    throw new Error(`usePixels: invalid base64 length ${values.length}`);
  }
  const outputLength = (values.length / 4) * 3 - padding;
  if (outputLength < 0) {
    throw new Error("usePixels: invalid base64 padding");
  }
  const bytes = new Uint8ClampedArray(outputLength);
  let out = 0;
  for (let i = 0; i < values.length; i += 4) {
    const triplet = (values[i] << 18) | (values[i + 1] << 12) | (values[i + 2] << 6) | values[i + 3];
    if (out < outputLength) bytes[out++] = (triplet >> 16) & 255;
    if (out < outputLength) bytes[out++] = (triplet >> 8) & 255;
    if (out < outputLength) bytes[out++] = triplet & 255;
  }
  return bytes;
}

function assertDimension(caller: string, field: string, value: number): number {
  if (!Number.isInteger(value) || value < MIN_DIMENSION || value > MAX_DIMENSION) {
    throw new Error(`${caller}: ${field} must be an integer from ${MIN_DIMENSION} to ${MAX_DIMENSION}, got ${value}`);
  }
  return value;
}

function messageOf(reason: unknown): string {
  return reason instanceof Error ? reason.message : String(reason);
}

function isCanvasSource(src: unknown): src is OffscreenCanvasLike {
  return src !== null && typeof src === "object" && typeof (src as { convertToBlob?: unknown }).convertToBlob === "function";
}

async function canvasToDataUri(canvas: OffscreenCanvasLike): Promise<string> {
  const blob = await canvas.convertToBlob();
  if (
    blob === null ||
    typeof blob !== "object" ||
    typeof (blob as { arrayBuffer?: unknown }).arrayBuffer !== "function"
  ) {
    throw new Error("usePixels: OffscreenCanvas.convertToBlob() did not return a Blob with arrayBuffer()");
  }
  const mime = typeof (blob as { type?: unknown }).type === "string" && (blob as { type: string }).type.length > 0
    ? (blob as { type: string }).type
    : "image/png";
  const buffer = await (blob as { arrayBuffer: () => Promise<ArrayBuffer> }).arrayBuffer();
  return `data:${mime};base64,${bytesToBase64(new Uint8Array(buffer))}`;
}

export function usePixelImage(options: PixelImageOptions): () => string | undefined {
  const width = assertDimension("usePixelImage", "width", options.width);
  const height = assertDimension("usePixelImage", "height", options.height);
  if (typeof options.key !== "string" || options.key.length === 0) {
    throw new Error(`usePixelImage: key must be a non-empty string, got ${JSON.stringify(options.key)}`);
  }
  if (typeof options.fill !== "function") {
    throw new Error(`usePixelImage: fill must be a function, got ${typeof options.fill}`);
  }
  if (isLive()) return () => undefined;

  const cached = imageCache.get(options.key);
  if (cached !== undefined) return cached;

  const rgba = new Uint8ClampedArray(width * height * 4);
  options.fill(rgba, width, height);
  const data = bytesToBase64(rgba);

  const uri = signal<string | undefined>(undefined);
  const read = () => uri();
  imageCache.set(options.key, read);

  const handle = delayRender(`encode-pixel-image ${options.key}`);
  kitCall<EncodePixelImageAnswer>("encode-pixel-image", { width, height, data }).then(
    (answer) => {
      uri.set(answer.uri);
      continueRender(handle);
    },
    (reason: unknown) => cancelRender(messageOf(reason)),
  );
  return read;
}

export function usePixels(options: UsePixelsOptions): () => PixelBuffer | undefined {
  const width = options.width === undefined ? undefined : assertDimension("usePixels", "width", options.width);
  const height = options.height === undefined ? undefined : assertDimension("usePixels", "height", options.height);
  const { src } = options;

  if (typeof src === "string") {
    if (src.length === 0) {
      throw new Error("usePixels: src must be a non-empty string or OffscreenCanvas");
    }
    if (isLive()) return () => undefined;
    const key = JSON.stringify([src, width ?? null, height ?? null]);
    const cached = pixelCache.get(key);
    if (cached !== undefined) return cached;

    const buffer = signal<PixelBuffer | undefined>(undefined);
    const read = () => buffer();
    pixelCache.set(key, read);

    const handle = delayRender(`decode-pixels ${src}`);
    kitCall<DecodePixelsAnswer>("decode-pixels", { src, width, height }).then(
      (answer) => {
        buffer.set({
          width: answer.width,
          height: answer.height,
          data: base64ToBytes(answer.data),
        });
        continueRender(handle);
      },
      (reason: unknown) => cancelRender(messageOf(reason)),
    );
    return read;
  }

  if (isCanvasSource(src)) {
    if (isLive()) return () => undefined;
    const dimKey = `${width ?? ""}x${height ?? ""}`;
    let perCanvas = canvasPixelCache.get(src);
    if (perCanvas === undefined) {
      perCanvas = new Map();
      canvasPixelCache.set(src, perCanvas);
    }
    const cached = perCanvas.get(dimKey);
    if (cached !== undefined) return cached;

    const buffer = signal<PixelBuffer | undefined>(undefined);
    const read = () => buffer();
    perCanvas.set(dimKey, read);

    const handle = delayRender("decode-pixels OffscreenCanvas");
    canvasToDataUri(src)
      .then((dataUri) => kitCall<DecodePixelsAnswer>("decode-pixels", { src: dataUri, width, height }))
      .then(
        (answer) => {
          buffer.set({
            width: answer.width,
            height: answer.height,
            data: base64ToBytes(answer.data),
          });
          continueRender(handle);
        },
        (reason: unknown) => cancelRender(messageOf(reason)),
      );
    return read;
  }

  throw new Error("usePixels: src must be a non-empty string or an OffscreenCanvas with convertToBlob()");
}
