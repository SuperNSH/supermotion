(function (json, sample, samplePath, keyTimes, charge) {
  "use strict";
  const root = JSON.parse(json);
  const fps = root.fr;
  const owners = new Map();
  const active = new Set();
  const compiled = new Map();
  const EASE_SPLITS = 48;
  const VELOCITY_STEP = 0.001;
  const MEMO_LIMIT = 4096;
  const FREE_LENGTH = 1024;
  let memo = new Map();
  let used = new Set();

  for (const name of ["Date", "performance", "WeakRef", "FinalizationRegistry", "Atomics", "SharedArrayBuffer"]) {
    delete globalThis[name];
  }

  const fail = (message) => {
    throw new Error(message);
  };
  const plain = (value) => {
    if (value instanceof Number || value instanceof String || value instanceof Boolean) return value.valueOf();
    if (Array.isArray(value)) return value.map(plain);
    return value;
  };
  const hidden = (target, members) => {
    for (const [key, member] of Object.entries(Object.getOwnPropertyDescriptors(members))) {
      Object.defineProperty(target, key, { ...member, enumerable: false, configurable: true });
    }
    return target;
  };
  const zip = (a, b, combine) => {
    const [x, y] = [plain(a), plain(b)];
    if (!Array.isArray(x) && !Array.isArray(y)) return combine(x, y);
    const count = Math.max(Array.isArray(x) ? x.length : 1, Array.isArray(y) ? y.length : 1);
    const at = (value, index) => (Array.isArray(value) ? (value[index] ?? 0) : index === 0 ? value : 0);
    return Array.from({ length: count }, (_, index) => combine(at(x, index), at(y, index)));
  };
  const scaled = (a, b, combine) => {
    const [x, y] = [plain(a), plain(b)];
    if (Array.isArray(x) && !Array.isArray(y)) return x.map((entry) => combine(entry, y));
    if (Array.isArray(y) && !Array.isArray(x)) return y.map((entry) => combine(x, entry));
    if (Array.isArray(x)) return fail("two arrays cannot be multiplied or divided");
    return combine(x, y);
  };
  const add = (a, b) => zip(a, b, (x, y) => x + y);
  const sub = (a, b) => zip(a, b, (x, y) => x - y);
  const mul = (a, b) => scaled(a, b, (x, y) => x * y);
  const div = (a, b) => scaled(a, b, (x, y) => x / y);
  const mod = (a, b) => scaled(a, b, (x, y) => x % y);
  const neg = (a) => mul(a, -1);
  const clamp = (value, a, b) => {
    const [low, high] = [Math.min(a, b), Math.max(a, b)];
    const limit = (entry) => Math.min(Math.max(entry, low), high);
    const entry = plain(value);
    return Array.isArray(entry) ? entry.map(limit) : limit(entry);
  };
  const bezier = (x1, y1, x2, y2) => (progress) => {
    if (progress <= 0 || progress >= 1) return progress <= 0 ? 0 : 1;
    const at = (a, b, t) => 3 * (1 - t) * (1 - t) * t * a + 3 * (1 - t) * t * t * b + t * t * t;
    let [low, high] = [0, 1];
    for (let split = 0; split < EASE_SPLITS; split += 1) {
      const middle = (low + high) / 2;
      if (at(x1, x2, middle) < progress) low = middle;
      else high = middle;
    }
    return at(y1, y2, (low + high) / 2);
  };
  const blend = (curve) => (t, ...rest) => {
    const [from, to, start, end] = rest.length === 2 ? [0, 1, ...rest] : rest;
    if (rest.length !== 2 && rest.length !== 4) fail("linear and ease take 3 or 5 values");
    const [now, low, high] = [plain(t), plain(from), plain(to)];
    const progress = low === high ? (now >= high ? 1 : 0) : clamp((now - low) / (high - low), 0, 1);
    if (progress === 0) return plain(start);
    if (progress === 1) return plain(end);
    return add(start, mul(sub(end, start), curve(progress)));
  };
  const vectorLength = (a, b) => {
    const value = plain(b === undefined ? a : sub(a, b));
    return Math.hypot(...(Array.isArray(value) ? value : [value]));
  };
  const rgbToHsl = (color) => {
    const [r, g, b, a = 1] = plain(color);
    const [high, low] = [Math.max(r, g, b), Math.min(r, g, b)];
    const [lightness, chroma] = [(high + low) / 2, high - low];
    if (chroma === 0) return [0, 0, lightness, a];
    const sector =
      high === r ? (g - b) / chroma + (g < b ? 6 : 0) : high === g ? (b - r) / chroma + 2 : (r - g) / chroma + 4;
    return [sector / 6, chroma / (1 - Math.abs(2 * lightness - 1)), lightness, a];
  };
  const hslToRgb = (color) => {
    const [h, s, l, a = 1] = plain(color);
    const channel = (offset) => {
      const k = (offset + h * 12) % 12;
      return l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    };
    return [channel(0), channel(8), channel(4), a];
  };
  const createPath = (points = [[0, 0], [100, 0], [100, 100], [0, 100]], into, out, closed = true) => {
    const zeros = points.map(() => [0, 0]);
    const lists = [points, into && into.length ? into : zeros, out && out.length ? out : zeros];
    return pathOf([[closed ? 1 : 0], ...lists.map((list) => plain(list).flat())]);
  };
  const pathOf = (flat) => {
    const pairs = (list) => Array.from({ length: list.length / 2 }, (_, index) => [list[index * 2], list[index * 2 + 1]]);
    [flat, ...flat].forEach(Object.freeze);
    return hidden({ flat }, {
      points: () => pairs(flat[1]),
      inTangents: () => pairs(flat[2]),
      outTangents: () => pairs(flat[3]),
      isClosed: () => flat[0][0] === 1,
    });
  };

  const hash = (seed) => {
    let state = Math.imul(seed ^ 0x9e3779b9, 0x85ebca6b);
    state = Math.imul(state ^ (state >>> 13), 0xc2b2ae35);
    state = Math.imul(state ^ (state >>> 16), 0x27d4eb2f);
    return ((state ^ (state >>> 15)) >>> 0) / 4294967296;
  };
  const noise = (seed, at) => {
    const cell = Math.floor(at);
    const lattice = (offset) => hash(Math.imul(seed + 1, 7919) + cell + offset) * 2 - 1;
    const t = at - cell;
    return lattice(0) + (lattice(1) - lattice(0)) * (t * t * t * (t * (t * 6 - 15) + 10));
  };

  const comps = new Map();
  const compOf = (data, name) => {
    const comp = { data, name, width: data.w, height: data.h };
    comps.set(data, comp);
    return comp;
  };
  const rootComp = compOf(root, root.nm ?? "");
  for (const asset of root.assets ?? []) {
    if (Array.isArray(asset.layers)) compOf(asset, asset.nm ?? asset.id);
  }
  const register = (node, layer, comp, groups) => {
    if (Array.isArray(node)) {
      node.forEach((entry, index) => {
        const isGroup = entry !== null && typeof entry === "object" && (entry.nm !== undefined || entry.ty !== undefined);
        register(entry, layer, comp, isGroup ? [{ data: entry, index: index + 1 }, ...groups] : groups);
      });
      return;
    }
    if (node === null || typeof node !== "object") return;
    if (node.$id !== undefined) owners.set(node.$id, { prop: node, layer, comp, groups });
    for (const key of Object.keys(node)) if (key !== "k" || node.$id === undefined) register(node[key], layer, comp, groups);
    Object.freeze(node);
  };
  for (const comp of comps.values()) {
    for (const layer of comp.data.layers) {
      if (layer.w === undefined && layer.refId !== undefined) {
        const asset = (root.assets ?? []).find((entry) => entry.id === layer.refId);
        if (asset) [layer.w, layer.h] = [asset.w, asset.h];
      }
      register(layer, layer, comp, []);
    }
  }

  const textAt = (prop, frame) => {
    let doc = prop.k;
    if (Array.isArray(doc)) doc = doc.reduce((found, key) => ((key.t ?? 0) <= frame ? key : found), doc[0]);
    return (doc.s !== null && typeof doc.s === "object" ? doc.s : doc).t ?? "";
  };
  const rawAt = (id, frame) => {
    const { prop } = owners.get(id);
    if (prop.$kind === "text") return textAt(prop, frame);
    if (prop.$kind === "path") return pathOf(samplePath(id, frame));
    const value = sample(id, frame);
    return value.length === 1 ? value[0] : value;
  };
  const valueAt = (id, frame) => {
    const { prop } = owners.get(id);
    if (!prop.x) return rawAt(id, frame);
    if (active.has(id)) {
      used.add(id);
      return rawAt(id, frame);
    }
    const isFree = (ids) => active.size === 0 || ![...ids].some((other) => active.has(other));
    const key = id + "@" + frame;
    let held = memo.get(key);
    if (held === undefined || !isFree(held.used)) {
      const outer = used;
      used = new Set([id]);
      try {
        held = { value: run(id, frame, {}), used };
      } finally {
        used = outer;
      }
      if (isFree(held.used)) {
        if (memo.size >= MEMO_LIMIT) memo = new Map();
        memo.set(key, held);
      }
    }
    held.used.forEach((other) => used.add(other));
    return Array.isArray(held.value) ? held.value.slice() : held.value;
  };

  const keysOf = (id) => (owners.get(id).prop.$kind === "text" ? [] : keyTimes(id));
  const loop = (id, frame, outward, type = "cycle", count = 0, duration) => {
    const keys = keysOf(id);
    const at = (when) => rawAt(id, when);
    if (keys.length < 2) return at(frame);
    const layer = owners.get(id).layer;
    let [first, last] = [keys[0], keys[keys.length - 1]];
    if (outward ? frame <= last : frame >= first) return at(frame);
    const steps = count > 0 && count < keys.length ? count : keys.length - 1;
    if (outward) {
      if (duration === undefined) first = keys[keys.length - 1 - steps];
      else first = duration > 0 ? last - duration * fps : Math.min(layer.ip, last);
    } else if (duration === undefined) last = keys[steps];
    else last = duration > 0 ? first + duration * fps : Math.max(layer.op, first);
    const span = last - first;
    if (span <= 0) return at(frame);
    if (type === "continue") {
      const edge = outward ? last : first;
      const inner = edge + (outward ? -VELOCITY_STEP : VELOCITY_STEP);
      return add(at(edge), mul(sub(at(edge), at(inner)), Math.abs(frame - edge) / VELOCITY_STEP));
    }
    const turns = Math.floor((frame - first) / span);
    const within = frame - first - turns * span;
    if (type === "pingpong") return at(first + (turns % 2 === 0 ? within : span - within));
    if (type === "offset") return add(at(first + within), mul(sub(at(last), at(first)), turns));
    if (type === "cycle") return at(first + within);
    return fail("a loop of type " + JSON.stringify(type) + " is unknown");
  };
  const members = (id, frame, seed) => {
    const { prop, groups } = owners.get(id);
    const at = (seconds) => valueAt(id, plain(seconds) * fps);
    const velocityAt = (seconds) => {
      const step = 0.5 / fps;
      return div(sub(at(plain(seconds) + step), at(plain(seconds) - step)), 2 * step);
    };
    const keyObject = (index) => {
      const times = keysOf(id);
      if (!(index >= 1 && index <= times.length)) fail("the property has no keyframe " + index);
      const value = rawAt(id, times[index - 1]);
      const key = typeof value === "number" ? new Number(value) : Array.isArray(value) ? value : pathOf(value.flat);
      return hidden(key, { index, time: times[index - 1] / fps, value });
    };
    return {
      get value() {
        return valueAt(id, frame);
      },
      valueAtTime: (seconds) => wrap(id, plain(seconds) * fps),
      velocityAtTime: velocityAt,
      speedAtTime: (seconds) => vectorLength(velocityAt(seconds)),
      get velocity() {
        return velocityAt(frame / fps);
      },
      get speed() {
        return vectorLength(velocityAt(frame / fps));
      },
      get numKeys() {
        return keysOf(id).length;
      },
      key: (index) => keyObject(plain(index)),
      nearestKey: (seconds) => {
        const when = plain(seconds) * fps;
        const times = keysOf(id);
        const near = times.reduce((best, time, index) => (Math.abs(time - when) < Math.abs(times[best] - when) ? index : best), 0);
        return keyObject(near + 1);
      },
      loopIn: (type, count) => loop(id, frame, false, type, count),
      loopOut: (type, count) => loop(id, frame, true, type, count),
      loopInDuration: (type, seconds = 0) => loop(id, frame, false, type, 0, seconds),
      loopOutDuration: (type, seconds = 0) => loop(id, frame, true, type, 0, seconds),
      wiggle: (frequency, amplitude, octaves = 1, falloff = 0.5, seconds = frame / fps) => {
        const base = plain(rawAt(id, plain(seconds) * fps));
        const shake = (axis) => {
          let [sum, size, rate] = [0, 1, plain(frequency)];
          for (let octave = 0; octave < octaves; octave += 1) {
            sum += noise(id * 64 + axis * 8 + octave + seed.offset * 4099, plain(seconds) * rate) * size;
            size *= falloff;
            rate *= 2;
          }
          return sum;
        };
        const reach = (axis) => (Array.isArray(plain(amplitude)) ? plain(amplitude)[axis] ?? 0 : plain(amplitude));
        return Array.isArray(base) ? base.map((entry, axis) => entry + shake(axis) * reach(axis)) : base + shake(0) * reach(0);
      },
      smooth: (width = 0.2, samples = 5, seconds = frame / fps) => {
        let sum = 0;
        for (let index = 0; index < samples; index += 1) {
          sum = add(sum, at(plain(seconds) - width / 2 + (width * index) / Math.max(samples - 1, 1)));
        }
        return div(sum, samples);
      },
      propertyGroup: (depth = 1) => {
        const group = groups[depth - 1] ?? fail("the property has no group " + depth + " above it");
        return hidden({}, { name: group.data.nm ?? "", propertyIndex: group.index });
      },
      propertyIndex: prop.ix ?? 1,
      name: prop.nm ?? "",
    };
  };
  const wrap = (id, frame, seed = { offset: 0 }) => {
    const value = valueAt(id, frame);
    const { prop } = owners.get(id);
    const box =
      typeof value === "string"
        ? new String(value)
        : typeof value === "number"
          ? !prop.x && keysOf(id).length === 0
            ? null
            : new Number(value)
          : Array.isArray(value)
            ? value.slice()
            : pathOf(value.flat);
    return box === null ? value : hidden(box, members(id, frame, seed));
  };
  hidden(Number.prototype, {
    get value() {
      return this.valueOf();
    },
    valueAtTime() {
      return this.valueOf();
    },
    velocityAtTime: () => 0,
    speedAtTime: () => 0,
    get velocity() {
      return 0;
    },
    get speed() {
      return 0;
    },
    get numKeys() {
      return 0;
    },
    loopIn() {
      return this.valueOf();
    },
    loopOut() {
      return this.valueOf();
    },
  });

  const read = (prop, frame, fallback, what) => {
    if (prop === undefined || prop === null) return fallback ?? fail(what + " is not in the animation");
    return typeof prop === "object" && prop.$id !== undefined ? wrap(prop.$id, frame) : prop;
  };
  const callable = (pick, extra = {}) => hidden((name) => pick(plain(name)), extra);
  const named = (list, name, what) => {
    const found =
      typeof name === "number"
        ? list[name - 1]
        : (list.find((entry) => entry.nm === name) ?? list.find((entry) => entry.mn === name));
    return found ?? fail(what + " " + JSON.stringify(name) + " is not in the animation");
  };

  const TRANSFORM = {
    anchorPoint: ["a", "Anchor Point", "ADBE Anchor Point"],
    position: ["p", "Position", "ADBE Position"],
    scale: ["s", "Scale", "ADBE Scale"],
    rotation: ["r", "Rotation", "Z Rotation", "ADBE Rotate Z", "zRotation", "rotationZ"],
    xRotation: ["rx", "X Rotation", "ADBE Rotate X", "rotationX"],
    yRotation: ["ry", "Y Rotation", "ADBE Rotate Y", "rotationY"],
    orientation: ["or", "Orientation", "ADBE Orientation"],
    opacity: ["o", "Opacity", "ADBE Opacity"],
    skew: ["sk", "Skew"],
    skewAxis: ["sa", "Skew Axis"],
    xPosition: ["p.x", "X Position", "ADBE Position_0"],
    yPosition: ["p.y", "Y Position", "ADBE Position_1"],
    zPosition: ["p.z", "Z Position", "ADBE Position_2"],
    startOpacity: ["so", "Start Opacity"],
    endOpacity: ["eo", "End Opacity"],
  };
  const DEFAULTS = { a: [0, 0, 0], p: [0, 0, 0], s: [100, 100, 100], r: 0, rx: 0, ry: 0, or: [0, 0, 0], o: 100, sk: 0, sa: 0 };
  const accessor = (table, get, extra) => {
    const group = callable((name) => {
      const entry = Object.entries(table).find(([key, [, ...names]]) => key === name || names.includes(name));
      return entry ? group[entry[0]] : fail("the property " + JSON.stringify(name) + " is not supported");
    }, extra);
    for (const [name, [key]] of Object.entries(table)) {
      Object.defineProperty(group, name, { get: () => get(key), configurable: true });
    }
    return group;
  };
  const transformOf = (ks, frame) =>
    accessor(TRANSFORM, (key) => {
      if (key === "r") return read(ks.r ?? ks.rz, frame, 0, key);
      if (key.startsWith("p.")) {
        const axis = key[2];
        return ks.p?.s === true ? read(ks.p[axis], frame, 0, key) : plain(read(ks.p, frame, [0, 0, 0], key))["xyz".indexOf(axis)] ?? 0;
      }
      if (key === "p" && ks.p?.s === true) {
        return ["x", "y", "z"].filter((axis) => ks.p[axis]).map((axis) => plain(read(ks.p[axis], frame, 0, key)));
      }
      return read(ks[key], frame, DEFAULTS[key], key);
    });

  const SHAPES = {
    rc: { size: ["s", "Size", "ADBE Vector Rect Size"], position: ["p", "Position", "ADBE Vector Rect Position"], roundness: ["r", "Roundness", "ADBE Vector Rect Roundness"] },
    el: { size: ["s", "Size", "ADBE Vector Ellipse Size"], position: ["p", "Position", "ADBE Vector Ellipse Position"] },
    sr: {
      points: ["pt", "Points", "ADBE Vector Star Points"],
      position: ["p", "Position", "ADBE Vector Star Position"],
      rotation: ["r", "Rotation", "ADBE Vector Star Rotation"],
      outerRadius: ["or", "Outer Radius", "ADBE Vector Star Outer Radius"],
      outerRoundness: ["os", "Outer Roundness", "ADBE Vector Star Outer Roundess"],
      innerRadius: ["ir", "Inner Radius", "ADBE Vector Star Inner Radius"],
      innerRoundness: ["is", "Inner Roundness", "ADBE Vector Star Inner Roundess"],
    },
    sh: { path: ["ks", "Path", "ADBE Vector Shape"] },
    fl: { color: ["c", "Color", "ADBE Vector Fill Color"], opacity: ["o", "Opacity", "ADBE Vector Fill Opacity"] },
    st: {
      color: ["c", "Color", "ADBE Vector Stroke Color"],
      opacity: ["o", "Opacity", "ADBE Vector Stroke Opacity"],
      strokeWidth: ["w", "Stroke Width", "ADBE Vector Stroke Width"],
    },
    gf: { startPoint: ["s", "Start Point"], endPoint: ["e", "End Point"], opacity: ["o", "Opacity"] },
    gs: { startPoint: ["s", "Start Point"], endPoint: ["e", "End Point"], opacity: ["o", "Opacity"], strokeWidth: ["w", "Stroke Width"] },
    tm: {
      start: ["s", "Start", "ADBE Vector Trim Start"],
      end: ["e", "End", "ADBE Vector Trim End"],
      offset: ["o", "Offset", "ADBE Vector Trim Offset"],
    },
    rd: { radius: ["r", "Radius", "ADBE Vector RoundCorner Radius"] },
    rp: { copies: ["c", "Copies", "ADBE Vector Repeater Copies"], offset: ["o", "Offset", "ADBE Vector Repeater Offset"] },
    pb: { amount: ["a", "Amount", "ADBE Vector PuckerBloat Amount"] },
    zz: { size: ["s", "Size", "ADBE Vector Zigzag Size"], ridges: ["r", "Ridges per segment", "ADBE Vector Zigzag Detail"] },
    op: { amount: ["a", "Amount", "ADBE Vector Offset Amount"] },
  };
  const CONTENTS = ["Contents", "ADBE Root Vectors Group", "ADBE Vectors Group", 2];
  const TRANSFORMS = ["Transform", "transform", "ADBE Transform Group", "ADBE Vector Transform Group"];
  const contentsOf = (list, frame) => {
    const drawn = list.filter((shape) => shape.ty !== "tr");
    const pick = (name) => shapeOf(named(drawn, plain(name), "the shape"), frame, drawn);
    return callable(pick, { numProperties: drawn.length });
  };
  const shapeOf = (shape, frame, siblings) => {
    const extra = { name: shape.nm ?? "", propertyIndex: siblings.indexOf(shape) + 1 };
    if (shape.ty !== "gr") return accessor(SHAPES[shape.ty] ?? {}, (key) => read(shape[key], frame, undefined, key), extra);
    const content = contentsOf(shape.it, frame);
    const transform = transformOf(shape.it.find((item) => item.ty === "tr") ?? {}, frame);
    const pick = (name) => (CONTENTS.includes(name) ? content : TRANSFORMS.includes(name) ? transform : content(name));
    return callable(pick, { ...extra, content, transform });
  };

  const LAYER_CONTROL = 10;
  const GROUP_TYPES = 5;
  const effectOf = (effect, layer, comp, frame) => {
    const parameter = (name) => {
      const found =
        typeof name === "number"
          ? effect.ef[name - 1]
          : (effect.ef.find((entry) => entry.nm === name) ?? effect.ef.find((entry) => entry.mn === name));
      const entry = found ?? fail("the effect " + JSON.stringify(effect.nm) + " has no value " + JSON.stringify(name));
      if (entry.ty === GROUP_TYPES && entry.ef) return effectOf(entry, layer, comp, frame);
      const value = read(entry.v, frame, undefined, "the value " + JSON.stringify(name));
      return entry.ty === LAYER_CONTROL ? layerByIndex(comp, plain(value), frame) : value;
    };
    return callable(parameter, { name: effect.nm ?? "", param: parameter, active: effect.en !== 0 });
  };
  const MASKS = {
    maskPath: ["pt", "Mask Path", "ADBE Mask Shape"],
    maskOpacity: ["o", "Mask Opacity", "ADBE Mask Opacity"],
    maskExpansion: ["x", "Mask Expansion", "ADBE Mask Offset"],
    maskFeather: ["f", "Mask Feather", "ADBE Mask Feather"],
  };

  const IDENTITY4 = [
    [1, 0, 0, 0],
    [0, 1, 0, 0],
    [0, 0, 1, 0],
    [0, 0, 0, 1],
  ];
  const mul4 = (a, b) =>
    a.map((row) => [0, 1, 2, 3].map((col) => row[0] * b[0][col] + row[1] * b[1][col] + row[2] * b[2][col] + row[3] * b[3][col]));
  const translation4 = ([x, y, z]) => [
    [1, 0, 0, x],
    [0, 1, 0, y],
    [0, 0, 1, z],
    [0, 0, 0, 1],
  ];
  const turn4 = (axis, degrees) => {
    const rad = (degrees * Math.PI) / 180;
    const [sin, cos] = [Math.sin(rad), Math.cos(rad)];
    const [first, second] = [[1, 2], [2, 0], [0, 1]][axis];
    const m = IDENTITY4.map((r) => r.slice());
    m[first][first] = cos;
    m[first][second] = -sin;
    m[second][first] = sin;
    m[second][second] = cos;
    return m;
  };
  const turns4 = ([x, y, z]) => mul4(mul4(turn4(0, x), turn4(1, y)), turn4(2, z));
  const flat4 = ([a, b, c, d, e, f]) => [
    [a, c, 0, e],
    [b, d, 0, f],
    [0, 0, 1, 0],
    [0, 0, 0, 1],
  ];
  const skew2 = (skew, axis) => {
    if (!skew) return [1, 0, 0, 1, 0, 0];
    const [a, t] = [(-axis * Math.PI) / 180, Math.tan((Math.max(-85, Math.min(85, skew)) * Math.PI) / 180)];
    const [cos, sin] = [Math.cos(a), Math.sin(a)];
    return [1 + cos * sin * t, sin * sin * t, -cos * cos * t, 1 - cos * sin * t, 0, 0];
  };
  const inv4 = (m) => {
    const left = m.map((r) => r.slice());
    const right = IDENTITY4.map((r) => r.slice());
    for (let col = 0; col < 4; col += 1) {
      let pivot = col;
      for (let row = col + 1; row < 4; row += 1) {
        if (Math.abs(left[row][col]) > Math.abs(left[pivot][col])) pivot = row;
      }
      if (Math.abs(left[pivot][col]) < 1e-12) fail("the layer has no size, so a point cannot be converted into it");
      [left[col], left[pivot]] = [left[pivot], left[col]];
      [right[col], right[pivot]] = [right[pivot], right[col]];
      const scale = 1 / left[col][col];
      for (let i = 0; i < 4; i += 1) {
        left[col][i] *= scale;
        right[col][i] *= scale;
      }
      for (let row = 0; row < 4; row += 1) {
        if (row === col) continue;
        const factor = left[row][col];
        for (let i = 0; i < 4; i += 1) {
          left[row][i] -= factor * left[col][i];
          right[row][i] -= factor * right[col][i];
        }
      }
    }
    return right;
  };
  const triple = (value, fallback) => {
    const list = Array.isArray(value) ? value : [value];
    return [list[0] ?? fallback, list[1] ?? fallback, list[2] ?? fallback];
  };
  const layerByIndex = (comp, index, frame) => {
    const data = comp.data.layers.find((layer) => layer.ind === index);
    return data ? layerOf(data, comp, frame) : fail("the composition has no layer " + index);
  };
  const localMatrix = (layer, frame) => {
    const inSpace = layer.ddd === 1;
    const transform = transformOf(layer.ks ?? {}, frame);
    const a = triple(plain(transform.anchorPoint), 0);
    const p = triple(plain(transform.position), 0);
    const rawScale = plain(transform.scale);
    const even = Array.isArray(rawScale) ? (rawScale[0] ?? 100) : rawScale;
    const s = Array.isArray(rawScale) ? [even, rawScale[1] ?? even, rawScale[2] ?? 100] : [even, even, 100];
    let rz = plain(transform.rotation) ?? 0;
    let rx = plain(transform.xRotation) ?? 0;
    let ry = plain(transform.yRotation) ?? 0;
    let orientation = triple(plain(transform.orientation), 0);
    if (layer.ao === 1) {
      const step = 0.01;
      const before = triple(plain(transformOf(layer.ks ?? {}, frame - step).position), 0);
      const after = triple(plain(transformOf(layer.ks ?? {}, frame + step).position), 0);
      const [dx, dy] = [after[0] - before[0], after[1] - before[1]];
      if (Math.abs(dx) + Math.abs(dy) > 1e-12) rz += (Math.atan2(dy, dx) * 180) / Math.PI;
    }
    if (!inSpace) {
      p[2] = 0;
      a[2] = 0;
      s[2] = 100;
      rx = 0;
      ry = 0;
      orientation = [0, 0, 0];
    }
    const stretch = [
      [s[0] / 100, 0, 0, 0],
      [0, s[1] / 100, 0, 0],
      [0, 0, s[2] / 100, 0],
      [0, 0, 0, 1],
    ];
    const skew = flat4(skew2(plain(transform.skew) ?? 0, plain(transform.skewAxis) ?? 0));
    let m = translation4(p);
    m = mul4(m, turns4(orientation));
    m = mul4(m, turns4([rx, ry, rz]));
    m = mul4(m, skew);
    m = mul4(m, stretch);
    return mul4(m, translation4([-a[0], -a[1], -a[2]]));
  };
  const worldMatrix = (layer, comp, frame, depth = 0) => {
    if (depth > 64) fail("the parent layers form a loop");
    const own = localMatrix(layer, frame);
    const parent = comp.data.layers.find((other) => other.ind === layer.parent);
    if (layer.parent === undefined || layer.parent === null || !parent) return own;
    return mul4(worldMatrix(parent, comp, frame, depth + 1), own);
  };
  const has3dAncestor = (layer, comp, depth = 0) => {
    if (layer.ddd === 1) return true;
    if (depth > 64 || layer.parent === undefined || layer.parent === null) return false;
    const parent = comp.data.layers.find((other) => other.ind === layer.parent);
    return parent ? has3dAncestor(parent, comp, depth + 1) : false;
  };
  const cameraViewMatrix = (comp, frame) => {
    if (!comp.data.layers.some((entry) => entry.ddd === 1)) return null;
    const [w, h] = [comp.width ?? root.w, comp.height ?? root.h];
    const cam = comp.data.layers.find((entry) => entry.ty === 13 && entry.hd !== true && frame >= (entry.ip ?? 0) && frame < (entry.op ?? Infinity));
    let camMat;
    let zoom;
    if (cam) {
      const t = transformOf(cam.ks ?? {}, frame);
      const pos = triple(plain(t.position), 0);
      let look = IDENTITY4;
      if (cam.ks?.a !== undefined) {
        const target = triple(plain(t.anchorPoint), 0);
        const [dx, dy, dz] = [target[0] - pos[0], target[1] - pos[1], target[2] - pos[2]];
        const yaw = (Math.atan2(dx, dz) * 180) / Math.PI;
        const pitch = (Math.atan2(-dy, Math.hypot(dx, dz)) * 180) / Math.PI;
        look = mul4(turn4(1, yaw), turn4(0, pitch));
      }
      const orient = triple(plain(t.orientation), 0);
      const rot = [plain(t.xRotation) ?? 0, plain(t.yRotation) ?? 0, plain(t.rotation) ?? 0];
      camMat = mul4(mul4(mul4(translation4(pos), look), turns4(orient)), turns4(rot));
      if (cam.parent !== undefined && cam.parent !== null) {
        const parent = comp.data.layers.find((other) => other.ind === cam.parent);
        if (parent) camMat = mul4(worldMatrix(parent, comp, frame), camMat);
      }
      zoom = plain(read(cam.pe, frame, 0, "pe"));
      if (!(zoom > 0)) fail("the camera has no zoom");
    } else {
      zoom = Math.hypot(w, h);
      camMat = translation4([w / 2, h / 2, -zoom]);
    }
    const [cx, cy] = [w / 2, h / 2];
    const proj = [
      [1, 0, cx / zoom, 0],
      [0, 1, cy / zoom, 0],
      [0, 0, 1, -zoom],
      [0, 0, 1 / zoom, 0],
    ];
    return mul4(proj, inv4(camMat));
  };
  const linear4 = (m) => [
    [m[0][0], m[0][1], m[0][2], 0],
    [m[1][0], m[1][1], m[1][2], 0],
    [m[2][0], m[2][1], m[2][2], 0],
    [0, 0, 0, 1],
  ];
  const projectPoint = (m, point, isPoint, keep3d, perspective) => {
    const raw = plain(point);
    const [x, y, z = 0] = raw;
    const w = isPoint ? 1 : 0;
    const rx = m[0][0] * x + m[0][1] * y + m[0][2] * z + m[0][3] * w;
    const ry = m[1][0] * x + m[1][1] * y + m[1][2] * z + m[1][3] * w;
    const rz = m[2][0] * x + m[2][1] * y + m[2][2] * z + m[2][3] * w;
    const rw = m[3][0] * x + m[3][1] * y + m[3][2] * z + m[3][3] * w;
    const [ox, oy, oz] = perspective && isPoint && Math.abs(rw) > 1e-12 ? [rx / rw, ry / rw, rz / rw] : [rx, ry, rz];
    return keep3d || raw.length >= 3 ? [ox, oy, oz, ...raw.slice(3)] : [ox, oy];
  };
  const onto = (m, point, isPoint, keep3d, perspective) => projectPoint(m, point, isPoint, keep3d, perspective);
  const from = (m, point, isPoint, keep3d, perspective) => {
    const raw = plain(point);
    if (!isPoint) return projectPoint(inv4(linear4(m)), raw, false, keep3d, false);
    if (perspective && raw.length < 3) {
      const [x, y] = raw;
      const a00 = m[0][0] - x * m[3][0];
      const a01 = m[0][1] - x * m[3][1];
      const b0 = x * m[3][3] - m[0][3];
      const a10 = m[1][0] - y * m[3][0];
      const a11 = m[1][1] - y * m[3][1];
      const b1 = y * m[3][3] - m[1][3];
      const det2 = a00 * a11 - a01 * a10;
      if (Math.abs(det2) > 1e-12) {
        const lx = (b0 * a11 - a01 * b1) / det2;
        const ly = (a00 * b1 - b0 * a10) / det2;
        return keep3d ? [lx, ly, 0] : [lx, ly];
      }
    }
    const inv = inv4(m);
    if (perspective) {
      const [x, y, z = 0] = raw;
      const denom = inv[3][0] * x + inv[3][1] * y + inv[3][2] * z + inv[3][3];
      if (Math.abs(denom) > 1e-12) return projectPoint(inv, [x, y, z], true, keep3d, true);
    }
    return projectPoint(inv, raw, true, keep3d, false);
  };
  const layerOf = (data, comp, frame) => {
    const transform = transformOf(data.ks ?? {}, frame);
    const effects = data.ef ?? [];
    const effect = (name) => effectOf(named(effects, plain(name), "the effect"), data, comp, frame);
    const mask = (name) => accessor(MASKS, (key) => read(named(data.masksProperties ?? [], plain(name), "the mask")[key], frame, 0, key));
    const content = contentsOf(data.shapes ?? [], frame);
    const moment = (seconds) => (seconds === undefined ? frame : plain(seconds) * fps);
    const keep3d = has3dAncestor(data, comp);
    const convertWorld = (direction, isPoint) => (point, seconds) => {
      const when = moment(seconds);
      return direction(worldMatrix(data, comp, when), point, isPoint, keep3d, false);
    };
    const convertComp = (direction, isPoint) => (point, seconds) => {
      const when = moment(seconds);
      const world = worldMatrix(data, comp, when);
      const view = cameraViewMatrix(comp, when);
      return direction(view ? mul4(view, world) : world, point, isPoint, keep3d, Boolean(view));
    };
    const size = (whole, solid) => data[whole] ?? data[solid] ?? comp.data[whole];
    const pick = (name) => {
      if (CONTENTS.includes(name)) return content;
      if (TRANSFORMS.includes(name) || name === 1 || name === 6) return transform;
      if (["Effects", "effects", "ADBE Effect Parade", 4].includes(name)) return callable(effect, { numProperties: effects.length });
      if (["Masks", "ADBE Mask Parade"].includes(name)) return mask;
      if (["Text", "ADBE Text Properties"].includes(name)) return layer.text;
      return fail("the layer group " + JSON.stringify(name) + " is not supported");
    };
    const layer = callable(pick, {
      name: data.nm ?? "",
      index: data.ind,
      inPoint: data.ip / fps,
      outPoint: data.op / fps,
      startTime: (data.st ?? 0) / fps,
      width: size("w", "sw"),
      height: size("h", "sh"),
      source: { width: size("w", "sw"), height: size("h", "sh") },
      hasVideo: true,
      enabled: data.hd !== true,
      active: data.hd !== true && frame >= data.ip && frame < data.op,
      hasParent: data.parent !== undefined && data.parent !== null,
      get parent() {
        return layerByIndex(comp, data.parent, frame);
      },
      get text() {
        const sourceText = () => read(data.t?.d, frame, undefined, "the text");
        return accessor({ sourceText: ["d", "Source Text", "ADBE Text Document"] }, sourceText);
      },
      get timeRemap() {
        return read(data.tm, frame, undefined, "the time remap");
      },
      transform,
      effect,
      mask,
      content,
      toComp: convertComp(onto, true),
      fromComp: convertComp(from, true),
      toWorld: convertWorld(onto, true),
      fromWorld: convertWorld(from, true),
      toCompVec: convertComp(onto, false),
      fromCompVec: convertComp(from, false),
      toWorldVec: convertWorld(onto, false),
      fromWorldVec: convertWorld(from, false),
    });
    for (const name of Object.keys(TRANSFORM)) {
      Object.defineProperty(layer, name, { get: () => transform[name], configurable: true });
    }
    return layer;
  };
  const markerOf = (list, index) => {
    const marker = list[index] ?? fail("the composition has no marker " + (index + 1));
    return { time: marker.tm / fps, duration: (marker.dr ?? 0) / fps, comment: marker.cm ?? "", index: index + 1 };
  };
  const compAt = (comp, frame) => {
    const layer = (name, step) => {
      const wanted = plain(name);
      if (typeof wanted === "function") return layerByIndex(comp, wanted.index + step, frame);
      if (typeof wanted === "number") return layerByIndex(comp, wanted, frame);
      return layerOf(named(comp.data.layers, wanted, "the layer"), comp, frame);
    };
    const markers = comp === rootComp ? (root.markers ?? []) : [];
    const length = comp === rootComp ? (root.op - (root.ip ?? 0)) / fps : Math.max(...comp.data.layers.map((entry) => entry.op)) / fps;
    return callable(layer, {
      layer,
      name: comp.name,
      width: comp.data.w ?? root.w,
      height: comp.data.h ?? root.h,
      duration: length,
      frameDuration: 1 / fps,
      numLayers: comp.data.layers.length,
      displayStartTime: 0,
      marker: {
        numKeys: markers.length,
        key: (name) => markerOf(markers, typeof name === "number" ? name - 1 : markers.findIndex((marker) => marker.cm === name)),
        nearestKey: (seconds) =>
          markerOf(markers, markers.reduce((best, marker, index) => (Math.abs(marker.tm / fps - seconds) < Math.abs(markers[best].tm / fps - seconds) ? index : best), 0)),
      },
    });
  };

  const library = {
    add, sub, mul, div, mod, clamp, createPath, rgbToHsl, hslToRgb,
    $bm_sum: add, sum: add, $bm_sub: sub, $bm_mul: mul, $bm_div: div, $bm_mod: mod, $bm_neg: neg,
    linear: blend((progress) => progress),
    ease: blend(bezier(0.33, 0, 0.667, 1)),
    easeOut: blend(bezier(0.167, 0.167, 0.667, 1)),
    easeIn: blend(bezier(0.333, 0, 0.833, 0.833)),
    length: vectorLength,
    normalize: (value) => div(value, vectorLength(value) || 1),
    dot: (a, b) => plain(zip(a, b, (x, y) => x * y)).reduce((sum, entry) => sum + entry, 0),
    cross: (a, b) => {
      const [[x, y, z = 0], [u, v, w = 0]] = [plain(a), plain(b)];
      return [y * w - z * v, z * u - x * w, x * v - y * u];
    },
    degreesToRadians: (value) => (value * Math.PI) / 180,
    radiansToDegrees: (value) => (value * 180) / Math.PI,
    degrees_to_radians: (value) => (value * Math.PI) / 180,
    radians_to_degrees: (value) => (value * 180) / Math.PI,
    hexToRgb: (text) => {
      const digits = text.replace("#", "");
      return [0, 2, 4].map((at) => parseInt(digits.slice(at, at + 2), 16) / 255).concat(1);
    },
    framesToTime: (frames, rate = fps) => plain(frames) / rate,
    noise: (at) => noise(1, Array.isArray(plain(at)) ? plain(at).reduce((sum, entry, axis) => sum + entry * (axis * 57 + 1), 0) : plain(at)),
    lookAt: (origin, target) => {
      const [dx, dy, dz] = [0, 1, 2].map((axis) => (plain(target)[axis] ?? 0) - (plain(origin)[axis] ?? 0));
      return [(Math.atan2(-dy, Math.hypot(dx, dz)) * 180) / Math.PI, (Math.atan2(dx, dz) * 180) / Math.PI, 0];
    },
    $bm_isInstanceOfArray: Array.isArray,
  };
  const defineShadowable = (target, key, get) => {
    Object.defineProperty(target, key, {
      get,
      set(value) {
        Object.defineProperty(this, key, { value, writable: true, configurable: true });
      },
      configurable: true,
    });
  };
  const shadowable = (members) => {
    const scope = {};
    for (const [key, member] of Object.entries(Object.getOwnPropertyDescriptors(members))) {
      defineShadowable(scope, key, member.get ?? (() => member.value));
    }
    return scope;
  };
  Object.values(library).forEach(Object.freeze);
  const shared = shadowable(library);
  const OWN = ["valueAtTime", "velocityAtTime", "speedAtTime", "velocity", "speed", "numKeys", "key", "nearestKey", "loopIn", "loopOut", "loopInDuration", "loopOutDuration", "wiggle", "smooth", "propertyGroup"];
  const LAYER = ["index", "inPoint", "outPoint", "startTime", "width", "height", "source", "parent", "hasParent", "text", "transform", "effect", "mask", "content", "toComp", "fromComp", "toWorld", "fromWorld", "toCompVec", "fromCompVec", "toWorldVec", "fromWorldVec", ...Object.keys(TRANSFORM)];

  const scopeStates = new WeakMap();
  const nextRandom = (state) => {
    state.seed.drawn += 1;
    const moment = state.seed.timeless ? 0 : Math.round(state.frame * 1000);
    return hash(
      Math.imul(state.id + 1, 104729) ^
        Math.imul(state.seed.offset + 1, 1299709) ^
        Math.imul(moment + 1, 15485863) ^
        Math.imul(state.seed.drawn, 32452843),
    );
  };
  const spread = (draw) => (low, high) => {
    const [from, to] = low === undefined ? [0, 1] : high === undefined ? [mul(low, 0), plain(low)] : [plain(low), plain(high)];
    const between = (a, b) => a + (b - a) * draw();
    return Array.isArray(from) || Array.isArray(to) ? zip(from, to, between) : between(from, to);
  };
  const scopeProto = Object.create(shared);
  defineShadowable(scopeProto, "time", function () {
    const s = scopeStates.get(this);
    return s ? s.frame / fps : undefined;
  });
  defineShadowable(scopeProto, "value", function () {
    const s = scopeStates.get(this);
    return s ? rawAt(s.id, s.frame) : undefined;
  });
  defineShadowable(scopeProto, "thisProperty", function () {
    const s = scopeStates.get(this);
    return s ? wrap(s.id, s.frame, s.seed) : undefined;
  });
  defineShadowable(scopeProto, "thisLayer", function () {
    const s = scopeStates.get(this);
    return s ? layerOf(s.layer, s.comp, s.frame) : undefined;
  });
  defineShadowable(scopeProto, "thisComp", function () {
    const s = scopeStates.get(this);
    return s ? compAt(s.comp, s.frame) : undefined;
  });
  defineShadowable(scopeProto, "$bm_transform", function () {
    const s = scopeStates.get(this);
    return s ? layerOf(s.layer, s.comp, s.frame).transform : undefined;
  });
  defineShadowable(scopeProto, "comp", function () {
    const s = scopeStates.get(this);
    if (!s) return undefined;
    return (name) => {
      const found = [...comps.values()].find((entry) => entry.name === plain(name));
      return found ? compAt(found, s.frame) : fail("the composition " + JSON.stringify(plain(name)) + " is not in the animation");
    };
  });
  defineShadowable(scopeProto, "name", function () {
    const s = scopeStates.get(this);
    return s ? (s.prop.nm ?? s.layer.nm ?? "") : undefined;
  });
  defineShadowable(scopeProto, "posterizeTime", function () {
    const s = scopeStates.get(this);
    if (!s) return undefined;
    return (rate) => {
      s.frame = (Math.floor((s.frame / fps) * plain(rate)) / plain(rate)) * fps;
      return s.frame / fps;
    };
  });
  defineShadowable(scopeProto, "timeToFrames", function () {
    const s = scopeStates.get(this);
    if (!s) return undefined;
    return (seconds = s.frame / fps, rate = fps) => Math.floor(plain(seconds) * rate + 1e-9);
  });
  defineShadowable(scopeProto, "seedRandom", function () {
    const s = scopeStates.get(this);
    if (!s) return undefined;
    return (offset, timeless = false) => {
      [s.seed.offset, s.seed.timeless, s.seed.drawn] = [plain(offset), timeless, 0];
    };
  });
  defineShadowable(scopeProto, "random", function () {
    const s = scopeStates.get(this);
    return s ? spread(() => nextRandom(s)) : undefined;
  });
  defineShadowable(scopeProto, "gaussRandom", function () {
    const s = scopeStates.get(this);
    return s ? spread(() => (nextRandom(s) + nextRandom(s) + nextRandom(s) + nextRandom(s) + nextRandom(s) + nextRandom(s)) / 6) : undefined;
  });
  defineShadowable(scopeProto, "$bm_rt", () => undefined);
  for (const name of OWN) {
    defineShadowable(scopeProto, name, function () {
      const s = scopeStates.get(this);
      return s ? members(s.id, s.frame, s.seed)[name] : undefined;
    });
  }
  for (const name of LAYER) {
    defineShadowable(scopeProto, name, function () {
      const s = scopeStates.get(this);
      return s ? layerOf(s.layer, s.comp, s.frame)[name] : undefined;
    });
  }
  const textScopeProto = Object.create(scopeProto);
  for (const key of ["textIndex", "textTotal", "selectorValue"]) {
    defineShadowable(textScopeProto, key, function () {
      const s = scopeStates.get(this);
      return s ? s.extra[key] : undefined;
    });
  }

  const scopeOf = (id, startFrame, extra) => {
    const { prop, layer, comp } = owners.get(id);
    const scope = Object.create(extra.selectorValue === undefined ? scopeProto : textScopeProto);
    scopeStates.set(scope, { id, frame: startFrame, seed: { offset: 0, timeless: false, drawn: 0 }, prop, layer, comp, extra });
    return scope;
  };

  const compile = (id, source) => {
    if (!compiled.has(id)) {
      const keepsResult = /\$bm_rt\b/.test(source);
      let fn;
      if (keepsResult) {
        fn = new Function("$scope", "with ($scope) { " + source + "\n}");
      } else {
        const expr = source.replace(/;\s*$/, "");
        if (expr.trim().length > 0 && !/^\s*(?:\{|(?:async\s+)?function\b|class\b)/.test(expr)) {
          try {
            fn = new Function("$scope", "with ($scope) { return (\n" + expr + "\n);\n}");
          } catch (_) {
            fn = null;
          }
        }
        if (!fn) {
          fn = new Function("$scope", "with ($scope) { return eval(" + JSON.stringify(source) + ")\n}");
        }
      }
      compiled.set(id, { keepsResult, body: frozen(fn) });
    }
    return compiled.get(id);
  };
  const baseline = new Set();
  const takeGlobals = () => {
    const taken = [];
    for (const key of Object.getOwnPropertyNames(globalThis)) {
      if (baseline.has(key)) continue;
      taken.push([key, globalThis[key]]);
      delete globalThis[key];
    }
    return taken;
  };
  const checked = (value, id, frame) => {
    const { prop } = owners.get(id);
    const result = plain(value);
    if (prop.$kind === "text") {
      if (typeof result === "string" || typeof result === "number") return String(result);
      return fail("it gives no text");
    }
    if (prop.$kind === "path") return Array.isArray(result?.flat) ? Object.freeze(pathOf(result.flat)) : fail("it gives no path");
    const list = Array.isArray(result) ? result : [result];
    if (list.length === 0 || !list.every((entry) => typeof entry === "number" && Number.isFinite(entry))) {
      return fail("it gives " + (typeof result === "function" ? "a function" : String(JSON.stringify(result))) + ", not a number");
    }
    const raw = rawAt(id, frame);
    if (!Array.isArray(raw)) return list[0];
    if (!Array.isArray(result)) return fail("it gives one number, and the property needs " + raw.length);
    return list.concat(raw.slice(list.length));
  };
  const run = (id, frame, extra) => {
    const outer = takeGlobals();
    active.add(id);
    try {
      const { keepsResult, body } = compile(id, owners.get(id).prop.x);
      const scope = scopeOf(id, frame, extra);
      const result = body(scope);
      const value = keepsResult ? scope.$bm_rt : result;
      return extra.selectorValue === undefined ? checked(value, id, frame) : plain(value);
    } finally {
      active.delete(id);
      takeGlobals();
      for (const [key, value] of outer) globalThis[key] = value;
    }
  };

  Math.random = () => fail("Math.random gives a different picture every time: use random()");
  const metered = (owner, sizeOf) => {
    for (const [name, member] of Object.entries(Object.getOwnPropertyDescriptors(owner))) {
      const native = member.value;
      if (name === "constructor" || typeof native !== "function") continue;
      const method = function (...values) {
        const size = sizeOf(this, values);
        if (size > FREE_LENGTH) charge(size);
        return Reflect.apply(native, this, values);
      };
      Object.defineProperty(owner, name, { ...member, value: method });
    }
  };
  const lengthOf = (target) => (target === undefined || target === null ? 0 : Number(target.length) || 0);
  const lengthOfText = (text) => (typeof text === "string" ? text.length : 0);
  metered(Array.prototype, lengthOf);
  metered(Object.getPrototypeOf(Uint8Array.prototype), lengthOf);
  metered(String.prototype, (text, [other]) => lengthOf(text) * Math.max(lengthOfText(other), 1));
  metered(RegExp.prototype, (_, [text]) => lengthOfText(text));
  metered(JSON, (_, [text]) => lengthOfText(text));

  const frozen = (start) => {
    const waiting = [start];
    while (waiting.length > 0) {
      const target = waiting.pop();
      const isObject = (typeof target === "object" && target !== null) || typeof target === "function";
      if (!isObject || Object.isFrozen(target)) continue;
      Object.freeze(target);
      waiting.push(Object.getPrototypeOf(target));
      for (const key of Reflect.ownKeys(target)) {
        const { value, get, set } = Object.getOwnPropertyDescriptor(target, key);
        waiting.push(value, get, set);
      }
    }
    return start;
  };
  const iterators = [[], "", new Map(), new Set()].map((list) => list[Symbol.iterator]());
  const hiddenKinds = [function* () {}, async function () {}, async function* () {}, "".matchAll(/a/g), Iterator.from({ next() {} })];
  [...iterators, iterators[0].map((entry) => entry), ...hiddenKinds, shared, scopeProto, textScopeProto].forEach(frozen);
  for (const key of Object.getOwnPropertyNames(globalThis)) {
    if (key !== "globalThis") frozen(globalThis[key]);
    baseline.add(key);
    if (Object.getOwnPropertyDescriptor(globalThis, key).writable) {
      Object.defineProperty(globalThis, key, { writable: false, configurable: false });
    }
  }

  return (id, frame, textIndex, textTotal, selectorValue) => {
    active.clear();
    if (textTotal >= 0) {
      const value = run(id, frame, { textIndex, textTotal, selectorValue });
      const list = Array.isArray(value) ? value : [value];
      return list.length > 0 && list.every(Number.isFinite) ? list : fail("it gives no number");
    }
    const value = valueAt(id, frame);
    if (typeof value === "string") return value;
    if (Array.isArray(value)) return value;
    return typeof value === "number" ? [value] : value.flat;
  };
});
