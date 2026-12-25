export const GL_TRANSITIONS = {
  Accordion: {
    author: "gre",
    licence: "MIT",
    params: {
      pleats: { kind: "integer", value: 4, min: 1, max: 12 },
      direction: { kind: "vector", value: [-1, 0] },
      shading: { kind: "number", value: 0.7, min: 0, max: 1 },
      perspective: { kind: "number", value: 1.5, min: 0, max: 3 },
      backColor: { kind: "color", value: [0, 0, 0, 1] },
    },
    source: `// Accordion — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Accordion.glsl
// Author: gre
// License: MIT
// Description: The outgoing image folds up like a pleated paper toward one side while the incoming one unfolds out of the other, both in 3D with lit and shadowed pleats
struct Uniforms {
pleats: i32,
direction: vec2<f32>,
shading: f32,
perspective: f32,
backColor: vec4<f32>,
}
fn panelLight(c: ptr<function, f32>, s: ptr<function, f32>, facing: ptr<function, f32>) -> f32 {
var lambert: f32;
let _e37 = (*c);
let _e39 = (*facing);
let _e40 = (*s);
lambert = (((_e37 * 0.835f) + ((_e39 * _e40) * 0.55f)) / 0.835f);
let _e45 = lambert;
let _e48 = uniforms.shading;
return mix(1f, clamp(_e45, 0.08f, 1.25f), _e48);
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e35 = (*uv)[0u];
let _e37 = (*uv)[1u];
let _e40 = gl_from(vec2<f32>(_e35, (1f - _e37)));
return _e40;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e35 = (*uv_1)[0u];
let _e37 = (*uv_1)[1u];
let _e40 = gl_to(vec2<f32>(_e35, (1f - _e37)));
return _e40;
}
fn pleated(f: ptr<function, f32>, c_1: ptr<function, f32>, len: ptr<function, f32>, b: ptr<function, f32>, bLen: ptr<function, f32>, incoming: ptr<function, bool>, flipA: ptr<function, bool>, vertical: ptr<function, bool>) -> vec4<f32> {
var m: f32;
var local: i32;
var s_1: f32;
var u: f32;
var panel: f32;
var fu: f32;
var tri: f32;
var panelLen: f32;
var z: f32;
var scale: f32;
var bb: f32;
var edge: f32;
var cover: f32;
var a: f32;
var local_1: f32;
var st: vec2<f32>;
var local_2: vec2<f32>;
var img: vec4<f32>;
var local_3: vec4<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
var facing_1: f32;
var toEdge: f32;
var k: f32;
var light: f32;
var param_2: f32;
var param_3: f32;
var param_4: f32;
var param_5: f32;
var param_6: f32;
var param_7: f32;
var valley: f32;
let _e74 = uniforms.pleats;
if (_e74 > 1i) {
let _e77 = uniforms.pleats;
local = _e77;
} else {
local = 1i;
}
let _e78 = local;
m = (2f * f32(_e78));
let _e81 = (*c_1);
let _e82 = (*c_1);
s_1 = sqrt(max((1f - (_e81 * _e82)), 0f));
let _e87 = (*f);
let _e88 = m;
u = (_e87 * _e88);
let _e90 = u;
let _e92 = m;
panel = min(floor(_e90), (_e92 - 1f));
let _e95 = u;
let _e96 = panel;
fu = (_e95 - _e96);
let _e98 = u;
tri = (1f - abs(((_e98 - (floor((_e98 / 2f)) * 2f)) - 1f)));
let _e106 = (*len);
let _e107 = m;
panelLen = (_e106 / _e107);
let _e109 = panelLen;
let _e110 = s_1;
let _e112 = tri;
z = ((_e109 * _e110) * (1f - _e112));
let _e116 = uniforms.perspective;
let _e117 = z;
scale = (1f / (1f + (_e116 * _e117)));
let _e121 = (*b);
let _e122 = (*bLen);
let _e125 = scale;
let _e127 = (*bLen);
bb = ((((_e121 - (0.5f * _e122)) / _e125) / _e127) + 0.5f);
let _e130 = s_1;
let _e132 = (*c_1);
edge = ((0.0015f * min(1f, ((20f * _e130) * _e132))) + 0.000001f);
let _e137 = bb;
let _e138 = bb;
let _e141 = (*bLen);
let _e143 = scale;
let _e145 = edge;
cover = clamp((((min(_e137, (1f - _e138)) * _e141) * _e143) / _e145), 0f, 1f);
let _e148 = (*flipA);
if _e148 {
let _e149 = (*f);
local_1 = (1f - _e149);
} else {
let _e151 = (*f);
local_1 = _e151;
}
let _e152 = local_1;
a = _e152;
let _e153 = (*vertical);
if _e153 {
let _e154 = bb;
let _e155 = a;
local_2 = vec2<f32>(_e154, _e155);
} else {
let _e157 = a;
let _e158 = bb;
local_2 = vec2<f32>(_e157, _e158);
}
let _e160 = local_2;
st = clamp(_e160, vec2(0f), vec2(1f));
let _e164 = (*incoming);
if _e164 {
let _e165 = st;
param = _e165;
let _e166 = getToColor((&param));
local_3 = _e166;
} else {
let _e167 = st;
param_1 = _e167;
let _e168 = getFromColor((&param_1));
local_3 = _e168;
}
let _e169 = local_3;
img = _e169;
let _e170 = panel;
facing_1 = select(-1f, 1f, ((_e170 - (floor((_e170 / 2f)) * 2f)) < 0.5f));
let _e177 = fu;
let _e178 = fu;
let _e181 = panelLen;
let _e183 = (*c_1);
toEdge = ((min(_e177, (1f - _e178)) * _e181) * _e183);
let _e185 = toEdge;
k = (0.5f + (0.5f * clamp((_e185 / 0.0015f), 0f, 1f)));
let _e190 = facing_1;
let _e192 = (*c_1);
param_2 = _e192;
let _e193 = s_1;
param_3 = _e193;
param_4 = -(_e190);
let _e194 = panelLight((&param_2), (&param_3), (&param_4));
let _e195 = (*c_1);
param_5 = _e195;
let _e196 = s_1;
param_6 = _e196;
let _e197 = facing_1;
param_7 = _e197;
let _e198 = panelLight((&param_5), (&param_6), (&param_7));
let _e199 = k;
light = mix(_e194, _e198, _e199);
let _e201 = tri;
valley = (1f - _e201);
let _e204 = uniforms.shading;
let _e206 = s_1;
let _e208 = valley;
let _e210 = valley;
let _e213 = light;
light = (_e213 * (1f - ((((0.4f * _e204) * _e206) * _e208) * _e210)));
let _e216 = uniforms.backColor;
let _e217 = img;
let _e219 = light;
let _e220 = (_e217.xyz * _e219);
let _e222 = img[3u];
let _e227 = cover;
return mix(_e216, vec4<f32>(_e220.x, _e220.y, _e220.z, _e222), vec4(_e227));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var vertical_1: bool;
var positive: bool;
var local_4: bool;
var a_1: f32;
var local_5: f32;
var b_1: f32;
var local_6: f32;
var len_1: f32;
var local_7: f32;
var bLen_1: f32;
var local_8: f32;
var p: f32;
var e: f32;
var cFrom: f32;
var cTo: f32;
var param_8: f32;
var param_9: f32;
var param_10: f32;
var param_11: f32;
var param_12: f32;
var param_13: bool;
var param_14: bool;
var param_15: bool;
var param_16: f32;
var param_17: f32;
var param_18: f32;
var param_19: f32;
var param_20: f32;
var param_21: bool;
var param_22: bool;
var param_23: bool;
let _e67 = uniforms.direction[1u];
let _e71 = uniforms.direction[0u];
vertical_1 = (abs(_e67) > abs(_e71));
let _e74 = vertical_1;
if _e74 {
let _e77 = uniforms.direction[1u];
local_4 = (_e77 > 0f);
} else {
let _e81 = uniforms.direction[0u];
local_4 = (_e81 > 0f);
}
let _e83 = local_4;
positive = _e83;
let _e84 = vertical_1;
if _e84 {
let _e86 = (*uv_2)[1u];
local_5 = _e86;
} else {
let _e88 = (*uv_2)[0u];
local_5 = _e88;
}
let _e89 = local_5;
a_1 = _e89;
let _e90 = positive;
if _e90 {
let _e91 = a_1;
a_1 = (1f - _e91);
}
let _e93 = vertical_1;
if _e93 {
let _e95 = (*uv_2)[0u];
local_6 = _e95;
} else {
let _e97 = (*uv_2)[1u];
local_6 = _e97;
}
let _e98 = local_6;
b_1 = _e98;
let _e99 = vertical_1;
if _e99 {
local_7 = 1f;
} else {
let _e101 = (nsh.size.x / nsh.size.y);
local_7 = _e101;
}
let _e102 = local_7;
len_1 = _e102;
let _e103 = vertical_1;
if _e103 {
let _e105 = (nsh.size.x / nsh.size.y);
local_8 = _e105;
} else {
local_8 = 1f;
}
let _e106 = local_8;
bLen_1 = _e106;
let _e108 = nsh.progress;
p = _e108;
let _e109 = p;
let _e110 = p;
let _e112 = p;
e = ((_e109 * _e110) * (3f - (2f * _e112)));
let _e116 = p;
let _e117 = e;
e = mix(_e116, _e117, 0.8f);
let _e119 = e;
cFrom = (1f - _e119);
let _e121 = e;
cTo = _e121;
let _e122 = a_1;
let _e123 = cFrom;
let _e125 = cTo;
if ((_e122 < _e123) || (_e125 <= 0f)) {
let _e128 = a_1;
let _e129 = cFrom;
let _e131 = b_1;
let _e132 = bLen_1;
param_8 = (_e128 / _e129);
let _e134 = cFrom;
param_9 = _e134;
let _e135 = len_1;
param_10 = _e135;
param_11 = (_e131 * _e132);
let _e136 = bLen_1;
param_12 = _e136;
param_13 = false;
let _e137 = positive;
param_14 = _e137;
let _e138 = vertical_1;
param_15 = _e138;
let _e139 = pleated((&param_8), (&param_9), (&param_10), (&param_11), (&param_12), (&param_13), (&param_14), (&param_15));
return _e139;
}
let _e140 = a_1;
let _e142 = cTo;
let _e145 = b_1;
let _e146 = bLen_1;
param_16 = (1f - ((1f - _e140) / _e142));
let _e148 = cTo;
param_17 = _e148;
let _e149 = len_1;
param_18 = _e149;
param_19 = (_e145 * _e146);
let _e150 = bLen_1;
param_20 = _e150;
param_21 = true;
let _e151 = positive;
param_22 = _e151;
let _e152 = vertical_1;
param_23 = _e152;
let _e153 = pleated((&param_16), (&param_17), (&param_18), (&param_19), (&param_20), (&param_21), (&param_22), (&param_23));
return _e153;
}
`,
  },
  ApertureWipe: {
    author: "gre",
    licence: "MIT",
    params: {
      blades: { kind: "integer", value: 6, min: 3, max: 12 },
      rotation: { kind: "number", value: 60, min: -180, max: 180 },
      shadow: { kind: "number", value: 0.5, min: 0, max: 1 },
    },
    source: `// ApertureWipe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/ApertureWipe.glsl
// Author: gre
// License: MIT
// Description: A camera aperture opens its turning blades to reveal the incoming image
struct Uniforms {
blades: i32,
rotation: f32,
shadow: f32,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e30 = (*uv)[0u];
let _e32 = (*uv)[1u];
let _e35 = gl_to(vec2<f32>(_e30, (1f - _e32)));
return _e35;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e30 = (*uv_1)[0u];
let _e32 = (*uv_1)[1u];
let _e35 = gl_from(vec2<f32>(_e30, (1f - _e32)));
return _e35;
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var q: vec2<f32>;
var n: f32;
var sector: f32;
var turn: f32;
var r: f32;
var dist: f32;
var seam: f32;
var i: i32;
var angle: f32;
var d: f32;
var next: f32;
var s: f32;
var rim: f32;
var shade: f32;
var from_: vec4<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
let _e46 = (*uv_2);
let _e50 = (nsh.size.x / nsh.size.y);
let _e54 = (nsh.size.x / nsh.size.y);
q = (((_e46 - vec2(0.5f)) * vec2<f32>(_e50, 1f)) / vec2((0.5f * length(vec2<f32>(_e54, 1f)))));
let _e61 = uniforms.blades;
n = clamp(f32(_e61), 3f, 12f);
let _e64 = n;
sector = (6.2831855f / _e64);
let _e67 = uniforms.rotation;
let _e70 = nsh.progress;
turn = (radians(_e67) * _e70);
let _e73 = nsh.progress;
r = mix(-0.006f, 1.006f, _e73);
dist = -1000f;
seam = 0f;
i = 0i;
loop {
let _e75 = i;
if (_e75 < 12i) {
let _e77 = i;
let _e79 = n;
if (f32(_e77) < _e79) {
let _e81 = turn;
let _e82 = i;
let _e84 = sector;
angle = (_e81 + (f32(_e82) * _e84));
let _e87 = q;
let _e88 = angle;
let _e90 = angle;
let _e94 = r;
d = (dot(_e87, vec2<f32>(cos(_e88), sin(_e90))) - _e94);
let _e96 = q;
let _e97 = angle;
let _e98 = sector;
let _e101 = angle;
let _e102 = sector;
let _e107 = r;
next = (dot(_e96, vec2<f32>(cos((_e97 + _e98)), sin((_e101 + _e102)))) - _e107);
let _e109 = dist;
let _e110 = d;
dist = max(_e109, _e110);
let _e112 = d;
s = (1f - smoothstep(0f, 0.12f, -(_e112)));
let _e116 = seam;
let _e117 = d;
let _e120 = s;
let _e122 = s;
let _e124 = next;
seam = max(_e116, ((((1f - smoothstep(0f, 0.006f, _e117)) * _e120) * _e122) * smoothstep(0f, 0.006f, _e124)));
}
continue;
} else {
break;
}
continuing {
let _e128 = i;
i = (_e128 + 1i);
}
}
let _e130 = dist;
rim = (1f - smoothstep(0f, 0.08f, _e130));
let _e134 = uniforms.shadow;
let _e135 = rim;
let _e136 = rim;
let _e138 = seam;
let _e142 = nsh.progress;
shade = ((_e134 * max((_e135 * _e136), _e138)) * smoothstep(0f, 0.1f, _e142));
let _e145 = (*uv_2);
param = _e145;
let _e146 = getFromColor((&param));
from_ = _e146;
let _e147 = shade;
let _e149 = from_;
let _e151 = (_e149.xyz * (1f - _e147));
from_[0u] = _e151.x;
from_[1u] = _e151.y;
from_[2u] = _e151.z;
let _e158 = from_;
let _e159 = (*uv_2);
param_1 = _e159;
let _e160 = getToColor((&param_1));
let _e161 = dist;
return mix(_e158, _e160, vec4((1f - smoothstep(0f, 0.006f, _e161))));
}
`,
  },
  BokehDissolve: {
    author: "gre",
    licence: "MIT",
    params: {
      radius: { kind: "number", value: 0.05, min: 0.01, max: 0.15 },
      blades: { kind: "integer", value: 0, min: 0, max: 9 },
      threshold: { kind: "number", value: 0.7, min: 0, max: 1 },
      intensity: { kind: "number", value: 1, min: 0, max: 3 },
    },
    source: `// BokehDissolve — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/BokehDissolve.glsl
// Author: gre
// License: MIT
// Description: The image falls out of focus like a camera lens, its highlights swelling into large bright bokeh discs, and the incoming image sharpens back out of its own bokeh
struct Uniforms {
radius: f32,
blades: i32,
threshold: f32,
intensity: f32,
}
fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e40 = (*v);
let _e41 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e40 - (floor((_e40 / _e41)) * _e41)))));
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e41 = (*uv)[0u];
let _e43 = (*uv)[1u];
let _e46 = gl_to(vec2<f32>(_e41, (1f - _e43)));
return _e46;
}
fn highlight(c: ptr<function, vec4<f32>>, t: ptr<function, f32>) -> f32 {
var lum: f32;
var h: f32;
let _e43 = (*c);
lum = dot(_e43.xyz, vec3<f32>(0.2126f, 0.7152f, 0.0722f));
let _e46 = (*t);
if (_e46 >= 1f) {
return 0f;
}
let _e48 = (*t);
let _e49 = lum;
h = smoothstep(_e48, 1f, _e49);
let _e51 = h;
let _e52 = h;
let _e55 = (*c)[3u];
return ((_e51 * _e52) * _e55);
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e41 = (*uv_1)[0u];
let _e43 = (*uv_1)[1u];
let _e46 = gl_from(vec2<f32>(_e41, (1f - _e43)));
return _e46;
}
fn hash12(p: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e41 = (*p);
p3_ = fract((_e41.xyx * 0.1031f));
let _e45 = p3_;
let _e46 = p3_;
let _e51 = p3_;
p3_ = (_e51 + vec3(dot(_e45, (_e46.yzx + vec3(33.33f)))));
let _e55 = p3_[0u];
let _e57 = p3_[1u];
let _e60 = p3_[2u];
return fract(((_e55 + _e57) * _e60));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var t_1: f32;
var k: f32;
var w: f32;
var r: f32;
var boost: f32;
var n: f32;
var local: f32;
var sector: f32;
var local_1: f32;
var apothem: f32;
var cell: vec2<f32>;
var spin: f32;
var param: vec2<f32>;
var jitter: f32;
var param_1: vec2<f32>;
var useFrom: bool;
var useTo: bool;
var s0_: vec4<f32>;
var s1_: vec4<f32>;
var t0_: f32;
var t1_: f32;
var l0_: vec3<f32>;
var l1_: vec3<f32>;
var c_1: vec4<f32>;
var param_2: vec2<f32>;
var h_1: f32;
var param_3: vec4<f32>;
var param_4: f32;
var wt: f32;
var c_2: vec4<f32>;
var param_5: vec2<f32>;
var h_2: f32;
var param_6: vec4<f32>;
var param_7: f32;
var wt_1: f32;
var i: i32;
var fi: f32;
var a: f32;
var d: f32;
var s: f32;
var st: vec2<f32>;
var param_8: vec2<f32>;
var c_3: vec4<f32>;
var param_9: vec2<f32>;
var h_3: f32;
var param_10: vec4<f32>;
var param_11: f32;
var wt_2: f32;
var c_4: vec4<f32>;
var param_12: vec2<f32>;
var h_4: f32;
var param_13: vec4<f32>;
var param_14: f32;
var wt_3: f32;
var b: vec4<f32>;
var local_2: vec4<f32>;
var local_3: vec4<f32>;
var rgb: vec3<f32>;
var light: vec3<f32>;
let _e100 = nsh.progress;
t_1 = (1f - abs(((2f * _e100) - 1f)));
let _e105 = t_1;
let _e106 = t_1;
let _e108 = t_1;
k = ((_e105 * _e106) * (3f - (2f * _e108)));
let _e113 = nsh.progress;
w = smoothstep(0.35f, 0.65f, _e113);
let _e116 = uniforms.radius;
let _e117 = k;
r = (_e116 * _e117);
let _e120 = uniforms.intensity;
let _e122 = k;
boost = ((12f * _e120) * _e122);
let _e125 = uniforms.blades;
if (_e125 >= 3i) {
let _e128 = uniforms.blades;
local = f32(_e128);
} else {
local = 0f;
}
let _e130 = local;
n = _e130;
let _e131 = n;
if (_e131 > 0f) {
let _e133 = n;
local_1 = (6.2831855f / _e133);
} else {
local_1 = 1f;
}
let _e135 = local_1;
sector = _e135;
let _e136 = sector;
apothem = cos((0.5f * _e136));
let _e139 = (*uv_2);
let _e141 = (nsh.size.x / nsh.size.y);
cell = floor(((_e139 * vec2<f32>(_e141, 1f)) * 997f));
let _e146 = cell;
param = _e146;
let _e147 = hash12((&param));
spin = (6.2831855f * _e147);
let _e149 = cell;
param_1 = (_e149 + vec2(17f));
let _e152 = hash12((&param_1));
jitter = _e152;
let _e153 = w;
useFrom = (_e153 < 1f);
let _e155 = w;
useTo = (_e155 > 0f);
s0_ = vec4<f32>(0f, 0f, 0f, 0f);
s1_ = vec4<f32>(0f, 0f, 0f, 0f);
t0_ = 0f;
t1_ = 0f;
l0_ = vec3<f32>(0f, 0f, 0f);
l1_ = vec3<f32>(0f, 0f, 0f);
let _e157 = useFrom;
if _e157 {
let _e158 = (*uv_2);
param_2 = _e158;
let _e159 = getFromColor((&param_2));
c_1 = _e159;
let _e160 = c_1;
param_3 = _e160;
let _e162 = uniforms.threshold;
param_4 = _e162;
let _e163 = highlight((&param_3), (&param_4));
h_1 = _e163;
let _e164 = boost;
let _e165 = h_1;
wt = (1f + (_e164 * _e165));
let _e168 = wt;
let _e169 = c_1;
let _e172 = c_1[3u];
let _e173 = (_e169.xyz * _e172);
let _e175 = c_1[3u];
s0_ = (vec4<f32>(_e173.x, _e173.y, _e173.z, _e175) * _e168);
let _e181 = wt;
t0_ = _e181;
let _e182 = h_1;
let _e183 = c_1;
l0_ = (_e183.xyz * _e182);
}
let _e186 = useTo;
if _e186 {
let _e187 = (*uv_2);
param_5 = _e187;
let _e188 = getToColor((&param_5));
c_2 = _e188;
let _e189 = c_2;
param_6 = _e189;
let _e191 = uniforms.threshold;
param_7 = _e191;
let _e192 = highlight((&param_6), (&param_7));
h_2 = _e192;
let _e193 = boost;
let _e194 = h_2;
wt_1 = (1f + (_e193 * _e194));
let _e197 = wt_1;
let _e198 = c_2;
let _e201 = c_2[3u];
let _e202 = (_e198.xyz * _e201);
let _e204 = c_2[3u];
s1_ = (vec4<f32>(_e202.x, _e202.y, _e202.z, _e204) * _e197);
let _e210 = wt_1;
t1_ = _e210;
let _e211 = h_2;
let _e212 = c_2;
l1_ = (_e212.xyz * _e211);
}
i = 0i;
loop {
let _e215 = i;
if (_e215 < 16i) {
let _e217 = i;
fi = f32(_e217);
let _e219 = fi;
let _e221 = spin;
a = ((_e219 * 2.3999631f) + _e221);
let _e223 = fi;
let _e224 = jitter;
d = sqrt(((_e223 + _e224) / 16f));
let _e228 = n;
if (_e228 > 0f) {
let _e230 = a;
let _e231 = sector;
let _e236 = sector;
s = ((_e230 - (floor((_e230 / _e231)) * _e231)) - (0.5f * _e236));
let _e239 = apothem;
let _e240 = s;
let _e243 = d;
d = (_e243 * (_e239 / cos(_e240)));
}
let _e245 = (*uv_2);
let _e246 = r;
let _e247 = d;
let _e249 = a;
let _e252 = (nsh.size.x / nsh.size.y);
let _e254 = a;
param_8 = (_e245 + (vec2<f32>((cos(_e249) / _e252), sin(_e254)) * (_e246 * _e247)));
let _e259 = mirror((&param_8));
st = _e259;
let _e260 = useFrom;
if _e260 {
let _e261 = st;
param_9 = _e261;
let _e262 = getFromColor((&param_9));
c_3 = _e262;
let _e263 = c_3;
param_10 = _e263;
let _e265 = uniforms.threshold;
param_11 = _e265;
let _e266 = highlight((&param_10), (&param_11));
h_3 = _e266;
let _e267 = boost;
let _e268 = h_3;
wt_2 = (1f + (_e267 * _e268));
let _e271 = wt_2;
let _e272 = c_3;
let _e275 = c_3[3u];
let _e276 = (_e272.xyz * _e275);
let _e278 = c_3[3u];
let _e284 = s0_;
s0_ = (_e284 + (vec4<f32>(_e276.x, _e276.y, _e276.z, _e278) * _e271));
let _e286 = wt_2;
let _e287 = t0_;
t0_ = (_e287 + _e286);
let _e289 = h_3;
let _e290 = c_3;
let _e293 = l0_;
l0_ = (_e293 + (_e290.xyz * _e289));
}
let _e295 = useTo;
if _e295 {
let _e296 = st;
param_12 = _e296;
let _e297 = getToColor((&param_12));
c_4 = _e297;
let _e298 = c_4;
param_13 = _e298;
let _e300 = uniforms.threshold;
param_14 = _e300;
let _e301 = highlight((&param_13), (&param_14));
h_4 = _e301;
let _e302 = boost;
let _e303 = h_4;
wt_3 = (1f + (_e302 * _e303));
let _e306 = wt_3;
let _e307 = c_4;
let _e310 = c_4[3u];
let _e311 = (_e307.xyz * _e310);
let _e313 = c_4[3u];
let _e319 = s1_;
s1_ = (_e319 + (vec4<f32>(_e311.x, _e311.y, _e311.z, _e313) * _e306));
let _e321 = wt_3;
let _e322 = t1_;
t1_ = (_e322 + _e321);
let _e324 = h_4;
let _e325 = c_4;
let _e328 = l1_;
l1_ = (_e328 + (_e325.xyz * _e324));
}
continue;
} else {
break;
}
continuing {
let _e330 = i;
i = (_e330 + 1i);
}
}
let _e332 = useFrom;
if _e332 {
let _e333 = s0_;
let _e334 = t0_;
local_2 = (_e333 / vec4(_e334));
} else {
local_2 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e337 = local_2;
let _e338 = useTo;
if _e338 {
let _e339 = s1_;
let _e340 = t1_;
local_3 = (_e339 / vec4(_e340));
} else {
local_3 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e343 = local_3;
let _e344 = w;
b = mix(_e337, _e343, vec4(_e344));
let _e348 = b[3u];
if (_e348 <= 0f) {
return vec4<f32>(0f, 0f, 0f, 0f);
}
let _e350 = b;
let _e353 = b[3u];
rgb = (_e350.xyz / vec3(_e353));
let _e356 = l0_;
let _e357 = l1_;
let _e358 = w;
let _e362 = uniforms.intensity;
let _e363 = k;
light = (mix(_e356, _e357, vec3(_e358)) * (((_e362 * _e363) * 4f) / 17f));
let _e368 = rgb;
let _e374 = light;
rgb = (vec3(1f) - ((vec3(1f) - clamp(_e368, vec3(0f), vec3(1f))) * exp(-(_e374))));
let _e380 = rgb;
let _e382 = b[3u];
return vec4<f32>(_e380.x, _e380.y, _e380.z, _e382);
}
`,
  },
  BookFlip: {
    author: "hong",
    licence: "MIT",
    params: {
      perspective: { kind: "number", value: 0.5, min: 0, max: 1 },
      shading: { kind: "number", value: 0.6, min: 0, max: 1 },
      curl: { kind: "number", value: 0.5, min: 0, max: 1 },
    },
    source: `// BookFlip — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/BookFlip.glsl
// Author: hong
// License: MIT
// Description: The right half of the outgoing image is a book page that turns over from right to left on the spine at the middle of the frame, curling near its free edge, its back bringing the left half of the incoming image
struct Uniforms {
perspective: f32,
shading: f32,
curl: f32,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e48 = (*uv)[0u];
let _e50 = (*uv)[1u];
let _e53 = gl_to(vec2<f32>(_e48, (1f - _e50)));
return _e53;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e48 = (*uv_1)[0u];
let _e50 = (*uv_1)[1u];
let _e53 = gl_from(vec2<f32>(_e48, (1f - _e50)));
return _e53;
}
fn cross2(a: ptr<function, vec2<f32>>, b: ptr<function, vec2<f32>>) -> f32 {
let _e49 = (*a)[0u];
let _e51 = (*b)[1u];
let _e54 = (*a)[1u];
let _e56 = (*b)[0u];
return ((_e49 * _e51) - (_e54 * _e56));
}
fn hitPage(eye: ptr<function, vec2<f32>>, dir: ptr<function, vec2<f32>>, a_1: ptr<function, f32>, k: ptr<function, f32>, straight: ptr<function, f32>, c: ptr<function, vec2<f32>>, w: ptr<function, f32>) -> vec3<f32> {
var best: vec3<f32>;
var d: vec2<f32>;
var den: f32;
var param: vec2<f32>;
var param_1: vec2<f32>;
var u: f32;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
var t: f32;
var param_4: vec2<f32>;
var param_5: vec2<f32>;
var r: f32;
var oc: vec2<f32>;
var qa: f32;
var qb: f32;
var disc: f32;
var sq: f32;
var i: i32;
var t_1: f32;
var local: f32;
var v: vec2<f32>;
var db: f32;
var s: f32;
var phi_255_: bool;
var phi_256_: bool;
var phi_297_: bool;
best = vec3<f32>(-1f, 0f, 0f);
let _e76 = (*a_1);
let _e78 = (*a_1);
d = vec2<f32>(cos(_e76), sin(_e78));
let _e81 = d;
param = _e81;
let _e82 = (*dir);
param_1 = _e82;
let _e83 = cross2((&param), (&param_1));
den = _e83;
let _e84 = den;
if (abs(_e84) > 0.0000001f) {
let _e87 = (*eye);
param_2 = _e87;
let _e88 = (*dir);
param_3 = _e88;
let _e89 = cross2((&param_2), (&param_3));
let _e90 = den;
u = (_e89 / _e90);
let _e92 = (*eye);
param_4 = _e92;
let _e93 = d;
param_5 = _e93;
let _e94 = cross2((&param_4), (&param_5));
let _e95 = den;
t = (_e94 / _e95);
let _e97 = t;
let _e99 = u;
let _e102 = u;
let _e103 = (*straight);
if (((_e97 > 0f) && (_e99 >= 0f)) && (_e102 <= _e103)) {
let _e106 = t;
let _e107 = u;
let _e108 = (*a_1);
best = vec3<f32>(_e106, _e107, _e108);
}
}
let _e110 = (*k);
if (_e110 != 0f) {
let _e112 = (*k);
r = (1f / _e112);
let _e114 = (*eye);
let _e115 = (*c);
oc = (_e114 - _e115);
let _e117 = (*dir);
let _e118 = (*dir);
qa = dot(_e117, _e118);
let _e120 = oc;
let _e121 = (*dir);
qb = dot(_e120, _e121);
let _e123 = qb;
let _e124 = qb;
let _e126 = qa;
let _e127 = oc;
let _e128 = oc;
let _e130 = r;
let _e131 = r;
disc = ((_e123 * _e124) - (_e126 * (dot(_e127, _e128) - (_e130 * _e131))));
let _e136 = disc;
if (_e136 >= 0f) {
let _e138 = disc;
sq = sqrt(_e138);
i = 0i;
loop {
let _e140 = i;
if (_e140 < 2i) {
let _e142 = qb;
let _e144 = i;
if (_e144 == 0i) {
let _e146 = sq;
local = -(_e146);
} else {
let _e148 = sq;
local = _e148;
}
let _e149 = local;
let _e151 = qa;
t_1 = ((-(_e142) + _e149) / _e151);
let _e153 = t_1;
let _e154 = (_e153 > 0f);
phi_256_ = _e154;
if _e154 {
let _e156 = best[0u];
let _e157 = (_e156 < 0f);
phi_255_ = _e157;
if !(_e157) {
let _e159 = t_1;
let _e161 = best[0u];
phi_255_ = (_e159 < _e161);
}
let _e164 = phi_255_;
phi_256_ = _e164;
}
let _e166 = phi_256_;
if _e166 {
let _e167 = oc;
let _e168 = t_1;
let _e169 = (*dir);
let _e172 = (*k);
v = ((_e167 + (_e169 * _e168)) * _e172);
let _e175 = v[0u];
let _e177 = v[1u];
let _e180 = (*a_1);
db = (atan2(_e175, -(_e177)) - _e180);
let _e182 = db;
let _e187 = db;
db = (_e187 - (6.2831855f * floor(((_e182 + 3.1415927f) / 6.2831855f))));
let _e189 = db;
let _e190 = (*k);
s = (_e189 / _e190);
let _e192 = s;
let _e193 = (_e192 >= 0f);
phi_297_ = _e193;
if _e193 {
let _e194 = s;
let _e195 = (*w);
let _e196 = (*straight);
phi_297_ = (_e194 <= (_e195 - _e196));
}
let _e200 = phi_297_;
if _e200 {
let _e201 = t_1;
let _e202 = (*straight);
let _e203 = s;
let _e205 = (*a_1);
let _e206 = db;
best = vec3<f32>(_e201, (_e202 + _e203), (_e205 + _e206));
}
}
continue;
} else {
break;
}
continuing {
let _e209 = i;
i = (_e209 + 1i);
}
}
}
}
let _e211 = best;
return _e211;
}
fn curlPoint(c_1: ptr<function, vec2<f32>>, k_1: ptr<function, f32>, b_1: ptr<function, f32>) -> vec2<f32> {
let _e49 = (*c_1);
let _e50 = (*b_1);
let _e52 = (*b_1);
let _e56 = (*k_1);
return (_e49 + (vec2<f32>(sin(_e50), -(cos(_e52))) / vec2(_e56)));
}
fn pageAngle_u0028_() -> f32 {
var p: f32;
let _e48 = nsh.progress;
p = clamp(_e48, 0f, 1f);
let _e50 = p;
let _e52 = p;
let _e53 = p;
return ((3.1415927f * _e50) * (0.35f + (_e52 * (1.95f - (1.3f * _e53)))));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var a_2: f32;
var lift: f32;
var w_1: f32;
var x: f32;
var dist: f32;
var eye_1: vec2<f32>;
var dir_1: vec2<f32>;
var d_1: vec2<f32>;
var k_2: f32;
var straight_1: f32;
var local_1: f32;
var c_2: vec2<f32>;
var bend: vec2<f32>;
var middle: vec2<f32>;
var local_2: vec2<f32>;
var param_6: vec2<f32>;
var param_7: f32;
var param_8: f32;
var edge: vec2<f32>;
var local_3: vec2<f32>;
var param_9: vec2<f32>;
var param_10: f32;
var param_11: f32;
var aa: f32;
var img: vec4<f32>;
var m: f32;
var hit: vec3<f32>;
var param_12: vec2<f32>;
var param_13: vec2<f32>;
var param_14: f32;
var param_15: f32;
var param_16: f32;
var param_17: vec2<f32>;
var param_18: f32;
var t_2: f32;
var u_1: f32;
var b_2: f32;
var pt: vec2<f32>;
var y: f32;
var edgeX: f32;
var local_4: f32;
var local_5: f32;
var normal: vec2<f32>;
var front: bool;
var local_6: vec4<f32>;
var param_19: vec2<f32>;
var param_20: vec2<f32>;
var diffuse: f32;
var local_7: vec2<f32>;
var shade: f32;
var color: vec4<f32>;
var local_8: vec4<f32>;
var param_21: vec2<f32>;
var param_22: vec2<f32>;
var toEdge: vec2<f32>;
var cosEdge: f32;
var blocked: f32;
var shadow: f32;
var slope: f32;
var reach: vec3<f32>;
var lo: f32;
var hi: f32;
var soft: f32;
var phi_551_: bool;
let _e110 = pageAngle_u0028_();
a_2 = _e110;
let _e111 = a_2;
lift = sin(_e111);
let _e114 = (nsh.size.x / nsh.size.y);
w_1 = (0.5f * _e114);
let _e117 = (*uv_2)[0u];
let _e119 = (nsh.size.x / nsh.size.y);
let _e121 = w_1;
x = ((_e117 * _e119) - _e121);
let _e123 = w_1;
let _e125 = uniforms.perspective;
dist = (_e123 * (1f + (1.5f / max(_e125, 0.01f))));
let _e130 = dist;
eye_1 = vec2<f32>(0f, _e130);
let _e132 = x;
let _e133 = dist;
dir_1 = vec2<f32>(_e132, -(_e133));
let _e136 = a_2;
let _e138 = a_2;
d_1 = vec2<f32>(cos(_e136), sin(_e138));
let _e142 = uniforms.curl;
let _e145 = lift;
let _e147 = w_1;
k_2 = ((-(clamp(_e142, 0f, 1f)) * _e145) / (0.45f * _e147));
let _e150 = k_2;
let _e153 = w_1;
if (((abs(_e150) * 0.45f) * _e153) <= 0.0001f) {
k_2 = 0f;
}
let _e156 = k_2;
if (_e156 != 0f) {
let _e158 = w_1;
local_1 = (0.55f * _e158);
} else {
let _e160 = w_1;
local_1 = _e160;
}
let _e161 = local_1;
straight_1 = _e161;
let _e162 = straight_1;
let _e163 = d_1;
let _e166 = d_1[1u];
let _e169 = d_1[0u];
let _e171 = k_2;
let _e173 = k_2;
c_2 = ((_e163 * _e162) + (vec2<f32>(-(_e166), _e169) / vec2(select(1f, _e173, (_e171 != 0f)))));
let _e178 = straight_1;
let _e179 = d_1;
bend = (_e179 * _e178);
let _e181 = k_2;
if (_e181 != 0f) {
let _e183 = a_2;
let _e184 = k_2;
let _e186 = w_1;
let _e187 = straight_1;
let _e191 = c_2;
param_6 = _e191;
let _e192 = k_2;
param_7 = _e192;
param_8 = (_e183 + ((0.5f * _e184) * (_e186 - _e187)));
let _e193 = curlPoint((&param_6), (&param_7), (&param_8));
local_2 = _e193;
} else {
let _e194 = bend;
local_2 = _e194;
}
let _e195 = local_2;
middle = _e195;
let _e196 = k_2;
if (_e196 != 0f) {
let _e198 = a_2;
let _e199 = k_2;
let _e200 = w_1;
let _e201 = straight_1;
let _e205 = c_2;
param_9 = _e205;
let _e206 = k_2;
param_10 = _e206;
param_11 = (_e198 + (_e199 * (_e200 - _e201)));
let _e207 = curlPoint((&param_9), (&param_10), (&param_11));
local_3 = _e207;
} else {
let _e208 = bend;
local_3 = _e208;
}
let _e209 = local_3;
edge = _e209;
let _e210 = lift;
aa = (0.0015f * min((20f * _e210), 1f));
img = vec4<f32>(0f, 0f, 0f, 0f);
m = 0f;
let _e214 = eye_1;
param_12 = _e214;
let _e215 = dir_1;
param_13 = _e215;
let _e216 = a_2;
param_14 = _e216;
let _e217 = k_2;
param_15 = _e217;
let _e218 = straight_1;
param_16 = _e218;
let _e219 = c_2;
param_17 = _e219;
let _e220 = w_1;
param_18 = _e220;
let _e221 = hitPage((&param_12), (&param_13), (&param_14), (&param_15), (&param_16), (&param_17), (&param_18));
hit = _e221;
let _e223 = hit[0u];
if (_e223 > 0f) {
let _e226 = hit[0u];
t_2 = _e226;
let _e228 = hit[1u];
u_1 = _e228;
let _e230 = hit[2u];
b_2 = _e230;
let _e231 = eye_1;
let _e232 = t_2;
let _e233 = dir_1;
pt = (_e231 + (_e233 * _e232));
let _e237 = (*uv_2)[1u];
let _e239 = t_2;
y = clamp((0.5f + ((_e237 - 0.5f) * _e239)), 0f, 1f);
let _e244 = edge[0u];
let _e245 = dist;
let _e247 = dist;
let _e249 = edge[1u];
edgeX = ((_e244 * _e245) / max((_e247 - _e249), 0.0001f));
let _e253 = aa;
let _e254 = (_e253 > 0f);
phi_551_ = _e254;
if _e254 {
let _e255 = u_1;
let _e256 = k_2;
if (_e256 != 0f) {
let _e258 = straight_1;
local_4 = _e258;
} else {
let _e259 = w_1;
local_4 = (0.5f * _e259);
}
let _e261 = local_4;
phi_551_ = (_e255 > _e261);
}
let _e264 = phi_551_;
if _e264 {
let _e265 = x;
let _e266 = edgeX;
let _e269 = aa;
local_5 = clamp((abs((_e265 - _e266)) / _e269), 0f, 1f);
} else {
local_5 = 1f;
}
let _e272 = local_5;
m = _e272;
let _e273 = b_2;
let _e276 = b_2;
normal = vec2<f32>(-(sin(_e273)), cos(_e276));
let _e279 = normal;
let _e280 = eye_1;
let _e281 = pt;
front = (dot(_e279, (_e280 - _e281)) > 0f);
let _e285 = front;
if _e285 {
let _e286 = w_1;
let _e287 = u_1;
let _e289 = w_1;
let _e291 = (nsh.size.x / nsh.size.y);
let _e294 = (nsh.size.x / nsh.size.y);
let _e296 = y;
param_19 = vec2<f32>((clamp((_e286 + _e287), _e289, _e291) / _e294), _e296);
let _e298 = getFromColor((&param_19));
local_6 = _e298;
} else {
let _e299 = w_1;
let _e300 = u_1;
let _e302 = w_1;
let _e305 = (nsh.size.x / nsh.size.y);
let _e307 = y;
param_20 = vec2<f32>((clamp((_e299 - _e300), 0f, _e302) / _e305), _e307);
let _e309 = getToColor((&param_20));
local_6 = _e309;
}
let _e310 = local_6;
img = _e310;
let _e311 = front;
if _e311 {
let _e312 = normal;
local_7 = _e312;
} else {
let _e313 = normal;
local_7 = -(_e313);
}
let _e315 = local_7;
diffuse = (max(dot(_e315, vec2<f32>(-0.447214f, 0.894427f)), 0f) / 0.894427f);
let _e319 = diffuse;
let _e323 = uniforms.shading;
shade = mix(1f, (0.25f + (0.75f * _e319)), _e323);
let _e326 = uniforms.shading;
let _e328 = lift;
let _e330 = u_1;
let _e332 = w_1;
let _e338 = shade;
shade = (_e338 * (1f - (((0.35f * _e326) * _e328) * exp((-(_e330) / (0.04f * _e332))))));
let _e340 = shade;
let _e341 = img;
let _e343 = (_e341.xyz * _e340);
img[0u] = _e343.x;
img[1u] = _e343.y;
img[2u] = _e343.z;
let _e350 = m;
if (_e350 >= 1f) {
let _e352 = img;
return _e352;
}
}
let _e353 = x;
if (_e353 < 0f) {
let _e355 = (*uv_2);
param_21 = _e355;
let _e356 = getFromColor((&param_21));
local_8 = _e356;
} else {
let _e357 = (*uv_2);
param_22 = _e357;
let _e358 = getToColor((&param_22));
local_8 = _e358;
}
let _e359 = local_8;
color = _e359;
let _e360 = edge;
let _e361 = x;
toEdge = (_e360 - vec2<f32>(_e361, 0f));
let _e365 = toEdge[0u];
let _e366 = toEdge;
cosEdge = (_e365 / max(length(_e366), 0.000001f));
let _e370 = x;
let _e373 = cosEdge;
blocked = (0.5f * abs((select(-1f, 1f, (_e370 < 0f)) - _e373)));
let _e377 = blocked;
let _e378 = blocked;
let _e380 = blocked;
shadow = ((_e377 * _e378) * (3f - (2f * _e380)));
slope = 0.50000054f;
let _e385 = bend[0u];
let _e387 = middle[0u];
let _e389 = edge[0u];
let _e391 = slope;
let _e393 = bend[1u];
let _e395 = middle[1u];
let _e397 = edge[1u];
reach = (vec3<f32>(_e385, _e387, _e389) + (vec3<f32>(_e393, _e395, _e397) * _e391));
let _e402 = reach[0u];
let _e404 = reach[1u];
let _e406 = reach[2u];
lo = min(0f, min(_e402, min(_e404, _e406)));
let _e411 = reach[0u];
let _e413 = reach[1u];
let _e415 = reach[2u];
hi = max(0f, max(_e411, max(_e413, _e415)));
let _e420 = edge[1u];
soft = max((0.25f * _e420), 0.00001f);
let _e423 = shadow;
let _e425 = x;
let _e426 = lo;
let _e428 = hi;
let _e429 = x;
let _e432 = soft;
let _e437 = lift;
shadow = max((0.5f * _e423), ((0.85f * clamp(((min((_e425 - _e426), (_e428 - _e429)) / _e432) + 0.5f), 0f, 1f)) * min((4f * _e437), 1f)));
let _e443 = uniforms.shading;
let _e444 = shadow;
let _e447 = color;
let _e449 = (_e447.xyz * (1f - (_e443 * _e444)));
color[0u] = _e449.x;
color[1u] = _e449.y;
color[2u] = _e449.z;
let _e456 = color;
let _e457 = img;
let _e458 = m;
return mix(_e456, _e457, vec4(_e458));
}
`,
  },
  BrushWipe: {
    author: "gre",
    licence: "MIT",
    params: {
      strokes: { kind: "number", value: 4, min: 1, max: 8 },
      angle: { kind: "number", value: -7, min: -45, max: 45 },
      roughness: { kind: "number", value: 0.6, min: 0, max: 1 },
      waviness: { kind: "number", value: 0.5, min: 0, max: 1 },
    },
    source: `// BrushWipe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/BrushWipe.glsl
// Author: gre
// License: MIT
// Description: A few broad brush strokes sweep across the frame in turn, back and forth, painting in the incoming image with streaky bristle edges and dry, ragged ends
struct Uniforms {
strokes: f32,
angle: f32,
roughness: f32,
waviness: f32,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e61 = (*uv)[0u];
let _e63 = (*uv)[1u];
let _e66 = gl_to(vec2<f32>(_e61, (1f - _e63)));
return _e66;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e61 = (*uv_1)[0u];
let _e63 = (*uv_1)[1u];
let _e66 = gl_from(vec2<f32>(_e61, (1f - _e63)));
return _e66;
}
fn hash(p: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e61 = (*p);
p3_ = fract((_e61.xyx * 0.1031f));
let _e65 = p3_;
let _e66 = p3_;
let _e71 = p3_;
p3_ = (_e71 + vec3(dot(_e65, (_e66.yzx + vec3(33.33f)))));
let _e75 = p3_[0u];
let _e77 = p3_[1u];
let _e80 = p3_[2u];
return fract(((_e75 + _e77) * _e80));
}
fn vnoise(p_1: ptr<function, vec2<f32>>) -> f32 {
var i: vec2<f32>;
var f: vec2<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
let _e66 = (*p_1);
i = floor(_e66);
let _e68 = (*p_1);
f = fract(_e68);
let _e70 = f;
let _e71 = f;
let _e73 = f;
f = ((_e70 * _e71) * (vec2(3f) - (_e73 * 2f)));
let _e78 = i;
param = _e78;
let _e79 = hash((&param));
let _e80 = i;
param_1 = (_e80 + vec2<f32>(1f, 0f));
let _e82 = hash((&param_1));
let _e84 = f[0u];
let _e86 = i;
param_2 = (_e86 + vec2<f32>(0f, 1f));
let _e88 = hash((&param_2));
let _e89 = i;
param_3 = (_e89 + vec2<f32>(1f, 1f));
let _e91 = hash((&param_3));
let _e93 = f[0u];
let _e96 = f[1u];
return mix(mix(_e79, _e82, _e84), mix(_e88, _e91, _e93), _e96);
}
fn bristles(t: ptr<function, f32>, u: ptr<function, f32>, seed: ptr<function, f32>) -> f32 {
var param_4: vec2<f32>;
var param_5: vec2<f32>;
let _e64 = (*t);
let _e66 = (*seed);
let _e68 = (*u);
let _e70 = (*seed);
param_4 = vec2<f32>(((_e64 * 26f) + _e66), ((_e68 * 1.3f) + _e70));
let _e73 = vnoise((&param_4));
let _e75 = (*t);
let _e77 = (*seed);
let _e79 = (*u);
param_5 = vec2<f32>(((_e75 * 8f) - _e77), (_e79 * 0.7f));
let _e82 = vnoise((&param_5));
return ((0.6f * _e73) + (0.4f * _e82));
}
fn stroke(k: ptr<function, f32>, t_1: ptr<function, f32>, u_1: ptr<function, f32>, U: ptr<function, f32>, n: ptr<function, f32>, h: ptr<function, f32>) -> vec2<f32> {
var dir: f32;
var x: f32;
var dur: f32;
var start: f32;
var local: f32;
var s: f32;
var r: f32;
var lag: f32;
var dry: f32;
var head: f32;
var b: f32;
var param_6: f32;
var param_7: f32;
var param_8: f32;
var front: f32;
var streak: f32;
var param_9: f32;
var param_10: f32;
var param_11: f32;
var along: f32;
var fringe: f32;
var e: f32;
var reach: f32;
var param_12: vec2<f32>;
var hair: f32;
var param_13: f32;
var param_14: f32;
var param_15: f32;
var side: f32;
var cover: f32;
var wet: f32;
var param_16: f32;
var param_17: f32;
var param_18: f32;
let _e99 = (*k);
dir = select(-1f, 1f, ((_e99 - (floor((_e99 / 2f)) * 2f)) < 0.5f));
let _e106 = (*u_1);
let _e107 = dir;
x = (_e106 * _e107);
let _e109 = (*n);
dur = min(1f, (1.8f / (_e109 + 0.8f)));
let _e113 = (*n);
if (_e113 > 1f) {
let _e115 = (*k);
let _e116 = dur;
let _e119 = (*n);
local = ((_e115 * (1f - _e116)) / (_e119 - 1f));
} else {
local = 0f;
}
let _e122 = local;
start = _e122;
let _e124 = nsh.progress;
let _e125 = start;
let _e127 = dur;
s = clamp(((_e124 - _e125) / _e127), 0f, 1f);
let _e130 = s;
let _e131 = s;
let _e132 = s;
let _e134 = s;
s = mix(_e130, ((_e131 * _e132) * (3f - (2f * _e134))), 0.7f);
let _e140 = uniforms.roughness;
r = _e140;
let _e141 = r;
let _e144 = (*h);
lag = ((0.15f + (0.6f * _e141)) * _e144);
let _e146 = r;
let _e149 = (*h);
dry = ((0.1f + (0.9f * _e146)) * _e149);
let _e151 = (*U);
let _e153 = (*U);
let _e154 = lag;
let _e156 = (*h);
let _e159 = dry;
let _e163 = s;
head = mix(-(_e151), ((((_e153 + _e154) + (0.3f * _e156)) + (1.15f * _e159)) + 0.01f), _e163);
let _e165 = (*k);
let _e167 = (*k);
let _e169 = (*t_1);
param_6 = _e169;
param_7 = (_e165 * 3.7f);
param_8 = (_e167 * 17f);
let _e170 = bristles((&param_6), (&param_7), (&param_8));
b = _e170;
let _e171 = head;
let _e172 = lag;
let _e173 = b;
let _e177 = (*h);
let _e179 = (*t_1);
let _e181 = (*t_1);
front = ((_e171 - (_e172 * (1f - _e173))) - (((0.3f * _e177) * _e179) * _e181));
let _e184 = (*t_1);
let _e186 = x;
let _e188 = (*h);
let _e190 = (*k);
param_9 = (_e184 * 1.7f);
param_10 = ((_e186 * 2f) / _e188);
param_11 = ((_e190 * 5f) + 9f);
let _e193 = bristles((&param_9), (&param_10), (&param_11));
streak = _e193;
let _e194 = front;
let _e195 = x;
let _e197 = dry;
let _e201 = streak;
along = clamp((((((_e194 - _e195) / (_e197 + 0.001f)) - 0.1f) - (0.8f * _e201)) * 6f), 0f, 1f);
let _e206 = r;
fringe = (0.1f + (0.7f * _e206));
let _e209 = (*t_1);
let _e212 = fringe;
e = ((abs(_e209) - 1f) / _e212);
let _e214 = x;
let _e216 = (*h);
let _e218 = (*k);
let _e220 = (*t_1);
param_12 = vec2<f32>(((_e214 * 2.5f) / _e216), ((_e218 * 7f) + select(0f, 3f, (_e220 > 0f))));
let _e225 = vnoise((&param_12));
reach = (0.5f + (0.5f * _e225));
let _e228 = (*t_1);
let _e230 = x;
let _e232 = (*h);
let _e234 = (*k);
param_13 = (_e228 * 1.4f);
param_14 = ((_e230 * 3f) / _e232);
param_15 = ((_e234 * 11f) + 3f);
let _e237 = bristles((&param_13), (&param_14), (&param_15));
hair = clamp(((_e237 * 2f) - 0.5f), 0f, 1f);
let _e241 = reach;
let _e242 = hair;
let _e244 = e;
side = clamp(((((_e241 * _e242) - _e244) * 12f) + 1f), 0f, 1f);
let _e249 = along;
let _e250 = side;
cover = (_e249 * _e250);
let _e253 = nsh.progress;
let _e254 = start;
let _e256 = dur;
let _e262 = nsh.progress;
wet = ((1f - clamp((((_e253 - _e254) - _e256) / 0.25f), 0f, 1f)) * min(1f, ((1f - _e262) * 6f)));
let _e267 = cover;
let _e268 = cover;
let _e269 = wet;
let _e271 = (*t_1);
let _e273 = x;
let _e275 = (*h);
param_16 = (_e271 * 2f);
param_17 = ((_e273 * 2f) / _e275);
let _e277 = (*k);
param_18 = _e277;
let _e278 = bristles((&param_16), (&param_17), (&param_18));
return vec2<f32>(_e267, ((_e268 * _e269) * (_e278 - 0.5f)));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var a: f32;
var c: f32;
var sn: f32;
var q: vec2<f32>;
var u_2: f32;
var v: f32;
var U_1: f32;
var V: f32;
var n_1: f32;
var h_1: f32;
var A: f32;
var w: f32;
var y: f32;
var hh: f32;
var k_1: f32;
var cover_1: f32;
var shade: f32;
var i_1: i32;
var j: f32;
var s_1: vec2<f32>;
var param_19: f32;
var param_20: f32;
var param_21: f32;
var param_22: f32;
var param_23: f32;
var param_24: f32;
var from_: vec4<f32>;
var param_25: vec2<f32>;
var to: vec4<f32>;
var param_26: vec2<f32>;
var phi_605_: bool;
let _e91 = uniforms.angle;
a = ((_e91 * 3.1415927f) / 180f);
let _e94 = a;
c = cos(_e94);
let _e96 = a;
sn = sin(_e96);
let _e98 = (*uv_2);
let _e102 = (nsh.size.x / nsh.size.y);
q = ((_e98 - vec2(0.5f)) * vec2<f32>(_e102, 1f));
let _e105 = c;
let _e107 = q[0u];
let _e109 = sn;
let _e111 = q[1u];
u_2 = ((_e105 * _e107) + (_e109 * _e111));
let _e114 = sn;
let _e117 = q[0u];
let _e119 = c;
let _e121 = q[1u];
v = ((-(_e114) * _e117) + (_e119 * _e121));
let _e124 = c;
let _e127 = (nsh.size.x / nsh.size.y);
let _e129 = sn;
U_1 = (0.5f * ((abs(_e124) * _e127) + abs(_e129)));
let _e133 = sn;
let _e136 = (nsh.size.x / nsh.size.y);
let _e138 = c;
V = (0.5f * ((abs(_e133) * _e136) + abs(_e138)));
let _e143 = uniforms.strokes;
n_1 = max(1f, floor((_e143 + 0.5f)));
let _e147 = V;
let _e149 = n_1;
h_1 = ((2f * _e147) / _e149);
let _e152 = uniforms.waviness;
let _e154 = h_1;
A = ((0.12f * _e152) * _e154);
let _e156 = v;
let _e157 = A;
let _e158 = u_2;
let _e160 = U_1;
let _e162 = v;
let _e164 = h_1;
let _e171 = A;
let _e173 = u_2;
let _e175 = U_1;
let _e177 = v;
let _e179 = h_1;
w = ((_e156 + (_e157 * sin(((((_e158 * 5f) / _e160) + ((_e162 * 2f) / _e164)) + 1.3f)))) + ((0.5f * _e171) * sin((((_e173 * 11f) / _e175) - ((_e177 * 3f) / _e179)))));
let _e185 = V;
let _e186 = A;
let _e189 = w;
let _e191 = V;
let _e193 = A;
let _e197 = n_1;
y = ((((_e185 + (1.5f * _e186)) - _e189) / ((2f * _e191) + (3f * _e193))) * _e197);
let _e199 = V;
let _e201 = A;
let _e204 = n_1;
hh = (((2f * _e199) + (3f * _e201)) / _e204);
let _e206 = y;
let _e208 = n_1;
k_1 = clamp(floor(_e206), 0f, (_e208 - 1f));
cover_1 = 0f;
shade = 0f;
i_1 = -1i;
loop {
let _e211 = i_1;
if (_e211 <= 1i) {
let _e213 = k_1;
let _e214 = i_1;
j = (_e213 + f32(_e214));
let _e217 = j;
let _e218 = (_e217 >= 0f);
phi_605_ = _e218;
if _e218 {
let _e219 = j;
let _e220 = n_1;
phi_605_ = (_e219 <= (_e220 - 1f));
}
let _e224 = phi_605_;
if _e224 {
let _e225 = y;
let _e226 = j;
let _e230 = j;
param_19 = _e230;
param_20 = (((_e225 - _e226) - 0.5f) * 2f);
let _e231 = u_2;
param_21 = _e231;
let _e232 = U_1;
param_22 = _e232;
let _e233 = n_1;
param_23 = _e233;
let _e234 = hh;
param_24 = _e234;
let _e235 = stroke((&param_19), (&param_20), (&param_21), (&param_22), (&param_23), (&param_24));
s_1 = _e235;
let _e236 = cover_1;
let _e238 = s_1[0u];
cover_1 = max(_e236, _e238);
let _e240 = shade;
let _e242 = s_1[1u];
let _e244 = s_1[0u];
shade = mix(_e240, _e242, _e244);
}
continue;
} else {
break;
}
continuing {
let _e246 = i_1;
i_1 = (_e246 + 1i);
}
}
let _e248 = (*uv_2);
param_25 = _e248;
let _e249 = getFromColor((&param_25));
from_ = _e249;
let _e250 = (*uv_2);
param_26 = _e250;
let _e251 = getToColor((&param_26));
to = _e251;
let _e252 = to;
let _e254 = shade;
let _e259 = min((_e252.xyz * (1f + (0.2f * _e254))), vec3(1f));
to[0u] = _e259.x;
to[1u] = _e259.y;
to[2u] = _e259.z;
let _e266 = from_;
let _e267 = to;
let _e268 = cover_1;
return mix(_e266, _e267, vec4(_e268));
}
`,
  },
  CircleBurst: {
    author: "gre",
    licence: "MIT",
    params: {
      center: { kind: "vector", value: [0.5, 0.5] },
      color1: { kind: "color", value: [0.99, 0.79, 0.29, 1] },
      color2: { kind: "color", value: [0.95, 0.38, 0.33, 1] },
      color3: { kind: "color", value: [0.13, 0.15, 0.3, 1] },
      stagger: { kind: "number", value: 0.3, min: 0, max: 1 },
    },
    source: `// CircleBurst — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/CircleBurst.glsl
// Author: gre
// License: MIT
// Description: Discs of three solid colors burst out of a point one after another, each covering the last, then a hole bursts open from the same point in the last one to reveal the incoming image
struct Uniforms {
center: vec2<f32>,
color1: vec4<f32>,
color2: vec4<f32>,
color3: vec4<f32>,
stagger: f32,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e31 = (*uv)[0u];
let _e33 = (*uv)[1u];
let _e36 = gl_to(vec2<f32>(_e31, (1f - _e33)));
return _e36;
}
fn layer(p: ptr<function, vec4<f32>>, c: ptr<function, vec4<f32>>, r: ptr<function, f32>, x: ptr<function, f32>) -> vec4<f32> {
var k: f32;
var s: f32;
let _e35 = (*r);
let _e37 = (*r);
let _e39 = (*x);
k = smoothstep((_e35 - 0.0015f), (_e37 + 0.0015f), _e39);
let _e42 = (*c)[3u];
let _e44 = k;
let _e46 = (*x);
let _e47 = (*r);
s = (((0.32f * _e42) * _e44) * (1f - smoothstep(0f, 0.03f, (_e46 - _e47))));
let _e52 = (*p);
let _e53 = s;
let _e56 = s;
(*p) = ((_e52 * (1f - _e53)) + vec4<f32>(0f, 0f, 0f, _e56));
let _e60 = (*c)[3u];
let _e61 = k;
k = (_e60 * (1f - _e61));
let _e64 = (*p);
let _e65 = k;
let _e68 = (*c);
let _e69 = _e68.xyz;
let _e74 = k;
return ((_e64 * (1f - _e65)) + (vec4<f32>(_e69.x, _e69.y, _e69.z, 1f) * _e74));
}
fn radius(t: ptr<function, f32>, R: ptr<function, f32>) -> f32 {
var u: f32;
let _e32 = (*t);
u = (1f - _e32);
let _e34 = (*R);
let _e35 = (*t);
let _e36 = u;
let _e37 = u;
let _e39 = u;
return mix(-0.0315f, _e34, mix(_e35, (1f - ((_e36 * _e37) * _e39)), 0.8f));
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e31 = (*uv_1)[0u];
let _e33 = (*uv_1)[1u];
let _e36 = gl_from(vec2<f32>(_e31, (1f - _e33)));
return _e36;
}
fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e30 = (*v);
let _e31 = abs(_e30);
let _e32 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e31 - (floor((_e31 / _e32)) * _e32)))));
}
fn phase(s_1: ptr<function, f32>, d: ptr<function, f32>) -> f32 {
let _e32 = nsh.progress;
let _e33 = (*s_1);
let _e35 = (*d);
return clamp(((_e32 - _e33) / _e35), 0f, 1f);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var asp: vec2<f32>;
var x_1: f32;
var R_1: f32;
var k_1: f32;
var d_1: f32;
var t_1: f32;
var param: f32;
var param_1: f32;
var a: vec4<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
var p_1: vec4<f32>;
var param_4: f32;
var param_5: f32;
var param_6: vec4<f32>;
var param_7: vec4<f32>;
var param_8: f32;
var param_9: f32;
var param_10: f32;
var param_11: f32;
var param_12: f32;
var param_13: f32;
var param_14: vec4<f32>;
var param_15: vec4<f32>;
var param_16: f32;
var param_17: f32;
var r_1: f32;
var param_18: f32;
var param_19: f32;
var param_20: f32;
var param_21: f32;
var param_22: vec4<f32>;
var param_23: vec4<f32>;
var param_24: f32;
var param_25: f32;
var param_26: f32;
var param_27: f32;
var h: f32;
var param_28: f32;
var param_29: f32;
var u_1: f32;
var b: vec4<f32>;
var param_30: vec2<f32>;
var param_31: vec2<f32>;
var s_2: f32;
var q: vec4<f32>;
var local: vec4<f32>;
let _e78 = (nsh.size.x / nsh.size.y);
asp = vec2<f32>(_e78, 1f);
let _e80 = (*uv_2);
let _e82 = uniforms.center;
let _e84 = asp;
x_1 = length(((_e80 - _e82) * _e84));
let _e88 = uniforms.center;
let _e90 = uniforms.center;
let _e94 = asp;
R_1 = ((length((max(_e88, (vec2(1f) - _e90)) * _e94)) + 0.03f) + 0.0015f);
let _e100 = uniforms.stagger;
k_1 = clamp(_e100, 0f, 1f);
let _e102 = k_1;
d_1 = (1f / (1f + (3f * _e102)));
param = 0f;
let _e106 = d_1;
param_1 = _e106;
let _e107 = phase((&param), (&param_1));
t_1 = _e107;
let _e109 = uniforms.center;
let _e110 = (*uv_2);
let _e112 = uniforms.center;
let _e114 = t_1;
let _e116 = t_1;
param_2 = (_e109 + ((_e110 - _e112) / vec2((1f + ((0.06f * _e114) * (2f - _e116))))));
let _e123 = mirror((&param_2));
param_3 = _e123;
let _e124 = getFromColor((&param_3));
a = _e124;
let _e125 = a;
let _e128 = a[3u];
let _e129 = (_e125.xyz * _e128);
let _e131 = a[3u];
p_1 = vec4<f32>(_e129.x, _e129.y, _e129.z, _e131);
let _e136 = t_1;
param_4 = _e136;
let _e137 = R_1;
param_5 = _e137;
let _e138 = radius((&param_4), (&param_5));
let _e139 = p_1;
param_6 = _e139;
let _e141 = uniforms.color1;
param_7 = _e141;
param_8 = _e138;
let _e142 = x_1;
param_9 = _e142;
let _e143 = layer((&param_6), (&param_7), (&param_8), (&param_9));
p_1 = _e143;
let _e144 = k_1;
let _e145 = d_1;
param_10 = (_e144 * _e145);
let _e147 = d_1;
param_11 = _e147;
let _e148 = phase((&param_10), (&param_11));
param_12 = _e148;
let _e149 = R_1;
param_13 = _e149;
let _e150 = radius((&param_12), (&param_13));
let _e151 = p_1;
param_14 = _e151;
let _e153 = uniforms.color2;
param_15 = _e153;
param_16 = _e150;
let _e154 = x_1;
param_17 = _e154;
let _e155 = layer((&param_14), (&param_15), (&param_16), (&param_17));
p_1 = _e155;
let _e156 = k_1;
let _e158 = d_1;
param_18 = ((2f * _e156) * _e158);
let _e160 = d_1;
param_19 = _e160;
let _e161 = phase((&param_18), (&param_19));
param_20 = _e161;
let _e162 = R_1;
param_21 = _e162;
let _e163 = radius((&param_20), (&param_21));
r_1 = _e163;
let _e164 = p_1;
param_22 = _e164;
let _e166 = uniforms.color3;
param_23 = _e166;
let _e167 = r_1;
param_24 = _e167;
let _e168 = x_1;
param_25 = _e168;
let _e169 = layer((&param_22), (&param_23), (&param_24), (&param_25));
p_1 = _e169;
let _e170 = k_1;
let _e172 = d_1;
param_26 = ((3f * _e170) * _e172);
let _e174 = d_1;
param_27 = _e174;
let _e175 = phase((&param_26), (&param_27));
t_1 = _e175;
let _e176 = t_1;
param_28 = _e176;
let _e177 = R_1;
param_29 = _e177;
let _e178 = radius((&param_28), (&param_29));
h = _e178;
let _e179 = t_1;
u_1 = (1f - _e179);
let _e182 = uniforms.center;
let _e183 = (*uv_2);
let _e185 = uniforms.center;
let _e187 = u_1;
let _e189 = u_1;
let _e191 = t_1;
param_30 = (_e182 + ((_e183 - _e185) / vec2((1f + (((0.14f * _e187) * _e189) * (1f - (2.4f * _e191)))))));
let _e199 = mirror((&param_30));
param_31 = _e199;
let _e200 = getToColor((&param_31));
b = _e200;
let _e203 = uniforms.color3[3u];
let _e205 = r_1;
let _e206 = h;
let _e211 = h;
let _e212 = x_1;
s_2 = (((0.32f * _e203) * clamp(((_e205 - _e206) / 0.03f), 0f, 1f)) * (1f - smoothstep(0f, 0.03f, (_e211 - _e212))));
let _e217 = b;
let _e220 = b[3u];
let _e222 = s_2;
let _e224 = ((_e217.xyz * _e220) * (1f - _e222));
let _e226 = b[3u];
let _e227 = s_2;
let _e230 = s_2;
q = vec4<f32>(_e224.x, _e224.y, _e224.z, ((_e226 * (1f - _e227)) + _e230));
let _e236 = p_1;
let _e237 = q;
let _e238 = h;
let _e240 = h;
let _e242 = x_1;
p_1 = mix(_e236, _e237, vec4((1f - smoothstep((_e238 - 0.0015f), (_e240 + 0.0015f), _e242))));
let _e248 = p_1[3u];
if (_e248 > 0f) {
let _e250 = p_1;
let _e253 = p_1[3u];
let _e255 = (_e250.xyz / vec3(_e253));
let _e257 = p_1[3u];
local = vec4<f32>(_e255.x, _e255.y, _e255.z, _e257);
} else {
local = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e262 = local;
return _e262;
}
`,
  },
  ColorPanelWipe: {
    author: "gre",
    licence: "MIT",
    params: {
      direction: { kind: "vector", value: [1, 0] },
      panels: { kind: "integer", value: 3, min: 1, max: 3 },
      color1: { kind: "color", value: [0.98, 0.76, 0.22, 1] },
      color2: { kind: "color", value: [0.93, 0.33, 0.36, 1] },
      color3: { kind: "color", value: [0.16, 0.2, 0.42, 1] },
      stagger: { kind: "number", value: 0.35, min: 0, max: 1 },
      skew: { kind: "number", value: 0.25, min: -1, max: 1 },
    },
    source: `// ColorPanelWipe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/ColorPanelWipe.glsl
// Author: gre
// License: MIT
// Description: Solid color panels, slightly staggered, sweep across and cover the frame, then sweep off the far side and reveal the incoming image
struct Uniforms {
direction: vec2<f32>,
panels: i32,
color1: vec4<f32>,
color2: vec4<f32>,
color3: vec4<f32>,
stagger: f32,
skew: f32,
}
fn cover(x: ptr<function, f32>, back: ptr<function, f32>, front: ptr<function, f32>) -> f32 {
let _e36 = (*back);
let _e38 = (*back);
let _e40 = (*x);
let _e42 = (*front);
let _e44 = (*front);
let _e46 = (*x);
return (smoothstep((_e36 - 0.0015f), (_e38 + 0.0015f), _e40) * (1f - smoothstep((_e42 - 0.0015f), (_e44 + 0.0015f), _e46)));
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e35 = (*uv)[0u];
let _e37 = (*uv)[1u];
let _e40 = gl_from(vec2<f32>(_e35, (1f - _e37)));
return _e40;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e35 = (*uv_1)[0u];
let _e37 = (*uv_1)[1u];
let _e40 = gl_to(vec2<f32>(_e35, (1f - _e37)));
return _e40;
}
fn ease(t: ptr<function, f32>) -> f32 {
var s: f32;
var u: f32;
let _e36 = (*t);
s = clamp(_e36, 0f, 1f);
let _e38 = s;
let _e39 = s;
let _e41 = s;
u = (1f - ((_e38 * _e39) * (3f - (2f * _e41))));
let _e46 = u;
let _e47 = u;
let _e49 = u;
return (1f - ((_e46 * _e47) * _e49));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var dir: vec2<f32>;
var local: vec2<f32>;
var p: vec2<f32>;
var k: f32;
var a: vec2<f32>;
var x_1: f32;
var e: f32;
var start: f32;
var span: f32;
var n: i32;
var local_1: i32;
var local_2: i32;
var m: f32;
var st: f32;
var d: vec2<f32>;
var front0_: f32;
var param: f32;
var back0_: f32;
var param_1: f32;
var c: vec4<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
var param_4: f32;
var param_5: f32;
var param_6: f32;
var i: i32;
var t_1: vec2<f32>;
var front_1: f32;
var param_7: f32;
var back_1: f32;
var param_8: f32;
var local_3: vec4<f32>;
var param_9: f32;
var param_10: f32;
var param_11: f32;
let _e70 = uniforms.direction;
if (length(_e70) > 0f) {
let _e74 = uniforms.direction;
local = normalize(_e74);
} else {
local = vec2<f32>(1f, 0f);
}
let _e76 = local;
dir = _e76;
let _e77 = (*uv_2);
let _e81 = (nsh.size.x / nsh.size.y);
p = ((_e77 - vec2(0.5f)) * vec2<f32>(_e81, 1f));
let _e85 = uniforms.skew;
k = clamp(_e85, -1f, 1f);
let _e87 = dir;
let _e88 = k;
let _e90 = dir[1u];
let _e93 = dir[0u];
let _e97 = k;
let _e98 = k;
a = ((_e87 + (vec2<f32>(-(_e90), _e93) * _e88)) / vec2(sqrt((1f + (_e97 * _e98)))));
let _e104 = p;
let _e105 = a;
x_1 = dot(_e104, _e105);
let _e108 = a[0u];
let _e111 = (nsh.size.x / nsh.size.y);
let _e114 = a[1u];
e = (0.5f * ((abs(_e108) * _e111) + abs(_e114)));
let _e118 = e;
start = (-(_e118) - 0.003f);
let _e121 = e;
span = (2f * (_e121 + 0.003f));
let _e125 = uniforms.panels;
if (_e125 < 1i) {
local_1 = 1i;
} else {
let _e128 = uniforms.panels;
if (_e128 > 3i) {
local_2 = 3i;
} else {
let _e131 = uniforms.panels;
local_2 = _e131;
}
let _e132 = local_2;
local_1 = _e132;
}
let _e133 = local_1;
n = _e133;
let _e134 = n;
m = f32((_e134 - 1i));
let _e138 = uniforms.stagger;
st = clamp(_e138, 0f, 1f);
let _e140 = m;
let _e141 = st;
d = (vec2<f32>(0.45f, 0.53f) / vec2((1f + (_e140 * _e141))));
let _e146 = start;
let _e147 = span;
let _e149 = nsh.progress;
let _e151 = d[0u];
param = (_e149 / _e151);
let _e153 = ease((&param));
front0_ = (_e146 + (_e147 * _e153));
let _e156 = start;
let _e157 = span;
let _e159 = nsh.progress;
let _e162 = d[1u];
let _e165 = d[1u];
param_1 = (((_e159 - 1f) + _e162) / _e165);
let _e167 = ease((&param_1));
back0_ = (_e156 + (_e157 * _e167));
let _e170 = (*uv_2);
param_2 = _e170;
let _e171 = getToColor((&param_2));
let _e172 = (*uv_2);
param_3 = _e172;
let _e173 = getFromColor((&param_3));
let _e174 = front0_;
let _e175 = back0_;
let _e178 = x_1;
c = mix(_e171, _e173, vec4(step((0.5f * (_e174 + _e175)), _e178)));
let _e182 = c;
let _e184 = uniforms.color1;
let _e185 = x_1;
param_4 = _e185;
let _e186 = back0_;
param_5 = _e186;
let _e187 = front0_;
param_6 = _e187;
let _e188 = cover((&param_4), (&param_5), (&param_6));
c = mix(_e182, _e184, vec4(_e188));
i = 1i;
loop {
let _e191 = i;
if (_e191 < 3i) {
let _e193 = i;
let _e194 = n;
if (_e193 < _e194) {
let _e196 = i;
let _e198 = st;
let _e200 = d;
t_1 = (_e200 * (f32(_e196) * _e198));
let _e202 = start;
let _e203 = span;
let _e205 = nsh.progress;
let _e207 = t_1[0u];
let _e210 = d[0u];
param_7 = ((_e205 - _e207) / _e210);
let _e212 = ease((&param_7));
front_1 = (_e202 + (_e203 * _e212));
let _e215 = start;
let _e216 = span;
let _e218 = nsh.progress;
let _e221 = d[1u];
let _e224 = t_1[1u];
let _e227 = d[1u];
param_8 = ((((_e218 - 1f) + _e221) + _e224) / _e227);
let _e229 = ease((&param_8));
back_1 = (_e215 + (_e216 * _e229));
let _e232 = c;
let _e233 = i;
if (_e233 == 1i) {
let _e236 = uniforms.color2;
local_3 = _e236;
} else {
let _e238 = uniforms.color3;
local_3 = _e238;
}
let _e239 = local_3;
let _e240 = x_1;
param_9 = _e240;
let _e241 = back_1;
param_10 = _e241;
let _e242 = front_1;
param_11 = _e242;
let _e243 = cover((&param_9), (&param_10), (&param_11));
c = mix(_e232, _e239, vec4(_e243));
}
continue;
} else {
break;
}
continuing {
let _e246 = i;
i = (_e246 + 1i);
}
}
let _e249 = c[3u];
let _e251 = c;
return select(vec4<f32>(0f, 0f, 0f, 0f), _e251, vec4((_e249 > 0f)));
}
`,
  },
  Crumple: {
    author: "gre",
    licence: "MIT",
    params: {
      creases: { kind: "integer", value: 16, min: 1, max: 32 },
      size: { kind: "number", value: 0.2, min: 0.05, max: 0.4 },
      direction: { kind: "vector", value: [1, 0.4] },
      paper: { kind: "color", value: [0.96, 0.95, 0.91, 1] },
      shadow: { kind: "color", value: [0, 0, 0, 0.45] },
    },
    source: `// Crumple — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Crumple.glsl
// Author: gre
// License: MIT
// Description: The outgoing image crumples into a creased paper ball, shaded along its folds, which is then tossed away to reveal the incoming image
struct Uniforms {
creases: i32,
size: f32,
direction: vec2<f32>,
paper: vec4<f32>,
shadow: vec4<f32>,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e84 = (*uv)[0u];
let _e86 = (*uv)[1u];
let _e89 = gl_from(vec2<f32>(_e84, (1f - _e86)));
return _e89;
}
fn hash2(p: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e83 = (*p);
let _e85 = (*p);
(*p) = vec2<f32>(dot(_e83, vec2<f32>(127.1f, 311.7f)), dot(_e85, vec2<f32>(269.5f, 183.3f)));
let _e88 = (*p);
return fract((sin(_e88) * 43758.547f));
}
fn fold(x: ptr<function, vec2<f32>>, seed: ptr<function, f32>, n: ptr<function, i32>, span: ptr<function, vec2<f32>>, len: ptr<function, f32>, c: ptr<function, f32>, px: ptr<function, f32>, weight: ptr<function, f32>, grad: ptr<function, vec2<f32>>, shift: ptr<function, vec2<f32>>, valley: ptr<function, f32>, ridge: ptr<function, f32>) {
var tilt: f32;
var i: i32;
var fi: f32;
var h: vec2<f32>;
var param: vec2<f32>;
var g: vec2<f32>;
var param_1: vec2<f32>;
var o: vec2<f32>;
var nrm: vec2<f32>;
var d: f32;
var along: f32;
var l: f32;
var start: f32;
var act: f32;
var amp: f32;
var side: f32;
var line: f32;
let _e111 = (*n);
tilt = (2f / sqrt(f32(_e111)));
i = 0i;
loop {
let _e115 = i;
if (_e115 < 32i) {
let _e117 = i;
let _e118 = (*n);
if (_e117 >= _e118) {
break;
}
let _e120 = i;
fi = f32(_e120);
let _e122 = fi;
let _e123 = (*seed);
param = vec2<f32>(_e122, _e123);
let _e125 = hash2((&param));
h = _e125;
let _e126 = fi;
let _e127 = (*seed);
param_1 = vec2<f32>(_e126, (_e127 + 11.8f));
let _e130 = hash2((&param_1));
g = _e130;
let _e131 = h;
let _e135 = (*span);
o = (((_e131 - vec2(0.5f)) * 2f) * _e135);
let _e138 = g[0u];
let _e142 = g[0u];
nrm = vec2<f32>(cos((6.2831855f * _e138)), sin((6.2831855f * _e142)));
let _e146 = (*x);
let _e147 = o;
let _e149 = nrm;
d = dot((_e146 - _e147), _e149);
let _e151 = (*x);
let _e152 = o;
let _e155 = nrm[1u];
let _e158 = nrm[0u];
along = dot((_e151 - _e152), vec2<f32>(-(_e155), _e158));
let _e161 = (*len);
let _e163 = g[1u];
l = (_e161 * (0.5f + _e163));
let _e166 = fi;
let _e168 = (*n);
start = ((0.4f * _e166) / f32(_e168));
let _e171 = (*weight);
let _e172 = start;
let _e173 = start;
let _e175 = (*c);
let _e178 = l;
let _e180 = l;
let _e181 = along;
act = ((_e171 * smoothstep(_e172, (_e173 + 0.3f), _e175)) * (1f - smoothstep((0.5f * _e178), _e180, abs(_e181))));
let _e187 = h[0u];
let _e191 = h[1u];
amp = (select(-1f, 1f, (_e187 > 0.5f)) * (0.5f + (0.5f * _e191)));
let _e195 = d;
let _e196 = d;
let _e198 = (*px);
side = (_e195 / (abs(_e196) + _e198));
let _e201 = act;
let _e202 = amp;
let _e204 = side;
let _e206 = nrm;
let _e208 = tilt;
let _e210 = (*grad);
(*grad) = (_e210 + ((_e206 * ((_e201 * _e202) * _e204)) * _e208));
let _e212 = act;
let _e214 = side;
let _e216 = nrm;
let _e218 = (*shift);
(*shift) = (_e218 + (_e216 * ((_e212 * 0.03f) * _e214)));
let _e220 = (*px);
let _e222 = d;
line = (1f - smoothstep(0f, (2f * _e220), abs(_e222)));
let _e226 = amp;
if (_e226 < 0f) {
let _e228 = act;
let _e229 = line;
let _e231 = (*valley);
(*valley) = (_e231 + (_e228 * _e229));
} else {
let _e233 = act;
let _e234 = line;
let _e236 = amp;
let _e238 = (*ridge);
(*ridge) = (_e238 + ((_e233 * _e234) * _e236));
}
continue;
} else {
break;
}
continuing {
let _e240 = i;
i = (_e240 + 1i);
}
}
return;
}
fn frame(a: ptr<function, vec2<f32>>) -> f32 {
let _e84 = (nsh.size.x / nsh.size.y);
let _e87 = (*a)[0u];
let _e92 = (*a)[1u];
return min(((0.5f * _e84) / max(abs(_e87), 0.0001f)), (0.5f / max(abs(_e92), 0.0001f)));
}
fn outline(a_1: ptr<function, vec2<f32>>, c_1: ptr<function, f32>, k: ptr<function, f32>, radius: ptr<function, f32>) -> f32 {
var rect: f32;
var param_2: vec2<f32>;
var th: f32;
var buckle: f32;
var i_1: f32;
var a0_: f32;
var a1_: f32;
var v0_: vec2<f32>;
var param_3: vec2<f32>;
var v1_: vec2<f32>;
var param_4: vec2<f32>;
var e: vec2<f32>;
var ball: f32;
let _e99 = (*a_1);
param_2 = _e99;
let _e100 = frame((&param_2));
rect = _e100;
let _e102 = (*a_1)[1u];
let _e104 = (*a_1)[0u];
th = atan2(_e102, _e104);
let _e106 = th;
let _e113 = th;
let _e120 = th;
buckle = (((0.03f + (0.05f * abs(sin(((4f * _e106) + 0.7f))))) + (0.03f * abs(sin(((9f * _e113) + 2f))))) + (0.015f * abs(sin(((23f * _e120) + 1.3f)))));
let _e127 = th;
i_1 = floor((((_e127 / 6.2831855f) + 0.5f) * 9f));
let _e132 = i_1;
a0_ = ((((_e132 * 2f) * 3.1415927f) / 9f) - 3.1415927f);
let _e137 = a0_;
a1_ = (_e137 + 0.6981317f);
let _e139 = a0_;
let _e141 = a0_;
let _e144 = i_1;
param_3 = vec2<f32>((_e144 - (floor((_e144 / 9f)) * 9f)), 3f);
let _e150 = hash2((&param_3));
v0_ = (vec2<f32>(cos(_e139), sin(_e141)) * (0.78f + (0.27f * _e150.x)));
let _e155 = a1_;
let _e157 = a1_;
let _e160 = i_1;
let _e161 = (_e160 + 1f);
param_4 = vec2<f32>((_e161 - (floor((_e161 / 9f)) * 9f)), 3f);
let _e167 = hash2((&param_4));
v1_ = (vec2<f32>(cos(_e155), sin(_e157)) * (0.78f + (0.27f * _e167.x)));
let _e172 = v1_;
let _e173 = v0_;
e = (_e172 - _e173);
let _e175 = (*radius);
let _e177 = v0_[0u];
let _e179 = e[1u];
let _e182 = v0_[1u];
let _e184 = e[0u];
let _e189 = (*a_1)[0u];
let _e191 = e[1u];
let _e194 = (*a_1)[1u];
let _e196 = e[0u];
ball = ((_e175 * ((_e177 * _e179) - (_e182 * _e184))) / ((_e189 * _e191) - (_e194 * _e196)));
let _e200 = rect;
let _e201 = (*c_1);
let _e204 = (*c_1);
let _e205 = buckle;
let _e209 = ball;
let _e210 = (*k);
return mix(((_e200 * mix(1f, 0.75f, _e201)) * (1f - (_e204 * _e205))), _e209, _e210);
}
fn rot(a_2: ptr<function, f32>) -> mat2x2<f32> {
var s: f32;
var c_2: f32;
let _e85 = (*a_2);
s = sin(_e85);
let _e87 = (*a_2);
c_2 = cos(_e87);
let _e89 = c_2;
let _e90 = s;
let _e92 = s;
let _e93 = c_2;
return mat2x2<f32>(vec2<f32>(_e89, -(_e90)), vec2<f32>(_e92, _e93));
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e84 = (*uv_1)[0u];
let _e86 = (*uv_1)[1u];
let _e89 = gl_to(vec2<f32>(_e84, (1f - _e86)));
return _e89;
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var b: vec4<f32>;
var param_5: vec2<f32>;
var c_3: f32;
var k_1: f32;
var t: f32;
var dir: vec2<f32>;
var local: vec2<f32>;
var radius_1: f32;
var reach: f32;
var bend: f32;
var center: vec2<f32>;
var angle: f32;
var lift: f32;
var p_1: vec2<f32>;
var sp: vec2<f32>;
var param_6: f32;
var sl: f32;
var sd: f32;
var local_1: vec2<f32>;
var param_7: vec2<f32>;
var param_8: f32;
var param_9: f32;
var param_10: f32;
var blur: f32;
var col: vec4<f32>;
var q: vec2<f32>;
var param_11: f32;
var l_1: f32;
var dq: vec2<f32>;
var local_2: vec2<f32>;
var edge: f32;
var param_12: vec2<f32>;
var param_13: f32;
var param_14: f32;
var param_15: f32;
var aa: f32;
var inside: f32;
var r: f32;
var rect_1: f32;
var param_16: vec2<f32>;
var s_1: vec2<f32>;
var count: i32;
var local_3: i32;
var grad_1: vec2<f32>;
var shift_1: vec2<f32>;
var valley_1: f32;
var ridge_1: f32;
var param_17: vec2<f32>;
var param_18: f32;
var param_19: i32;
var param_20: vec2<f32>;
var param_21: f32;
var param_22: f32;
var param_23: f32;
var param_24: f32;
var param_25: vec2<f32>;
var param_26: vec2<f32>;
var param_27: f32;
var param_28: f32;
var g2_: vec2<f32>;
var s2_: vec2<f32>;
var v2_: f32;
var r2_: f32;
var param_29: vec2<f32>;
var param_30: f32;
var param_31: i32;
var param_32: vec2<f32>;
var param_33: f32;
var param_34: f32;
var param_35: f32;
var param_36: f32;
var param_37: vec2<f32>;
var param_38: vec2<f32>;
var param_39: f32;
var param_40: f32;
var piece: vec2<f32>;
var rr: f32;
var sphere: vec3<f32>;
var n_1: vec3<f32>;
var param_41: f32;
var light: vec3<f32>;
var diffuse: f32;
var hv: vec3<f32>;
var spec: f32;
var level: f32;
var relief: f32;
var shade: f32;
var f: vec2<f32>;
var img: vec4<f32>;
var param_42: vec2<f32>;
var ball_1: vec4<f32>;
var m: f32;
var o_1: vec4<f32>;
var local_4: vec4<f32>;
let _e177 = (*uv_2);
param_5 = _e177;
let _e178 = getToColor((&param_5));
b = _e178;
let _e180 = nsh.progress;
c_3 = smoothstep(0f, 0.6f, _e180);
let _e183 = nsh.progress;
k_1 = smoothstep(0.1f, 0.62f, _e183);
let _e186 = nsh.progress;
t = smoothstep(0.58f, 1f, _e186);
let _e188 = t;
let _e189 = t;
t = (_e189 * _e188);
let _e192 = uniforms.direction;
if (length(_e192) > 0f) {
let _e196 = uniforms.direction;
local = normalize(_e196);
} else {
local = vec2<f32>(1f, 0f);
}
let _e198 = local;
dir = _e198;
let _e200 = uniforms.size;
let _e202 = t;
radius_1 = (max(_e200, 0.01f) * mix(1f, 0.6f, _e202));
let _e206 = dir[0u];
let _e209 = (nsh.size.x / nsh.size.y);
let _e212 = dir[1u];
let _e216 = radius_1;
reach = (((0.5f * ((abs(_e206) * _e209) + abs(_e212))) + (1.2f * _e216)) + 0.3f);
let _e221 = dir[0u];
bend = select(1f, -1f, (_e221 < 0f));
let _e224 = dir;
let _e225 = reach;
let _e227 = t;
let _e230 = dir[1u];
let _e233 = dir[0u];
let _e236 = bend;
let _e238 = t;
center = (((_e224 * _e225) * _e227) + (((vec2<f32>(-(_e230), _e233) * 0.15f) * _e236) * sin((3.1415927f * _e238))));
let _e243 = c_3;
let _e245 = bend;
let _e247 = t;
angle = ((0.6f * _e243) - ((5f * _e245) * _e247));
let _e250 = c_3;
let _e252 = t;
lift = ((0.012f * _e250) + (0.06f * _e252));
let _e255 = (*uv_2);
let _e259 = (nsh.size.x / nsh.size.y);
p_1 = ((_e255 - vec2(0.5f)) * vec2<f32>(_e259, 1f));
let _e262 = angle;
param_6 = _e262;
let _e263 = rot((&param_6));
let _e264 = p_1;
let _e265 = center;
let _e267 = lift;
sp = (_e263 * ((_e264 - _e265) - (vec2<f32>(0.6f, -1f) * _e267)));
let _e271 = sp;
sl = length(_e271);
let _e273 = sl;
let _e274 = sl;
if (_e274 > 0.00001f) {
let _e276 = sp;
let _e277 = sl;
local_1 = (_e276 / vec2(_e277));
} else {
local_1 = vec2<f32>(1f, 0f);
}
let _e280 = local_1;
param_7 = _e280;
let _e281 = c_3;
param_8 = _e281;
let _e282 = k_1;
param_9 = _e282;
let _e283 = radius_1;
param_10 = _e283;
let _e284 = outline((&param_7), (&param_8), (&param_9), (&param_10));
sd = (_e273 - _e284);
let _e286 = lift;
blur = (0.005f + (1.2f * _e286));
let _e289 = b;
let _e292 = uniforms.shadow;
let _e296 = uniforms.shadow[3u];
let _e297 = c_3;
let _e299 = blur;
let _e301 = blur;
let _e302 = sd;
let _e307 = mix(_e289.xyz, _e292.xyz, vec3(((_e296 * _e297) * (1f - smoothstep(-(_e299), _e301, _e302)))));
let _e309 = b[3u];
col = vec4<f32>(_e307.x, _e307.y, _e307.z, _e309);
let _e314 = angle;
param_11 = _e314;
let _e315 = rot((&param_11));
let _e316 = p_1;
let _e317 = center;
q = (_e315 * (_e316 - _e317));
let _e320 = q;
l_1 = length(_e320);
let _e322 = l_1;
if (_e322 > 0.00001f) {
let _e324 = q;
let _e325 = l_1;
local_2 = (_e324 / vec2(_e325));
} else {
local_2 = vec2<f32>(1f, 0f);
}
let _e328 = local_2;
dq = _e328;
let _e329 = dq;
param_12 = _e329;
let _e330 = c_3;
param_13 = _e330;
let _e331 = k_1;
param_14 = _e331;
let _e332 = radius_1;
param_15 = _e332;
let _e333 = outline((&param_12), (&param_13), (&param_14), (&param_15));
edge = _e333;
let _e335 = nsh.progress;
aa = ((0.003f * smoothstep(0f, 0.1f, _e335)) + 0.00001f);
let _e339 = aa;
let _e341 = aa;
let _e342 = l_1;
let _e343 = edge;
inside = (1f - smoothstep(-(_e339), _e341, (_e342 - _e343)));
let _e347 = inside;
if (_e347 <= 0f) {
let _e349 = col;
return _e349;
}
let _e350 = l_1;
let _e351 = edge;
r = (_e350 / _e351);
let _e353 = dq;
param_16 = _e353;
let _e354 = frame((&param_16));
rect_1 = _e354;
let _e355 = dq;
let _e356 = rect_1;
let _e358 = r;
let _e359 = r;
let _e360 = r;
let _e364 = k_1;
s_1 = ((_e355 * _e356) * mix(_e358, (_e359 * (0.6f + (0.4f * _e360))), _e364));
let _e368 = uniforms.creases;
if (_e368 < 1i) {
local_3 = 1i;
} else {
let _e371 = uniforms.creases;
local_3 = _e371;
}
let _e372 = local_3;
count = _e372;
grad_1 = vec2<f32>(0f, 0f);
shift_1 = vec2<f32>(0f, 0f);
valley_1 = 0f;
ridge_1 = 0f;
let _e374 = (nsh.size.x / nsh.size.y);
let _e377 = rect_1;
let _e379 = edge;
let _e381 = k_1;
let _e384 = s_1;
param_17 = _e384;
param_18 = 7.3f;
let _e385 = count;
param_19 = _e385;
param_20 = (vec2<f32>(_e374, 1f) * 0.45f);
param_21 = 0.6f;
let _e386 = c_3;
param_22 = _e386;
param_23 = ((0.003f * _e377) / _e379);
param_24 = (1f - (0.8f * _e381));
let _e387 = grad_1;
param_25 = _e387;
let _e388 = shift_1;
param_26 = _e388;
let _e389 = valley_1;
param_27 = _e389;
let _e390 = ridge_1;
param_28 = _e390;
fold((&param_17), (&param_18), (&param_19), (&param_20), (&param_21), (&param_22), (&param_23), (&param_24), (&param_25), (&param_26), (&param_27), (&param_28));
let _e391 = param_25;
grad_1 = _e391;
let _e392 = param_26;
shift_1 = _e392;
let _e393 = param_27;
valley_1 = _e393;
let _e394 = param_28;
ridge_1 = _e394;
g2_ = vec2<f32>(0f, 0f);
s2_ = vec2<f32>(0f, 0f);
v2_ = 0f;
r2_ = 0f;
let _e395 = q;
let _e396 = radius_1;
let _e399 = radius_1;
param_29 = (_e395 / vec2(_e396));
param_30 = 2.9f;
let _e401 = count;
param_31 = _e401;
param_32 = vec2<f32>(0.7f, 0.7f);
param_33 = 8f;
let _e402 = k_1;
param_34 = _e402;
param_35 = (0.003f / _e399);
let _e403 = k_1;
param_36 = _e403;
let _e404 = g2_;
param_37 = _e404;
let _e405 = s2_;
param_38 = _e405;
let _e406 = v2_;
param_39 = _e406;
let _e407 = r2_;
param_40 = _e407;
fold((&param_29), (&param_30), (&param_31), (&param_32), (&param_33), (&param_34), (&param_35), (&param_36), (&param_37), (&param_38), (&param_39), (&param_40));
let _e408 = param_37;
g2_ = _e408;
let _e409 = param_38;
s2_ = _e409;
let _e410 = param_39;
v2_ = _e410;
let _e411 = param_40;
r2_ = _e411;
let _e412 = g2_;
let _e414 = grad_1;
grad_1 = (_e414 + (_e412 * 0.8f));
let _e416 = s_1;
let _e417 = shift_1;
let _e419 = s2_;
piece = ((_e416 + _e417) + (_e419 * 3f));
let _e422 = l_1;
let _e423 = radius_1;
rr = clamp((_e422 / (_e423 * 1.1f)), 0f, 1f);
let _e427 = q;
let _e428 = radius_1;
let _e432 = k_1;
let _e434 = (((_e427 / vec2((_e428 * 1.1f))) * _e432) * 0.8f);
let _e435 = rr;
let _e437 = rr;
let _e439 = k_1;
sphere = vec3<f32>(_e434.x, _e434.y, sqrt((1f - (((0.64f * _e435) * _e437) * _e439))));
let _e446 = sphere;
let _e447 = grad_1;
n_1 = normalize((_e446 + vec3<f32>(_e447.x, _e447.y, 0f)));
let _e453 = angle;
param_41 = -(_e453);
let _e455 = rot((&param_41));
let _e456 = n_1;
let _e458 = (_e455 * _e456.xy);
n_1[0u] = _e458.x;
n_1[1u] = _e458.y;
light = vec3<f32>(-0.4472136f, 0.5366563f, 0.7155418f);
let _e463 = n_1;
let _e464 = light;
diffuse = max(dot(_e463, _e464), 0f);
let _e467 = light;
hv = normalize((_e467 + vec3<f32>(0f, 0f, 1f)));
let _e470 = n_1;
let _e471 = hv;
let _e476 = hv[2u];
spec = max((pow(max(dot(_e470, _e471), 0f), 20f) - pow(_e476, 20f)), 0f);
let _e481 = light[2u];
level = _e481;
let _e482 = c_3;
relief = min((2f * _e482), 1f);
let _e485 = relief;
let _e486 = diffuse;
let _e488 = level;
let _e494 = spec;
let _e496 = relief;
shade = ((1f + (_e485 * (((0.12f + _e486) / (0.12f + _e488)) - 1f))) + ((0.7f * _e494) * _e496));
let _e499 = relief;
let _e501 = valley_1;
let _e504 = shade;
shade = (_e504 - ((0.2f * _e499) * min(_e501, 1f)));
let _e506 = k_1;
let _e508 = r;
let _e512 = shade;
shade = (_e512 * (1f - ((0.3f * _e506) * smoothstep(0.6f, 1f, _e508))));
let _e514 = piece;
let _e516 = (nsh.size.x / nsh.size.y);
f = ((_e514 / vec2<f32>(_e516, 1f)) + vec2(0.5f));
let _e521 = f;
let _e522 = vec2(2f);
param_42 = (vec2(1f) - abs((vec2(1f) - (_e521 - (floor((_e521 / _e522)) * _e522)))));
let _e532 = getFromColor((&param_42));
img = _e532;
let _e533 = img;
let _e536 = uniforms.paper;
let _e538 = ridge_1;
let _e543 = uniforms.paper[3u];
let _e545 = c_3;
let _e548 = mix(_e533.xyz, _e536.xyz, vec3((((0.6f * min(_e538, 1f)) * _e543) * _e545)));
img[0u] = _e548.x;
img[1u] = _e548.y;
img[2u] = _e548.z;
let _e555 = img;
let _e557 = shade;
let _e558 = (_e555.xyz * _e557);
let _e560 = img[3u];
ball_1 = vec4<f32>(_e558.x, _e558.y, _e558.z, _e560);
let _e565 = inside;
let _e567 = ball_1[3u];
m = (_e565 * _e567);
let _e569 = col;
let _e572 = col[3u];
let _e574 = ball_1;
let _e576 = m;
let _e578 = mix((_e569.xyz * _e572), _e574.xyz, vec3(_e576));
let _e580 = col[3u];
let _e581 = m;
o_1 = vec4<f32>(_e578.x, _e578.y, _e578.z, mix(_e580, 1f, _e581));
let _e588 = o_1[3u];
if (_e588 > 0f) {
let _e590 = o_1;
let _e593 = o_1[3u];
let _e595 = (_e590.xyz / vec3(_e593));
let _e597 = o_1[3u];
local_4 = vec4<f32>(_e595.x, _e595.y, _e595.z, _e597);
} else {
local_4 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e602 = local_4;
return _e602;
}
`,
  },
  CurtainRise: {
    author: "gre",
    licence: "MIT",
    params: {
      swags: { kind: "number", value: 3, min: 1, max: 8 },
      sag: { kind: "number", value: 0.14, min: 0, max: 0.3 },
      ruffles: { kind: "number", value: 14, min: 4, max: 30 },
      shading: { kind: "number", value: 0.7, min: 0, max: 1 },
    },
    source: `// CurtainRise — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/CurtainRise.glsl
// Author: gre
// License: MIT
// Description: The outgoing image rises like a theater festoon curtain: cords lift its hem into scalloped swags while the fabric gathers into shaded ruffles, and it is drawn up out of the frame over the incoming image
struct Uniforms {
swags: f32,
sag: f32,
ruffles: f32,
shading: f32,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e48 = (*uv)[0u];
let _e50 = (*uv)[1u];
let _e53 = gl_to(vec2<f32>(_e48, (1f - _e50)));
return _e53;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e48 = (*uv_1)[0u];
let _e50 = (*uv_1)[1u];
let _e53 = gl_from(vec2<f32>(_e48, (1f - _e50)));
return _e53;
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var p: f32;
var f: f32;
var e: f32;
var s: f32;
var lift: f32;
var n: f32;
var u: f32;
var bump: f32;
var hem: f32;
var aa: f32;
var inside: f32;
var c: vec4<f32>;
var h: f32;
var q: f32;
var m: f32;
var a: f32;
var g: f32;
var v: f32;
var pull: f32;
var param: vec2<f32>;
var slope: f32;
var diffuse: f32;
var crease: f32;
var light: f32;
var depth: f32;
var to: vec4<f32>;
var param_1: vec2<f32>;
var below: f32;
var shadow: f32;
let _e77 = nsh.progress;
p = _e77;
let _e78 = p;
let _e80 = p;
let _e83 = p;
f = (1f - (((1f - _e78) * (1f - _e80)) * (1f - _e83)));
let _e87 = p;
let _e88 = p;
let _e89 = p;
let _e91 = p;
e = mix(_e87, ((_e88 * _e89) * (3f - (2f * _e91))), 0.4f);
let _e97 = uniforms.sag;
let _e98 = f;
s = (_e97 * _e98);
let _e101 = uniforms.sag;
let _e104 = e;
lift = mix(-0.01f, ((1f + _e101) + 0.08f), _e104);
let _e107 = uniforms.swags;
let _e109 = (nsh.size.x / nsh.size.y);
n = max(1f, floor(((_e107 * sqrt((_e109 / 1.78f))) + 0.5f)));
let _e117 = (*uv_2)[0u];
let _e118 = n;
u = ((fract((_e117 * _e118)) * 2f) - 1f);
let _e123 = u;
let _e124 = u;
bump = (1f - (_e123 * _e124));
let _e127 = lift;
let _e128 = s;
let _e129 = bump;
hem = (_e127 - (_e128 * _e129));
let _e132 = f;
aa = (0.002f + (0.004f * _e132));
let _e135 = hem;
let _e136 = aa;
let _e138 = hem;
let _e139 = aa;
let _e142 = (*uv_2)[1u];
inside = smoothstep((_e135 - _e136), (_e138 + _e139), _e142);
c = vec4<f32>(0f, 0f, 0f, 0f);
let _e144 = inside;
if (_e144 > 0f) {
let _e146 = hem;
h = max((1f - max(_e146, 0f)), 0.0001f);
let _e151 = (*uv_2)[1u];
let _e153 = h;
q = clamp(((1f - _e151) / _e153), 0f, 1f);
let _e157 = uniforms.ruffles;
let _e161 = h;
m = min(max(1f, floor((_e157 + 0.5f))), (_e161 / 0.02f));
let _e164 = m;
let _e166 = q;
a = ((6.2831855f * _e164) * _e166);
let _e168 = f;
let _e170 = h;
let _e176 = bump;
g = (((0.85f * _e168) * min(1f, (0.3f + (5f * (1f - _e170))))) * (0.6f + (0.4f * _e176)));
let _e180 = q;
let _e181 = g;
let _e182 = a;
let _e185 = m;
v = clamp((_e180 + ((_e181 * sin(_e182)) / (6.2831855f * _e185))), 0f, 1f);
let _e190 = f;
let _e192 = q;
let _e194 = q;
let _e196 = u;
let _e200 = n;
pull = (((((0.25f * _e190) * _e192) * _e194) * sin((3.1415927f * _e196))) / (3.1415927f * _e200));
let _e204 = (*uv_2)[0u];
let _e205 = pull;
let _e207 = v;
param = vec2<f32>((_e204 - _e205), (1f - _e207));
let _e210 = getFromColor((&param));
c = _e210;
let _e211 = g;
let _e213 = a;
slope = ((2.5f * _e211) * cos(_e213));
let _e216 = slope;
let _e219 = slope;
let _e220 = slope;
diffuse = ((1f - (0.35f * _e216)) / sqrt((1f + (_e219 * _e220))));
let _e225 = a;
crease = (0.5f + (0.5f * sin(_e225)));
let _e229 = diffuse;
let _e230 = crease;
let _e232 = crease;
let _e237 = uniforms.shading;
let _e238 = g;
light = mix(1f, (_e229 * (1f - ((0.45f * _e230) * _e232))), (_e237 * _e238));
let _e242 = uniforms.shading;
let _e244 = g;
let _e246 = a;
let _e251 = light;
light = (_e251 + (((0.18f * _e242) * _e244) * smoothstep(0.4f, 1f, -(cos(_e246)))));
let _e253 = f;
let _e254 = q;
let _e256 = q;
depth = ((_e253 * _e254) * (0.3f + (0.7f * _e256)));
let _e261 = uniforms.shading;
let _e262 = depth;
let _e264 = u;
let _e266 = u;
let _e268 = u;
let _e278 = light;
light = (_e278 * (1f - ((_e261 * _e262) * (((0.35f * _e264) * _e266) + (0.5f * exp((-((1f - abs(_e268))) * 14f)))))));
let _e281 = uniforms.shading;
let _e283 = f;
let _e286 = (*uv_2)[1u];
let _e287 = hem;
let _e294 = light;
light = (_e294 * (1f - (((0.35f * _e281) * _e283) * exp((-((_e286 - _e287)) * 120f)))));
let _e296 = light;
let _e297 = c;
let _e299 = (_e297.xyz * _e296);
c[0u] = _e299.x;
c[1u] = _e299.y;
c[2u] = _e299.z;
let _e306 = inside;
if (_e306 >= 1f) {
let _e308 = c;
return _e308;
}
}
let _e309 = (*uv_2);
param_1 = _e309;
let _e310 = getToColor((&param_1));
to = _e310;
let _e311 = hem;
let _e313 = (*uv_2)[1u];
below = max((_e311 - _e313), 0f);
let _e317 = uniforms.shading;
let _e319 = below;
let _e324 = lift;
let _e327 = lift;
let _e328 = s;
shadow = ((((0.6f * _e317) * exp((-(_e319) * 22f))) * smoothstep(0f, 0.05f, _e324)) * (1f - smoothstep(1f, 1.06f, (_e327 - _e328))));
let _e333 = shadow;
let _e335 = to;
let _e337 = (_e335.xyz * (1f - _e333));
to[0u] = _e337.x;
to[1u] = _e337.y;
to[2u] = _e337.z;
let _e344 = to;
let _e345 = c;
let _e346 = inside;
return mix(_e344, _e345, vec4(_e346));
}
`,
  },
  Curtains: {
    author: "gre",
    licence: "MIT",
    params: {
      folds: { kind: "number", value: 7, min: 1, max: 16 },
      shading: { kind: "number", value: 0.7, min: 0, max: 1 },
      bunch: { kind: "number", value: 0.12, min: 0, max: 0.4 },
      sway: { kind: "number", value: 0.4, min: 0, max: 1 },
    },
    source: `// Curtains — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Curtains.glsl
// Author: gre
// License: MIT
// Description: The outgoing image parts in the middle like stage curtains, gathering into shaded folds as it is pulled to the sides
struct Uniforms {
folds: f32,
shading: f32,
bunch: f32,
sway: f32,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e32 = (*uv)[0u];
let _e34 = (*uv)[1u];
let _e37 = gl_from(vec2<f32>(_e32, (1f - _e34)));
return _e37;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e32 = (*uv_1)[0u];
let _e34 = (*uv_1)[1u];
let _e37 = gl_to(vec2<f32>(_e32, (1f - _e34)));
return _e37;
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var lag: f32;
var p: f32;
var open: f32;
var edge: f32;
var w: f32;
var x: f32;
var to: vec4<f32>;
var param: vec2<f32>;
var shadow: f32;
var t: f32;
var n: f32;
var a: f32;
var f: f32;
var gather: f32;
var s: f32;
var c: vec4<f32>;
var local: f32;
var param_1: vec2<f32>;
var slope: f32;
var diffuse: f32;
var crease: f32;
var light: f32;
let _e54 = uniforms.sway;
let _e56 = (*uv_2)[1u];
lag = (_e54 * (1f - _e56));
let _e60 = nsh.progress;
let _e61 = lag;
let _e63 = nsh.progress;
p = (_e60 * (1f - (_e61 * (1f - _e63))));
let _e68 = p;
let _e69 = p;
let _e70 = p;
let _e72 = p;
open = mix(_e68, ((_e69 * _e70) * (3f - (2f * _e72))), 0.75f);
let _e78 = uniforms.bunch;
let _e80 = open;
let _e82 = open;
edge = ((-(_e78) * _e80) * _e82);
let _e85 = uniforms.bunch;
let _e86 = open;
w = mix(0.5f, _e85, _e86);
let _e89 = (*uv_2)[0u];
let _e91 = (*uv_2)[0u];
let _e94 = edge;
x = (min(_e89, (1f - _e91)) - _e94);
let _e96 = x;
let _e97 = w;
if (_e96 >= _e97) {
let _e99 = (*uv_2);
param = _e99;
let _e100 = getToColor((&param));
to = _e100;
let _e101 = w;
let _e102 = x;
let _e107 = edge;
let _e108 = w;
shadow = ((0.4f * exp(((_e101 - _e102) * 25f))) * clamp(((_e107 + _e108) * 20f), 0f, 1f));
let _e113 = to;
let _e115 = shadow;
let _e116 = open;
let _e119 = (_e113.xyz * (1f - (_e115 * _e116)));
let _e121 = to[3u];
return vec4<f32>(_e119.x, _e119.y, _e119.z, _e121);
}
let _e126 = x;
let _e127 = w;
t = (_e126 / _e127);
let _e130 = uniforms.folds;
let _e132 = (nsh.size.x / nsh.size.y);
n = max(1f, floor(((_e130 * min(_e132, 1f)) + 0.5f)));
let _e138 = n;
let _e140 = t;
a = ((6.2831855f * _e138) * _e140);
let _e142 = open;
let _e144 = open;
let _e147 = open;
f = (1f - (((1f - _e142) * (1f - _e144)) * (1f - _e147)));
let _e151 = f;
gather = (0.92f * _e151);
let _e153 = t;
let _e154 = gather;
let _e155 = a;
let _e158 = n;
s = (0.5f * (_e153 + ((_e154 * sin(_e155)) / (6.2831855f * _e158))));
let _e164 = (*uv_2)[0u];
if (_e164 < 0.5f) {
let _e166 = s;
local = _e166;
} else {
let _e167 = s;
local = (1f - _e167);
}
let _e169 = local;
let _e171 = (*uv_2)[1u];
param_1 = vec2<f32>(_e169, _e171);
let _e173 = getFromColor((&param_1));
c = _e173;
let _e174 = gather;
let _e176 = a;
let _e180 = (*uv_2)[0u];
slope = (((3f * _e174) * cos(_e176)) * select(-1f, 1f, (_e180 < 0.5f)));
let _e184 = slope;
let _e187 = slope;
let _e188 = slope;
diffuse = ((1f + (0.5f * _e184)) / sqrt((1.25f * (1f + (_e187 * _e188)))));
let _e194 = a;
crease = (0.5f + (0.5f * sin(_e194)));
let _e198 = diffuse;
let _e199 = crease;
let _e201 = crease;
let _e206 = uniforms.shading;
let _e207 = f;
light = mix(1f, (_e198 * (1f - ((0.6f * _e199) * _e201))), (_e206 * _e207));
let _e210 = c;
let _e212 = light;
let _e213 = (_e210.xyz * _e212);
let _e215 = c[3u];
return vec4<f32>(_e213.x, _e213.y, _e213.z, _e215);
}
`,
  },
  CylinderRoll: {
    author: "gre",
    licence: "MIT",
    params: {
      curvature: { kind: "number", value: 0.8, min: 0, max: 1 },
      blur: { kind: "number", value: 0.5, min: 0, max: 1 },
      shading: { kind: "number", value: 0.6, min: 0, max: 1 },
      chroma: { kind: "number", value: 0.5, min: 0, max: 1 },
      downward: { kind: "boolean", value: false },
    },
    source: `// CylinderRoll — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/CylinderRoll.glsl
// Author: gre
// License: MIT
// Description: The frame wraps around a drum that rolls up, the outgoing image turning away over its top in a motion blur and the incoming one coming around from below and unrolling flat
struct Uniforms {
curvature: f32,
blur: f32,
shading: f32,
chroma: f32,
downward: i32,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e45 = (*uv)[0u];
let _e47 = (*uv)[1u];
let _e50 = gl_from(vec2<f32>(_e45, (1f - _e47)));
return _e50;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e45 = (*uv_1)[0u];
let _e47 = (*uv_1)[1u];
let _e50 = gl_to(vec2<f32>(_e45, (1f - _e47)));
return _e50;
}
fn fold(v: ptr<function, f32>) -> f32 {
let _e44 = (*v);
return (1f - abs((1f - (_e44 - (floor((_e44 / 2f)) * 2f)))));
}
fn strip(x: ptr<function, f32>, v_1: ptr<function, f32>) -> vec4<f32> {
var local: bool;
var local_1: f32;
var param: f32;
var param_1: vec2<f32>;
var param_2: f32;
var param_3: vec2<f32>;
let _e52 = uniforms.downward;
if (_e52 != 0i) {
let _e54 = (*v_1);
local = (_e54 > 1f);
} else {
let _e56 = (*v_1);
local = (_e56 < 0f);
}
let _e58 = local;
if _e58 {
let _e59 = (*x);
let _e61 = uniforms.downward;
if (_e61 != 0i) {
let _e63 = (*v_1);
local_1 = (_e63 - 1f);
} else {
let _e65 = (*v_1);
local_1 = (_e65 + 1f);
}
let _e67 = local_1;
param = _e67;
let _e68 = fold((&param));
param_1 = vec2<f32>(_e59, _e68);
let _e70 = getToColor((&param_1));
return _e70;
}
let _e71 = (*x);
let _e72 = (*v_1);
param_2 = _e72;
let _e73 = fold((&param_2));
param_3 = vec2<f32>(_e71, _e73);
let _e75 = getFromColor((&param_3));
return _e75;
}
fn hash(c: ptr<function, vec2<f32>>) -> f32 {
var q: vec2<f32>;
let _e45 = (*c);
q = fract((_e45 * vec2<f32>(0.1031f, 0.103f)));
let _e48 = q;
let _e49 = q;
let _e54 = q;
q = (_e54 + vec2(dot(_e48, (_e49.yx + vec2(33.33f)))));
let _e58 = q[0u];
let _e60 = q[1u];
let _e63 = q[0u];
return fract(((_e58 + _e60) * _e63));
}
fn angleAt(c_1: ptr<function, f32>) -> f32 {
let _e44 = (*c_1);
(*c_1) = clamp(_e44, -0.40833333f, 0.40833333f);
let _e46 = (*c_1);
let _e48 = (*c_1);
let _e49 = (*c_1);
let _e55 = (*c_1);
return (asin(((_e46 * 2.6f) / sqrt((1f + (_e48 * _e49))))) - atan(_e55));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var p: f32;
var h: f32;
var e: f32;
var roll: f32;
var local_2: f32;
var h3_: f32;
var peak: f32;
var bend: f32;
var local_3: f32;
var phi: f32;
var arcK: f32;
var edgeY: f32;
var n: vec2<f32>;
var xr: f32;
var yn: f32;
var theta: f32;
var param_4: f32;
var thetaCorner: f32;
var param_5: f32;
var width: f32;
var zoom: f32;
var x_1: f32;
var facing: f32;
var light: f32;
var v_2: f32;
var local_4: f32;
var len: f32;
var split: f32;
var jitter: f32;
var param_6: vec2<f32>;
var color: vec3<f32>;
var weight: vec3<f32>;
var alpha: f32;
var i: i32;
var t: f32;
var img: vec4<f32>;
var param_7: f32;
var param_8: f32;
var w: vec3<f32>;
let _e84 = nsh.progress;
p = _e84;
let _e85 = p;
h = (1f - abs(((2f * _e85) - 1f)));
let _e90 = h;
let _e92 = h;
let _e94 = h;
e = ((0.5f * _e90) * (0.1f + ((0.9f * _e92) * _e94)));
let _e98 = p;
if (_e98 < 0.5f) {
let _e100 = e;
local_2 = _e100;
} else {
let _e101 = e;
local_2 = (1f - _e101);
}
let _e103 = local_2;
roll = _e103;
let _e104 = h;
let _e105 = h;
let _e107 = h;
h3_ = ((_e104 * _e105) * _e107);
let _e109 = h3_;
let _e110 = h3_;
peak = (_e109 * _e110);
let _e113 = uniforms.curvature;
let _e114 = p;
if (_e114 < 0.5f) {
let _e116 = h;
let _e117 = h;
local_3 = (_e116 * (2f - _e117));
} else {
let _e120 = h;
let _e121 = h;
let _e123 = h;
local_3 = ((_e120 * _e121) * (3f - (2f * _e123)));
}
let _e127 = local_3;
bend = (_e113 * _e127);
let _e129 = bend;
phi = ((1.1f * _e129) + 0.0001f);
let _e132 = bend;
arcK = (0.12f * _e132);
let _e134 = phi;
let _e136 = phi;
edgeY = (sin(_e134) / (2.6f - cos(_e136)));
let _e140 = (*uv_2);
n = ((_e140 * 2f) - vec2(1f));
let _e145 = n[0u];
let _e147 = (nsh.size.x / nsh.size.y);
xr = (_e145 * _e147);
let _e150 = n[1u];
let _e151 = arcK;
let _e152 = xr;
let _e154 = xr;
yn = (_e150 * (1f + ((_e151 * _e152) * _e154)));
let _e158 = yn;
let _e159 = edgeY;
param_4 = (_e158 * _e159);
let _e161 = angleAt((&param_4));
theta = _e161;
let _e162 = arcK;
let _e164 = (nsh.size.x / nsh.size.y);
let _e167 = (nsh.size.x / nsh.size.y);
let _e170 = edgeY;
param_5 = ((1f + ((_e162 * _e164) * _e167)) * _e170);
let _e172 = angleAt((&param_5));
thetaCorner = _e172;
let _e173 = theta;
width = (1.6f / (2.6f - cos(_e173)));
let _e177 = thetaCorner;
zoom = ((2.6f - cos(_e177)) / 1.6f);
let _e182 = n[0u];
let _e184 = zoom;
let _e185 = width;
x_1 = (0.5f + ((0.5f * _e182) / (_e184 * _e185)));
let _e189 = theta;
let _e193 = theta;
facing = (((2.6f * cos(_e189)) - 1f) / sqrt((7.76f - (5.2f * cos(_e193)))));
let _e199 = facing;
let _e202 = uniforms.shading;
light = mix(1f, clamp(_e199, 0f, 1f), _e202);
let _e204 = theta;
let _e205 = phi;
let _e210 = uniforms.downward;
if (_e210 != 0i) {
let _e212 = roll;
local_4 = _e212;
} else {
let _e213 = roll;
local_4 = -(_e213);
}
let _e215 = local_4;
v_2 = ((0.5f * ((_e204 / _e205) + 1f)) + _e215);
let _e218 = uniforms.blur;
let _e220 = peak;
len = ((0.5f * _e218) * _e220);
let _e223 = uniforms.chroma;
let _e224 = peak;
split = (_e223 * _e224);
let _e226 = (*uv_2);
param_6 = (_e226 * 1000f);
let _e228 = hash((&param_6));
jitter = _e228;
color = vec3<f32>(0f, 0f, 0f);
weight = vec3<f32>(0f, 0f, 0f);
alpha = 0f;
i = 0i;
loop {
let _e229 = i;
if (_e229 < 24i) {
let _e231 = i;
let _e233 = jitter;
t = (((f32(_e231) + _e233) / 24f) - 0.5f);
let _e237 = v_2;
let _e238 = t;
let _e239 = len;
let _e242 = x_1;
param_7 = _e242;
param_8 = (_e237 + (_e238 * _e239));
let _e243 = strip((&param_7), (&param_8));
img = _e243;
let _e244 = split;
let _e246 = t;
let _e250 = split;
let _e252 = t;
w = vec3<f32>(max((1f - ((4f * _e244) * _e246)), 0f), 1f, max((1f + ((4f * _e250) * _e252)), 0f));
let _e257 = img;
let _e260 = img[3u];
let _e262 = w;
let _e264 = color;
color = (_e264 + ((_e257.xyz * _e260) * _e262));
let _e267 = img[3u];
let _e268 = w;
let _e270 = weight;
weight = (_e270 + (_e268 * _e267));
let _e273 = img[3u];
let _e274 = alpha;
alpha = (_e274 + _e273);
continue;
} else {
break;
}
continuing {
let _e276 = i;
i = (_e276 + 1i);
}
}
let _e278 = color;
let _e279 = weight;
color = (_e278 / max(_e279, vec3<f32>(0.00001f, 0.00001f, 0.00001f)));
let _e282 = color;
let _e283 = light;
let _e284 = (_e282 * _e283);
let _e285 = alpha;
return vec4<f32>(_e284.x, _e284.y, _e284.z, (_e285 / 24f));
}
`,
  },
  DirectionalWarp: {
    author: "pschroen",
    licence: "MIT",
    params: {
      smoothness: { kind: "number", value: 0.1 },
      direction: { kind: "vector", value: [-1, 1] },
    },
    source: `// DirectionalWarp — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/DirectionalWarp.glsl
// Author: pschroen
// License: MIT
// Description: A diagonal wipe with a warped, smeared edge
struct Uniforms {
smoothness: f32,
direction: vec2<f32>,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e17 = (*uv)[0u];
let _e19 = (*uv)[1u];
let _e22 = gl_to(vec2<f32>(_e17, (1f - _e19)));
return _e22;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e17 = (*uv_1)[0u];
let _e19 = (*uv_1)[1u];
let _e22 = gl_from(vec2<f32>(_e17, (1f - _e19)));
return _e22;
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var v: vec2<f32>;
var d: f32;
var m: f32;
var param: vec2<f32>;
var param_1: vec2<f32>;
let _e22 = uniforms.direction;
v = normalize(_e22);
let _e25 = v[0u];
let _e28 = v[1u];
let _e31 = v;
v = (_e31 / vec2((abs(_e25) + abs(_e28))));
let _e35 = v[0u];
let _e38 = v[1u];
d = ((_e35 * 0.5f) + (_e38 * 0.5f));
let _e42 = uniforms.smoothness;
let _e45 = v[0u];
let _e47 = (*uv_2)[0u];
let _e50 = v[1u];
let _e52 = (*uv_2)[1u];
let _e55 = d;
let _e58 = nsh.progress;
let _e60 = uniforms.smoothness;
m = (1f - smoothstep(-(_e42), 0f, (((_e45 * _e47) + (_e50 * _e52)) - ((_e55 - 0.5f) + (_e58 * (1f + _e60))))));
let _e67 = (*uv_2);
let _e70 = m;
param = (((_e67 - vec2(0.5f)) * (1f - _e70)) + vec2(0.5f));
let _e75 = getFromColor((&param));
let _e76 = (*uv_2);
let _e79 = m;
param_1 = (((_e76 - vec2(0.5f)) * _e79) + vec2(0.5f));
let _e83 = getToColor((&param_1));
let _e84 = m;
return mix(_e75, _e83, vec4(_e84));
}
`,
  },
  Disintegrate: {
    author: "gre",
    licence: "MIT",
    params: {
      particleSize: { kind: "number", value: 0.008, min: 0.0075, max: 0.03 },
      direction: { kind: "vector", value: [1, -0.15] },
      spread: { kind: "number", value: 0.75, min: 0, max: 1 },
    },
    source: `// Disintegrate — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Disintegrate.glsl
// Author: gre
// License: MIT
// Description: The outgoing image crumbles into fine dust from one side, its grains blown away by the wind and fading out, revealing the incoming image underneath
struct Uniforms {
particleSize: f32,
direction: vec2<f32>,
spread: f32,
}
fn hash12(p: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e56 = (*p);
p3_ = fract((_e56.xyx * 0.1031f));
let _e60 = p3_;
let _e61 = p3_;
let _e66 = p3_;
p3_ = (_e66 + vec3(dot(_e60, (_e61.yzx + vec3(33.33f)))));
let _e70 = p3_[0u];
let _e72 = p3_[1u];
let _e75 = p3_[2u];
return fract(((_e70 + _e72) * _e75));
}
fn gust(x: ptr<function, f32>) -> f32 {
var i: f32;
var f: f32;
var param: vec2<f32>;
var param_1: vec2<f32>;
let _e59 = (*x);
i = floor(_e59);
let _e61 = (*x);
f = fract(_e61);
let _e63 = f;
let _e64 = f;
let _e66 = f;
f = ((_e63 * _e64) * (3f - (2f * _e66)));
let _e70 = i;
param = vec2<f32>(_e70, 7f);
let _e72 = hash12((&param));
let _e73 = i;
param_1 = vec2<f32>((_e73 + 1f), 7f);
let _e76 = hash12((&param_1));
let _e77 = f;
return ((2f * mix(_e72, _e76, _e77)) - 1f);
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e56 = (*uv)[0u];
let _e58 = (*uv)[1u];
let _e61 = gl_from(vec2<f32>(_e56, (1f - _e58)));
return _e61;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e56 = (*uv_1)[0u];
let _e58 = (*uv_1)[1u];
let _e61 = gl_to(vec2<f32>(_e56, (1f - _e58)));
return _e61;
}
fn noise(p_1: ptr<function, vec2<f32>>) -> f32 {
var i_1: vec2<f32>;
var f_1: vec2<f32>;
var a: f32;
var param_2: vec2<f32>;
var b: f32;
var param_3: vec2<f32>;
var c: f32;
var param_4: vec2<f32>;
var d: f32;
var param_5: vec2<f32>;
let _e65 = (*p_1);
i_1 = floor(_e65);
let _e67 = (*p_1);
f_1 = fract(_e67);
let _e69 = f_1;
let _e70 = f_1;
let _e72 = f_1;
f_1 = ((_e69 * _e70) * (vec2(3f) - (_e72 * 2f)));
let _e77 = i_1;
param_2 = _e77;
let _e78 = hash12((&param_2));
a = _e78;
let _e79 = i_1;
param_3 = (_e79 + vec2<f32>(1f, 0f));
let _e81 = hash12((&param_3));
b = _e81;
let _e82 = i_1;
param_4 = (_e82 + vec2<f32>(0f, 1f));
let _e84 = hash12((&param_4));
c = _e84;
let _e85 = i_1;
param_5 = (_e85 + vec2<f32>(1f, 1f));
let _e87 = hash12((&param_5));
d = _e87;
let _e88 = a;
let _e89 = b;
let _e91 = f_1[0u];
let _e93 = c;
let _e94 = d;
let _e96 = f_1[0u];
let _e99 = f_1[1u];
return ((2f * mix(mix(_e88, _e89, _e91), mix(_e93, _e94, _e96), _e99)) - 1f);
}
fn release(center: ptr<function, vec2<f32>>, h: ptr<function, f32>, halfLength: ptr<function, f32>, s: ptr<function, f32>) -> f32 {
var front: f32;
var param_6: vec2<f32>;
let _e61 = (*center)[0u];
let _e62 = (*halfLength);
let _e64 = (*halfLength);
let _e68 = (*center);
let _e69 = (*s);
param_6 = ((_e68 * _e69) * 6f);
let _e72 = noise((&param_6));
let _e75 = (*h);
front = (((1f - ((_e61 + _e62) / (2f * _e64))) + (0.14f * _e72)) + (0.08f * (_e75 - 0.5f)));
let _e79 = front;
return (clamp(((_e79 + 0.12f) / 1.24f), 0f, 1f) * 0.55f);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var d_1: vec2<f32>;
var local: vec2<f32>;
var n: vec2<f32>;
var fp: vec2<f32>;
var s_1: f32;
var g: vec2<f32>;
var halfLength_1: f32;
var reach: f32;
var px: f32;
var own: vec2<f32>;
var under: vec4<f32>;
var param_7: vec2<f32>;
var param_8: vec2<f32>;
var param_9: f32;
var param_10: f32;
var param_11: f32;
var local_1: vec4<f32>;
var param_12: vec2<f32>;
var param_13: vec2<f32>;
var grainUV: vec2<f32>;
var cover: f32;
var i_2: i32;
var fi: f32;
var cx: f32;
var visible: f32;
var local_2: f32;
var drift: f32;
var param_14: f32;
var cell: vec2<f32>;
var center_1: vec2<f32>;
var cuv: vec2<f32>;
var h_1: f32;
var param_15: vec2<f32>;
var t: f32;
var param_16: vec2<f32>;
var param_17: f32;
var param_18: f32;
var param_19: f32;
var r2_: f32;
var travel: f32;
var crumble: f32;
var pos: vec2<f32>;
var local_3: vec2<f32>;
var size: f32;
var feather: f32;
var a_1: f32;
var param_20: vec2<f32>;
var phi_461_: bool;
var phi_468_: bool;
var phi_475_: bool;
let _e103 = uniforms.direction;
if (length(_e103) > 0f) {
let _e107 = uniforms.direction;
local = normalize(_e107);
} else {
local = vec2<f32>(1f, 0f);
}
let _e109 = local;
d_1 = _e109;
let _e111 = d_1[1u];
let _e114 = d_1[0u];
n = vec2<f32>(-(_e111), _e114);
let _e116 = (*uv_2);
let _e120 = (nsh.size.x / nsh.size.y);
fp = ((_e116 - vec2(0.5f)) * vec2<f32>(_e120, 1f));
let _e124 = uniforms.particleSize;
s_1 = _e124;
let _e125 = fp;
let _e126 = d_1;
let _e128 = fp;
let _e129 = n;
let _e132 = s_1;
g = (vec2<f32>(dot(_e125, _e126), dot(_e128, _e129)) / vec2(_e132));
let _e136 = (nsh.size.x / nsh.size.y);
let _e138 = d_1[0u];
let _e142 = d_1[1u];
let _e146 = s_1;
halfLength_1 = ((0.5f * ((_e136 * abs(_e138)) + abs(_e142))) / _e146);
let _e149 = uniforms.spread;
let _e151 = s_1;
reach = min(((_e149 * 0.45f) / _e151), 60f);
let _e155 = g[0u];
px = floor(_e155);
let _e157 = g;
own = floor(_e157);
let _e160 = nsh.progress;
let _e161 = own;
let _e164 = own;
param_7 = _e164;
let _e165 = hash12((&param_7));
param_8 = (_e161 + vec2(0.5f));
param_9 = _e165;
let _e166 = halfLength_1;
param_10 = _e166;
let _e167 = s_1;
param_11 = _e167;
let _e168 = release((&param_8), (&param_9), (&param_10), (&param_11));
if (_e160 > _e168) {
let _e170 = (*uv_2);
param_12 = _e170;
let _e171 = getToColor((&param_12));
local_1 = _e171;
} else {
let _e172 = (*uv_2);
param_13 = _e172;
let _e173 = getFromColor((&param_13));
local_1 = _e173;
}
let _e174 = local_1;
under = _e174;
grainUV = vec2<f32>(0.5f, 0.5f);
cover = 0f;
i_2 = 0i;
loop {
let _e175 = i_2;
if (_e175 < 35i) {
let _e177 = i_2;
fi = f32(_e177);
let _e179 = px;
let _e180 = fi;
cx = (_e179 - _e180);
let _e182 = i_2;
if (_e182 >= 26i) {
let _e184 = px;
let _e188 = fi;
cx = ((floor((_e184 / 4f)) * 4f) - (4f * ((_e188 - 26f) + 8f)));
} else {
let _e193 = i_2;
if (_e193 >= 17i) {
let _e195 = px;
let _e199 = fi;
cx = ((floor((_e195 / 2f)) * 2f) - (2f * ((_e199 - 17f) + 8f)));
}
}
let _e204 = cx;
if ((_e204 - (floor((_e204 / 4f)) * 4f)) < 0.5f) {
local_2 = 63f;
} else {
let _e210 = cx;
local_2 = select(15f, 31f, ((_e210 - (floor((_e210 / 2f)) * 2f)) < 0.5f));
}
let _e217 = local_2;
visible = _e217;
let _e218 = cx;
let _e219 = s_1;
param_14 = ((_e218 * _e219) * 4f);
let _e222 = gust((&param_14));
drift = (0.3f * _e222);
let _e224 = cx;
let _e226 = g[1u];
let _e227 = drift;
let _e229 = g[0u];
let _e230 = cx;
cell = vec2<f32>(_e224, floor((_e226 - (_e227 * ((_e229 - _e230) - 0.5f)))));
let _e237 = cell;
center_1 = (_e237 + vec2(0.5f));
let _e241 = center_1[0u];
let _e242 = d_1;
let _e245 = center_1[1u];
let _e246 = n;
let _e249 = s_1;
let _e252 = (nsh.size.x / nsh.size.y);
cuv = (((((_e242 * _e241) + (_e246 * _e245)) * _e249) / vec2<f32>(_e252, 1f)) + vec2(0.5f));
let _e258 = cuv[0u];
let _e259 = (_e258 < 0f);
phi_461_ = _e259;
if !(_e259) {
let _e262 = cuv[0u];
phi_461_ = (_e262 > 1f);
}
let _e265 = phi_461_;
phi_468_ = _e265;
if !(_e265) {
let _e268 = cuv[1u];
phi_468_ = (_e268 < 0f);
}
let _e271 = phi_468_;
phi_475_ = _e271;
if !(_e271) {
let _e274 = cuv[1u];
phi_475_ = (_e274 > 1f);
}
let _e277 = phi_475_;
if _e277 {
continue;
}
let _e278 = cell;
param_15 = _e278;
let _e279 = hash12((&param_15));
h_1 = _e279;
let _e281 = nsh.progress;
let _e282 = center_1;
param_16 = _e282;
let _e283 = h_1;
param_17 = _e283;
let _e284 = halfLength_1;
param_18 = _e284;
let _e285 = s_1;
param_19 = _e285;
let _e286 = release((&param_16), (&param_17), (&param_18), (&param_19));
t = ((_e281 - _e286) / 0.45f);
let _e289 = t;
let _e291 = t;
if ((_e289 <= 0f) || (_e291 >= 1f)) {
continue;
}
let _e294 = h_1;
r2_ = fract((_e294 * 13.7f));
let _e297 = reach;
let _e298 = r2_;
let _e302 = t;
let _e304 = t;
travel = (((_e297 * (0.4f + (0.6f * _e298))) * _e302) * (0.2f + (0.8f * _e304)));
let _e308 = t;
crumble = smoothstep(0f, 0.25f, _e308);
let _e310 = center_1;
let _e311 = travel;
let _e312 = h_1;
let _e317 = crumble;
let _e320 = drift;
let _e321 = travel;
pos = (_e310 + vec2<f32>((_e311 + (((fract((_e312 * 71.1f)) - 0.5f) * 0.3f) * _e317)), (_e320 * _e321)));
let _e325 = g;
let _e326 = pos;
local_3 = abs((_e325 - _e326));
let _e329 = t;
let _e333 = h_1;
let _e337 = crumble;
size = mix(0.5f, ((0.3f * (1f - (0.5f * _e329))) * (0.6f + (0.4f * _e333))), _e337);
let _e339 = crumble;
feather = (0.001f + (0.12f * _e339));
let _e342 = size;
let _e343 = feather;
let _e345 = size;
let _e347 = local_3[0u];
let _e349 = local_3[1u];
let _e353 = t;
let _e357 = visible;
let _e359 = visible;
let _e360 = travel;
a_1 = (((1f - smoothstep((_e342 - _e343), _e345, max(_e347, _e349))) * (1f - smoothstep(0.15f, 1f, _e353))) * (1f - smoothstep((0.6f * _e357), _e359, _e360)));
let _e364 = a_1;
let _e365 = cover;
if (_e364 > _e365) {
let _e367 = a_1;
cover = _e367;
let _e368 = cuv;
grainUV = _e368;
}
continue;
} else {
break;
}
continuing {
let _e369 = i_2;
i_2 = (_e369 + 1i);
}
}
let _e371 = under;
let _e372 = grainUV;
param_20 = _e372;
let _e373 = getFromColor((&param_20));
let _e374 = cover;
return mix(_e371, _e373, vec4(_e374));
}
`,
  },
  Doorway: {
    author: "gre",
    licence: "MIT",
    params: {
      reflection: { kind: "number", value: 0.4, min: 0, max: 1 },
      perspective: { kind: "number", value: 0.4, min: 0, max: 1 },
      depth: { kind: "number", value: 3, min: 1, max: 10 },
    },
    source: `// Doorway — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Doorway.glsl
// Author: gre
// License: MIT
// Description: The outgoing image opens like double doors swinging toward the viewer, as the incoming one comes forward from the dark room behind, with a floor reflection
struct Uniforms {
reflection: f32,
perspective: f32,
depth: f32,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e44 = (*uv)[0u];
let _e46 = (*uv)[1u];
let _e49 = gl_from(vec2<f32>(_e44, (1f - _e46)));
return _e49;
}
fn leafHit(x: ptr<function, f32>, w: ptr<function, f32>, eye: ptr<function, f32>, a: ptr<function, f32>) -> vec2<f32> {
var c: f32;
var s: f32;
var t: f32;
var hit: vec2<f32>;
let _e50 = (*a);
c = cos(_e50);
let _e52 = (*a);
s = sin(_e52);
let _e54 = (*eye);
let _e55 = c;
let _e57 = (*w);
let _e59 = s;
let _e62 = s;
let _e63 = (*x);
let _e64 = (*w);
let _e68 = (*eye);
let _e69 = c;
t = (((_e54 * _e55) - ((0.5f * _e57) * _e59)) / ((_e62 * (_e63 - (0.5f * _e64))) + (_e68 * _e69)));
let _e73 = (*w);
let _e75 = t;
let _e76 = (*x);
let _e77 = (*w);
let _e82 = (*eye);
let _e83 = t;
hit = vec2<f32>(((0.5f * _e73) + (_e75 * (_e76 - (0.5f * _e77)))), (_e82 * (_e83 - 1f)));
let _e87 = t;
let _e89 = hit[0u];
let _e90 = c;
let _e93 = hit[1u];
let _e94 = s;
return vec2<f32>(_e87, ((_e89 * _e90) - (_e93 * _e94)));
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e44 = (*uv_1)[0u];
let _e46 = (*uv_1)[1u];
let _e49 = gl_to(vec2<f32>(_e44, (1f - _e46)));
return _e49;
}
fn room(uv_2: ptr<function, vec2<f32>>, x_1: ptr<function, f32>, edgeL: ptr<function, f32>, edgeR: ptr<function, f32>, close: ptr<function, f32>, dolly: ptr<function, f32>) -> vec4<f32> {
var size: f32;
var p: vec2<f32>;
var soft: f32;
var m: vec2<f32>;
var c_1: vec4<f32>;
var param: vec2<f32>;
var r: vec2<f32>;
var f: f32;
var param_1: vec2<f32>;
var wl: f32;
var shadow: f32;
var light: f32;
let _e61 = uniforms.depth;
let _e63 = (*dolly);
size = mix(max(_e61, 1f), 1f, _e63);
let _e65 = (*uv_2);
let _e68 = size;
p = (((_e65 - vec2(0.5f)) * _e68) + vec2(0.5f));
let _e72 = size;
soft = ((0.004f * (_e72 - 1f)) + 0.000001f);
let _e76 = soft;
let _e78 = soft;
let _e79 = p;
let _e83 = soft;
let _e85 = soft;
let _e86 = p;
m = (smoothstep(vec2(-(_e76)), vec2(_e78), _e79) * smoothstep(vec2(-(_e83)), vec2(_e85), (vec2(1f) - _e86)));
let _e93 = p;
param = clamp(_e93, vec2(0f), vec2(1f));
let _e97 = getToColor((&param));
let _e99 = m[0u];
let _e101 = m[1u];
c_1 = (_e97 * (_e99 * _e101));
let _e105 = p[1u];
if (_e105 < 0f) {
let _e108 = p[0u];
let _e110 = p[1u];
r = vec2<f32>(_e108, ((-1.2f * _e110) - 0.02f));
let _e115 = uniforms.reflection;
let _e117 = r[1u];
let _e121 = m[0u];
let _e124 = r[1u];
f = (((_e115 * (1f - _e117)) * _e121) * smoothstep(0f, 0.01f, _e124));
let _e127 = r;
param_1 = clamp(_e127, vec2(0f), vec2(1f));
let _e131 = getToColor((&param_1));
let _e132 = f;
let _e135 = m[1u];
let _e138 = c_1;
c_1 = (_e138 + ((_e131 * _e132) * (1f - _e135)));
}
let _e140 = (*close);
wl = (0.03f + (0.12f * _e140));
let _e143 = wl;
let _e144 = (*x_1);
let _e145 = (*edgeL);
let _e149 = wl;
let _e150 = (*edgeR);
let _e151 = (*x_1);
shadow = ((1f - smoothstep(0f, _e143, (_e144 - _e145))) + (1f - smoothstep(0f, _e149, (_e150 - _e151))));
let _e156 = (*close);
let _e158 = (*close);
let _e161 = (*close);
let _e163 = shadow;
light = ((1f + ((0.6f * _e156) * _e158)) * (1f - ((0.7f * _e161) * min(_e163, 1f))));
let _e168 = c_1;
let _e170 = light;
let _e173 = c_1[3u];
let _e175 = min((_e168.xyz * _e170), vec3(_e173));
let _e177 = c_1[3u];
return vec4<f32>(_e175.x, _e175.y, _e175.z, _e177);
}
fn project(p_1: ptr<function, vec2<f32>>, w_1: ptr<function, f32>, eye_1: ptr<function, f32>) -> f32 {
let _e45 = (*w_1);
let _e48 = (*p_1)[0u];
let _e49 = (*w_1);
let _e52 = (*eye_1);
let _e54 = (*eye_1);
let _e56 = (*p_1)[1u];
return ((0.5f * _e45) + (((_e48 - (0.5f * _e49)) * _e52) / (_e54 + _e56)));
}
fn easeInOut(t_1: ptr<function, f32>) -> f32 {
var local: f32;
let _e44 = (*t_1);
if (_e44 < 0.5f) {
let _e46 = (*t_1);
let _e48 = (*t_1);
let _e50 = (*t_1);
local = (((4f * _e46) * _e48) * _e50);
} else {
let _e52 = (*t_1);
let _e55 = (*t_1);
let _e58 = (*t_1);
local = (1f - (((4f * (1f - _e52)) * (1f - _e55)) * (1f - _e58)));
}
let _e62 = local;
return _e62;
}
fn transition(uv_3: ptr<function, vec2<f32>>) -> vec4<f32> {
var w_2: f32;
var x_2: f32;
var eye_2: f32;
var swing: f32;
var a_1: f32;
var dolly_1: f32;
var param_2: f32;
var hw: f32;
var front: vec2<f32>;
var thick: f32;
var edgeL_1: f32;
var param_3: vec2<f32>;
var param_4: f32;
var param_5: f32;
var backL: f32;
var param_6: vec2<f32>;
var param_7: f32;
var param_8: f32;
var close_1: f32;
var back: vec4<f32>;
var param_9: vec2<f32>;
var param_10: f32;
var param_11: f32;
var param_12: f32;
var param_13: f32;
var param_14: f32;
var left: bool;
var lx: f32;
var local_1: f32;
var hit_1: vec2<f32>;
var param_15: f32;
var param_16: f32;
var param_17: f32;
var param_18: f32;
var s_1: f32;
var v: f32;
var leaf: vec4<f32>;
var local_2: f32;
var param_19: vec2<f32>;
var side: vec4<f32>;
var param_20: vec2<f32>;
var aa: f32;
var c_2: vec4<f32>;
let _e87 = (nsh.size.x / nsh.size.y);
w_2 = _e87;
let _e89 = (*uv_3)[0u];
let _e90 = w_2;
x_2 = (_e89 * _e90);
let _e92 = w_2;
let _e95 = uniforms.perspective;
eye_2 = (max(_e92, 1f) * (0.5f + (0.2f / max(_e95, 0.01f))));
let _e101 = nsh.progress;
let _e103 = nsh.progress;
let _e106 = nsh.progress;
swing = ((_e101 * _e103) * (3f - (2f * _e106)));
let _e110 = eye_2;
let _e112 = w_2;
let _e117 = swing;
a_1 = (min((atan(((2f * _e110) / _e112)) + 0.1f), 1.5707964f) * _e117);
let _e120 = nsh.progress;
param_2 = _e120;
let _e121 = easeInOut((&param_2));
let _e123 = nsh.progress;
dolly_1 = mix(_e121, _e123, 0.3f);
let _e125 = w_2;
hw = (0.5f * _e125);
let _e127 = hw;
let _e128 = a_1;
let _e130 = a_1;
front = (vec2<f32>(cos(_e128), -(sin(_e130))) * _e127);
let _e135 = w_2;
let _e137 = swing;
thick = ((0.02f * _e135) * (1f - smoothstep(0.8f, 1f, _e137)));
let _e141 = front;
param_3 = _e141;
let _e142 = w_2;
param_4 = _e142;
let _e143 = eye_2;
param_5 = _e143;
let _e144 = project((&param_3), (&param_4), (&param_5));
edgeL_1 = _e144;
let _e145 = front;
let _e146 = thick;
let _e147 = a_1;
let _e149 = a_1;
param_6 = (_e145 + (vec2<f32>(sin(_e147), cos(_e149)) * _e146));
let _e154 = w_2;
param_7 = _e154;
let _e155 = eye_2;
param_8 = _e155;
let _e156 = project((&param_6), (&param_7), (&param_8));
backL = _e156;
let _e157 = swing;
close_1 = (1f - _e157);
let _e159 = w_2;
let _e160 = backL;
let _e162 = (*uv_3);
param_9 = _e162;
let _e163 = x_2;
param_10 = _e163;
let _e164 = backL;
param_11 = _e164;
param_12 = (_e159 - _e160);
let _e165 = close_1;
param_13 = _e165;
let _e166 = dolly_1;
param_14 = _e166;
let _e167 = room((&param_9), (&param_10), (&param_11), (&param_12), (&param_13), (&param_14));
back = _e167;
let _e168 = x_2;
let _e169 = hw;
left = (_e168 < _e169);
let _e171 = left;
if _e171 {
let _e172 = x_2;
local_1 = _e172;
} else {
let _e173 = w_2;
let _e174 = x_2;
local_1 = (_e173 - _e174);
}
let _e176 = local_1;
lx = _e176;
let _e177 = lx;
param_15 = _e177;
let _e178 = w_2;
param_16 = _e178;
let _e179 = eye_2;
param_17 = _e179;
let _e180 = a_1;
param_18 = _e180;
let _e181 = leafHit((&param_15), (&param_16), (&param_17), (&param_18));
hit_1 = _e181;
let _e183 = hit_1[1u];
let _e184 = hw;
s_1 = clamp(_e183, 0f, _e184);
let _e187 = (*uv_3)[1u];
let _e190 = hit_1[0u];
v = (0.5f + ((_e187 - 0.5f) * _e190));
let _e193 = left;
if _e193 {
let _e194 = s_1;
let _e195 = w_2;
local_2 = (_e194 / _e195);
} else {
let _e197 = s_1;
let _e198 = w_2;
local_2 = (1f - (_e197 / _e198));
}
let _e201 = local_2;
let _e202 = v;
param_19 = clamp(vec2<f32>(_e201, _e202), vec2(0f), vec2(1f));
let _e207 = getFromColor((&param_19));
leaf = _e207;
let _e208 = a_1;
let _e213 = a_1;
let _e216 = s_1;
let _e217 = hw;
let _e221 = leaf;
let _e223 = (_e221.xyz * ((1f - (0.5f * (1f - cos(_e208)))) - ((0.25f * sin(_e213)) * (_e216 / _e217))));
leaf[0u] = _e223.x;
leaf[1u] = _e223.y;
leaf[2u] = _e223.z;
let _e230 = left;
let _e232 = v;
param_20 = clamp(vec2<f32>(select(0.501f, 0.499f, _e230), _e232), vec2(0f), vec2(1f));
let _e237 = getFromColor((&param_20));
side = _e237;
let _e238 = side;
let _e242 = side[3u];
let _e244 = min((_e238.xyz * 1.5f), vec3(_e242));
side[0u] = _e244.x;
side[1u] = _e244.y;
side[2u] = _e244.z;
let _e251 = a_1;
let _e252 = close_1;
aa = ((0.003f * min(1f, (20f * min(_e251, _e252)))) + 0.000001f);
let _e258 = back;
let _e259 = side;
let _e260 = aa;
let _e262 = aa;
let _e263 = backL;
let _e264 = lx;
c_2 = mix(_e258, _e259, vec4(smoothstep(-(_e260), _e262, (_e263 - _e264))));
let _e269 = c_2;
let _e270 = leaf;
let _e271 = aa;
let _e273 = aa;
let _e274 = edgeL_1;
let _e275 = lx;
return mix(_e269, _e270, vec4(smoothstep(-(_e271), _e273, (_e274 - _e275))));
}
`,
  },
  FlameWipe: {
    author: "gre",
    licence: "MIT",
    params: {
      direction: { kind: "vector", value: [0, 1] },
      height: { kind: "number", value: 0.4, min: 0, max: 1 },
      scorch: { kind: "number", value: 0.7, min: 0, max: 1 },
      glow: { kind: "number", value: 0.6, min: 0, max: 1 },
      color: { kind: "color", value: [1, 0.4, 0.08] },
    },
    source: `// FlameWipe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/FlameWipe.glsl
// Author: gre
// License: MIT
// Description: A wall of flames sweeps across the frame, scorching the outgoing image ahead of it and leaving the incoming image under a fading warm glow
struct Uniforms {
direction: vec2<f32>,
height: f32,
scorch: f32,
glow: f32,
color: vec3<f32>,
}
fn fire(h: ptr<function, f32>) -> vec3<f32> {
var c: vec3<f32>;
let _e96 = uniforms.color;
let _e98 = uniforms.color;
let _e101 = (*h);
c = mix(vec3<f32>(0.22f, 0.01f, 0f), ((_e96 * _e98) * vec3<f32>(1f, 0.6f, 0.4f)), vec3(smoothstep(0f, 0.3f, _e101)));
let _e105 = c;
let _e107 = uniforms.color;
let _e108 = (*h);
c = mix(_e105, _e107, vec3(smoothstep(0.25f, 0.55f, _e108)));
let _e112 = c;
let _e113 = (*h);
c = mix(_e112, vec3<f32>(1f, 0.8f, 0.35f), vec3(smoothstep(0.55f, 0.8f, _e113)));
let _e117 = c;
let _e118 = (*h);
return mix(_e117, vec3<f32>(1f, 0.96f, 0.82f), vec3(smoothstep(0.8f, 1f, _e118)));
}
fn hash12(v: ptr<function, vec2<f32>>) -> f32 {
var v3_: vec3<f32>;
let _e95 = (*v);
v3_ = fract((_e95.xyx * 0.1031f));
let _e99 = v3_;
let _e100 = v3_;
let _e105 = v3_;
v3_ = (_e105 + vec3(dot(_e99, (_e100.yzx + vec3(33.33f)))));
let _e109 = v3_[0u];
let _e111 = v3_[1u];
let _e114 = v3_[2u];
return fract(((_e109 + _e111) * _e114));
}
fn noise(v_1: ptr<function, vec2<f32>>) -> f32 {
var i: vec2<f32>;
var f: vec2<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
let _e100 = (*v_1);
i = floor(_e100);
let _e102 = (*v_1);
let _e103 = i;
f = (_e102 - _e103);
let _e105 = f;
let _e106 = f;
let _e108 = f;
f = ((_e105 * _e106) * (vec2(3f) - (_e108 * 2f)));
let _e113 = i;
param = _e113;
let _e114 = hash12((&param));
let _e115 = i;
param_1 = (_e115 + vec2<f32>(1f, 0f));
let _e117 = hash12((&param_1));
let _e119 = f[0u];
let _e121 = i;
param_2 = (_e121 + vec2<f32>(0f, 1f));
let _e123 = hash12((&param_2));
let _e124 = i;
param_3 = (_e124 + vec2<f32>(1f, 1f));
let _e126 = hash12((&param_3));
let _e128 = f[0u];
let _e131 = f[1u];
return mix(mix(_e114, _e117, _e119), mix(_e123, _e126, _e128), _e131);
}
fn fbm(v_2: ptr<function, vec2<f32>>) -> f32 {
var sum: f32;
var amp: f32;
var i_1: i32;
var param_4: vec2<f32>;
sum = 0f;
amp = 0.5f;
i_1 = 0i;
loop {
let _e98 = i_1;
if (_e98 < 4i) {
let _e100 = amp;
let _e101 = (*v_2);
param_4 = _e101;
let _e102 = noise((&param_4));
let _e104 = sum;
sum = (_e104 + (_e100 * _e102));
let _e106 = (*v_2);
(*v_2) = ((_e106 * 2.03f) + vec2<f32>(17.3f, 9.1f));
let _e109 = amp;
amp = (_e109 * 0.5f);
continue;
} else {
break;
}
continuing {
let _e111 = i_1;
i_1 = (_e111 + 1i);
}
}
let _e113 = sum;
return (_e113 / 0.9375f);
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e95 = (*uv)[0u];
let _e97 = (*uv)[1u];
let _e100 = gl_to(vec2<f32>(_e95, (1f - _e97)));
return _e100;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e95 = (*uv_1)[0u];
let _e97 = (*uv_1)[1u];
let _e100 = gl_from(vec2<f32>(_e95, (1f - _e97)));
return _e100;
}
fn mirror(v_3: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e94 = (*v_3);
let _e95 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e94 - (floor((_e94 / _e95)) * _e95)))));
}
fn climbing(s: ptr<function, f32>, size: ptr<function, f32>) -> f32 {
let _e95 = (*size);
let _e99 = (*s);
let _e101 = (*s);
let _e104 = (*s);
return (((((0.42f + (0.56f * _e95)) * 6.75f) * _e99) * (1f - _e101)) * (1f - _e104));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var dir: vec2<f32>;
var local: vec2<f32>;
var q: vec2<f32>;
var rise: f32;
var w: f32;
var reach: f32;
var extent: f32;
var e: f32;
var burn: f32;
var scorchAmount: f32;
var glowAmount: f32;
var t: f32;
var side: f32;
var front: f32;
var param_5: vec2<f32>;
var k: f32;
var billow: f32;
var param_6: vec2<f32>;
var y: f32;
var y2_: f32;
var climb: f32;
var param_7: vec2<f32>;
var param_8: f32;
var param_9: f32;
var param_10: vec2<f32>;
var param_11: f32;
var param_12: f32;
var lineWidth: f32;
var line: f32;
var tongue: f32;
var s_1: f32;
var heat: f32;
var near: f32;
var h_1: vec2<f32>;
var shimmer: vec2<f32>;
var param_13: vec2<f32>;
var param_14: vec2<f32>;
var a: vec4<f32>;
var param_15: vec2<f32>;
var param_16: vec2<f32>;
var b: vec4<f32>;
var param_17: vec2<f32>;
var brown: f32;
var local_1: f32;
var lum: f32;
var g: f32;
var local_2: f32;
var m: f32;
var c_1: vec4<f32>;
var col: vec3<f32>;
var f_1: vec2<f32>;
var sway: f32;
var param_18: vec2<f32>;
var n: f32;
var param_19: vec2<f32>;
var core: f32;
var root: f32;
var local_3: f32;
var local_4: f32;
var flame: f32;
var body: f32;
var param_20: f32;
let _e157 = uniforms.direction;
if (length(_e157) > 0.00001f) {
let _e161 = uniforms.direction;
local = normalize(_e161);
} else {
local = vec2<f32>(1f, 0f);
}
let _e163 = local;
dir = _e163;
let _e164 = (*uv_2);
let _e168 = (nsh.size.x / nsh.size.y);
q = ((_e164 - vec2(0.5f)) * vec2<f32>(_e168, 1f));
let _e172 = uniforms.height;
let _e174 = dir[1u];
rise = (_e172 * _e174);
let _e177 = uniforms.height;
w = (0.05f + (0.35f * _e177));
let _e180 = w;
let _e182 = dir[0u];
reach = (_e180 * (1.75f + (0.6f * abs(_e182))));
let _e188 = dir[0u];
let _e191 = (nsh.size.x / nsh.size.y);
let _e194 = dir[1u];
extent = ((0.5f * ((abs(_e188) * _e191) + abs(_e194))) + 0.3f);
let _e200 = nsh.progress;
let _e202 = nsh.progress;
let _e204 = nsh.progress;
let _e207 = nsh.progress;
e = mix(_e200, ((_e202 * _e204) * (3f - (2f * _e207))), 0.3f);
let _e213 = nsh.progress;
let _e216 = nsh.progress;
burn = (smoothstep(0f, 0.12f, _e213) * (1f - smoothstep(0.88f, 1f, _e216)));
let _e221 = uniforms.scorch;
let _e223 = nsh.progress;
scorchAmount = (_e221 * smoothstep(0f, 0.2f, _e223));
let _e227 = uniforms.glow;
let _e229 = nsh.progress;
glowAmount = (_e227 * (1f - smoothstep(0.75f, 1f, _e229)));
let _e234 = nsh.progress;
t = (_e234 * 5f);
let _e236 = q;
let _e238 = dir[1u];
let _e241 = dir[0u];
side = dot(_e236, vec2<f32>(-(_e238), _e241));
let _e244 = extent;
let _e246 = extent;
let _e247 = e;
let _e249 = side;
let _e251 = t;
param_5 = vec2<f32>((_e249 * 4f), (_e251 * 0.4f));
let _e254 = noise((&param_5));
front = (mix(-(_e244), _e246, _e247) + (0.05f * ((2f * _e254) - 1f)));
let _e259 = q;
let _e260 = dir;
let _e262 = front;
k = (dot(_e259, _e260) - _e262);
let _e265 = q[0u];
let _e269 = q[1u];
let _e271 = t;
param_6 = vec2<f32>(((_e265 * 3f) + 5f), ((_e269 * 2.5f) - (_e271 * 1.6f)));
let _e275 = noise((&param_6));
billow = _e275;
let _e277 = q[1u];
let _e279 = t;
y = ((_e277 * 3f) - (_e279 * 1.4f));
let _e282 = y;
y2_ = (_e282 + 0.5f);
let _e284 = y;
let _e286 = y;
param_7 = vec2<f32>(floor(_e286), 3f);
let _e289 = hash12((&param_7));
param_8 = fract(_e284);
param_9 = _e289;
let _e290 = climbing((&param_8), (&param_9));
let _e291 = y2_;
let _e293 = y2_;
param_10 = vec2<f32>(floor(_e293), 7f);
let _e296 = hash12((&param_10));
param_11 = fract(_e291);
param_12 = _e296;
let _e297 = climbing((&param_11), (&param_12));
climb = max(_e290, _e297);
let _e299 = billow;
let _e300 = billow;
let _e302 = climb;
let _e305 = dir[0u];
billow = mix(_e299, ((0.4f * _e300) + _e302), abs(_e305));
let _e308 = w;
let _e309 = billow;
lineWidth = (_e308 * (0.25f + (1.5f * _e309)));
let _e313 = lineWidth;
let _e314 = k;
line = (1f - smoothstep(0f, _e313, abs(_e314)));
tongue = 0f;
let _e318 = rise;
if (abs(_e318) > 0.0001f) {
let _e321 = k;
let _e322 = rise;
s_1 = (_e321 / _e322);
let _e324 = s_1;
if (_e324 >= 0f) {
let _e326 = s_1;
tongue = clamp((1f - _e326), 0f, 1f);
}
}
let _e329 = line;
let _e330 = tongue;
let _e332 = burn;
heat = (max(_e329, _e330) * _e332);
let _e334 = k;
near = (1f - smoothstep(0f, 0.45f, abs(_e334)));
let _e338 = q;
let _e340 = t;
h_1 = ((_e338 * vec2<f32>(9f, 5f)) + vec2<f32>(0f, (-(_e340) * 3f)));
let _e345 = h_1;
param_13 = _e345;
let _e346 = noise((&param_13));
let _e347 = h_1;
param_14 = (_e347 + vec2(31.7f));
let _e350 = noise((&param_14));
let _e355 = near;
let _e356 = heat;
let _e360 = burn;
shimmer = ((((vec2<f32>(_e346, _e350) - vec2(0.5f)) * 0.012f) * min((_e355 + _e356), 1f)) * _e360);
let _e362 = (*uv_2);
let _e363 = shimmer;
param_15 = (_e362 + _e363);
let _e365 = mirror((&param_15));
param_16 = _e365;
let _e366 = getFromColor((&param_16));
a = _e366;
let _e367 = (*uv_2);
param_17 = _e367;
let _e368 = getToColor((&param_17));
b = _e368;
let _e369 = k;
if (_e369 > 0f) {
let _e371 = scorchAmount;
let _e372 = near;
local_1 = (_e371 * _e372);
} else {
local_1 = 0f;
}
let _e374 = local_1;
brown = _e374;
let _e375 = a;
lum = dot(_e375.xyz, vec3<f32>(0.299f, 0.587f, 0.114f));
let _e378 = a;
let _e380 = lum;
let _e382 = brown;
let _e385 = brown;
let _e389 = brown;
let _e391 = near;
let _e393 = near;
let _e396 = ((mix(_e378.xyz, (vec3<f32>(0.9f, 0.55f, 0.28f) * _e380), vec3(_e382)) * (1f - (0.35f * _e385))) * (1f - (((0.9f * _e389) * _e391) * _e393)));
a[0u] = _e396.x;
a[1u] = _e396.y;
a[2u] = _e396.z;
let _e403 = k;
if (_e403 < 0f) {
let _e405 = glowAmount;
let _e406 = near;
local_2 = (_e405 * _e406);
} else {
local_2 = 0f;
}
let _e408 = local_2;
g = _e408;
let _e409 = b;
let _e411 = g;
let _e417 = uniforms.color;
let _e419 = g;
let _e421 = g;
let _e423 = ((_e409.xyz * mix(vec3<f32>(1f, 1f, 1f), vec3<f32>(1f, 0.6f, 0.35f), vec3((0.7f * _e411)))) + (((_e417 * 0.4f) * _e419) * _e421));
b[0u] = _e423.x;
b[1u] = _e423.y;
b[2u] = _e423.z;
let _e430 = k;
let _e431 = rise;
let _e432 = reach;
if (_e430 >= max(0.45f, max(_e431, _e432))) {
let _e437 = a[3u];
let _e439 = a;
return select(vec4<f32>(0f, 0f, 0f, 0f), _e439, vec4((_e437 > 0f)));
}
let _e442 = k;
let _e444 = rise;
let _e446 = reach;
if (-(_e442) >= max(0.45f, max(-(_e444), _e446))) {
let _e451 = b[3u];
let _e453 = b;
return select(vec4<f32>(0f, 0f, 0f, 0f), _e453, vec4((_e451 > 0f)));
}
let _e456 = w;
let _e458 = w;
let _e460 = k;
m = smoothstep((-0.5f * _e456), (0.5f * _e458), _e460);
let _e462 = b;
let _e465 = b[3u];
let _e466 = (_e462.xyz * _e465);
let _e468 = b[3u];
let _e473 = a;
let _e476 = a[3u];
let _e477 = (_e473.xyz * _e476);
let _e479 = a[3u];
let _e484 = m;
c_1 = mix(vec4<f32>(_e466.x, _e466.y, _e466.z, _e468), vec4<f32>(_e477.x, _e477.y, _e477.z, _e479), vec4(_e484));
let _e488 = c_1[3u];
if (_e488 <= 0f) {
return vec4<f32>(0f, 0f, 0f, 0f);
}
let _e490 = c_1;
let _e493 = c_1[3u];
col = (_e490.xyz / vec3(_e493));
let _e497 = q[0u];
let _e499 = dir[0u];
let _e504 = q[1u];
let _e506 = dir[0u];
let _e510 = t;
f_1 = vec2<f32>((_e497 * mix(10f, 6f, abs(_e499))), ((_e504 * mix(1.8f, 3.2f, abs(_e506))) - (_e510 * 2.4f)));
let _e515 = q[0u];
let _e518 = q[1u];
let _e520 = t;
param_18 = vec2<f32>((_e515 * 2.5f), ((_e518 * 1.5f) - (_e520 * 1.2f)));
let _e524 = fbm((&param_18));
sway = _e524;
let _e525 = f_1;
let _e526 = sway;
param_19 = (_e525 + vec2<f32>(((1.5f * _e526) - 0.75f), 0f));
let _e531 = fbm((&param_19));
n = _e531;
let _e532 = n;
n = clamp(((1.7f * _e532) - 0.35f), 0f, 1f);
let _e536 = lineWidth;
let _e538 = k;
let _e539 = w;
let _e541 = sway;
let _e548 = burn;
let _e551 = dir[0u];
core = (((1f - smoothstep(0f, (0.35f * _e536), abs((_e538 + ((0.4f * _e539) * (_e541 - 0.5f)))))) * _e548) * (1f - (0.5f * abs(_e551))));
let _e556 = rise;
if (_e556 > 0f) {
let _e558 = k;
let _e560 = w;
local_3 = clamp((-(_e558) / _e560), 0f, 1f);
} else {
let _e563 = rise;
if (_e563 < 0f) {
let _e565 = k;
let _e566 = w;
local_4 = clamp((_e565 / _e566), 0f, 1f);
} else {
local_4 = 0f;
}
let _e569 = local_4;
local_3 = _e569;
}
let _e570 = local_3;
root = _e570;
let _e572 = dir[1u];
let _e574 = root;
root = (_e574 * abs(_e572));
let _e576 = heat;
let _e578 = core;
let _e580 = n;
let _e585 = n;
let _e588 = root;
flame = clamp((((_e576 * 0.95f) + ((0.45f * _e578) * (0.75f + (0.25f * _e580)))) - (((1f - _e585) * 1.1f) * (1f - (0.8f * _e588)))), 0f, 1f);
let _e594 = root;
let _e597 = flame;
body = smoothstep(0f, (0.08f + (0.5f * _e594)), _e597);
let _e599 = col;
let _e600 = body;
let _e604 = flame;
param_20 = _e604;
let _e605 = fire((&param_20));
let _e606 = flame;
let _e610 = body;
col = ((_e599 * (1f - (0.7f * _e600))) + ((_e605 * (0.45f + (0.65f * _e606))) * _e610));
let _e614 = uniforms.color;
let _e616 = heat;
let _e618 = heat;
let _e620 = body;
let _e623 = col;
col = (_e623 + ((((_e614 * 0.25f) * _e616) * _e618) * (1f - _e620)));
let _e625 = col;
let _e628 = clamp(_e625, vec3(0f), vec3(1f));
let _e630 = c_1[3u];
return vec4<f32>(_e628.x, _e628.y, _e628.z, _e630);
}
`,
  },
  FlowDissolve: {
    author: "gre",
    licence: "MIT",
    params: {
      direction: { kind: "vector", value: [1, 0] },
      travel: { kind: "number", value: 0.4, min: 0, max: 1 },
      swirl: { kind: "number", value: 1, min: 0, max: 2 },
      seed: { kind: "number", value: 0 },
    },
    source: `// FlowDissolve — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/FlowDissolve.glsl
// Author: gre
// License: MIT
// Description: Both images ride one current full of eddies: a sharp front sweeps across it and is wound into curls by every eddy it crosses, the outgoing image carried downstream ahead of it while the incoming one pours in behind, until the incoming image settles sharp
struct Uniforms {
direction: vec2<f32>,
travel: f32,
swirl: f32,
seed: f32,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e54 = (*uv)[0u];
let _e56 = (*uv)[1u];
let _e59 = gl_to(vec2<f32>(_e54, (1f - _e56)));
return _e59;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e54 = (*uv_1)[0u];
let _e56 = (*uv_1)[1u];
let _e59 = gl_from(vec2<f32>(_e54, (1f - _e56)));
return _e59;
}
fn fold(p: ptr<function, vec2<f32>>, s: ptr<function, vec2<f32>>) -> vec2<f32> {
var u: vec2<f32>;
let _e55 = (*p);
let _e56 = (*s);
u = ((_e55 / _e56) + vec2(0.5f));
let _e60 = u;
let _e61 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e60 - (floor((_e60 / _e61)) * _e61)))));
}
fn stir(x: ptr<function, vec2<f32>>, e: ptr<function, mat3x3<f32>>) -> vec2<f32> {
var rx: vec3<f32>;
var ry: vec3<f32>;
var g: vec3<f32>;
let _e58 = (*x)[0u];
let _e60 = (*e)[0];
rx = (vec3(_e58) - _e60);
let _e64 = (*x)[1u];
let _e66 = (*e)[1];
ry = (vec3(_e64) - _e66);
let _e70 = (*e)[2];
let _e71 = rx;
let _e72 = rx;
let _e74 = ry;
let _e75 = ry;
g = (_e70 * exp((-(((_e71 * _e72) + (_e74 * _e75))) / vec3(0.0289f))));
let _e83 = g;
let _e84 = ry;
let _e87 = g;
let _e88 = rx;
return vec2<f32>(-(dot(_e83, _e84)), dot(_e87, _e88));
}
fn hash(p_1: ptr<function, vec2<f32>>) -> vec3<f32> {
var p3_: vec3<f32>;
let _e54 = (*p_1);
p3_ = fract((_e54.xyx * vec3<f32>(0.1031f, 0.103f, 0.0973f)));
let _e58 = p3_;
let _e59 = p3_;
let _e64 = p3_;
p3_ = (_e64 + vec3(dot(_e58, (_e59.yxz + vec3(33.33f)))));
let _e67 = p3_;
let _e69 = p3_;
let _e72 = p3_;
return fract(((_e67.xxy + _e69.yzz) * _e72.zyx));
}
fn eddy(c: ptr<function, vec2<f32>>) -> vec3<f32> {
var h: vec3<f32>;
var param: vec2<f32>;
let _e55 = (*c);
let _e57 = uniforms.seed;
param = (_e55 + vec2((47f * _e57)));
let _e61 = hash((&param));
h = _e61;
let _e62 = (*c);
let _e65 = h;
let _e71 = (((_e62 + vec2(0.5f)) + ((_e65.xy - vec2(0.5f)) * 0.4f)) * 0.5f);
let _e73 = h[2u];
let _e77 = h[2u];
return vec3<f32>(_e71.x, _e71.y, (select(1f, -1f, (_e73 < 0.5f)) * (0.7f + (0.6f * abs((_e77 - 0.5f))))));
}
fn eddies(c_1: ptr<function, vec2<f32>>) -> mat3x3<f32> {
var l: vec3<f32>;
var param_1: vec2<f32>;
var m: vec3<f32>;
var param_2: vec2<f32>;
var r: vec3<f32>;
var param_3: vec2<f32>;
let _e59 = (*c_1);
param_1 = (_e59 - vec2<f32>(1f, 0f));
let _e61 = eddy((&param_1));
l = _e61;
let _e62 = (*c_1);
param_2 = _e62;
let _e63 = eddy((&param_2));
m = _e63;
let _e64 = (*c_1);
param_3 = (_e64 + vec2<f32>(1f, 0f));
let _e66 = eddy((&param_3));
r = _e66;
let _e68 = l[0u];
let _e70 = m[0u];
let _e72 = r[0u];
let _e74 = l[1u];
let _e76 = m[1u];
let _e78 = r[1u];
let _e80 = l[2u];
let _e82 = m[2u];
let _e84 = r[2u];
return mat3x3<f32>(vec3<f32>(_e68, _e70, _e72), vec3<f32>(_e74, _e76, _e78), vec3<f32>(_e80, _e82, _e84));
}
fn flow(x_1: ptr<function, vec2<f32>>, drift: ptr<function, vec2<f32>>, cell: ptr<function, vec2<f32>>, e0_: ptr<function, mat3x3<f32>>, e1_: ptr<function, mat3x3<f32>>, e2_: ptr<function, mat3x3<f32>>) -> vec2<f32> {
var c_2: vec2<f32>;
var param_4: vec2<f32>;
var param_5: vec2<f32>;
var param_6: vec2<f32>;
var param_7: vec2<f32>;
var param_8: mat3x3<f32>;
var param_9: vec2<f32>;
var param_10: mat3x3<f32>;
var param_11: vec2<f32>;
var param_12: mat3x3<f32>;
let _e68 = (*x_1);
c_2 = floor((_e68 / vec2(0.5f)));
let _e72 = c_2;
let _e73 = (*cell);
if any((_e72 != _e73)) {
let _e76 = c_2;
(*cell) = _e76;
let _e77 = c_2;
param_4 = (_e77 - vec2<f32>(0f, 1f));
let _e79 = eddies((&param_4));
(*e0_) = _e79;
let _e80 = c_2;
param_5 = _e80;
let _e81 = eddies((&param_5));
(*e1_) = _e81;
let _e82 = c_2;
param_6 = (_e82 + vec2<f32>(0f, 1f));
let _e84 = eddies((&param_6));
(*e2_) = _e84;
}
let _e85 = (*drift);
let _e87 = uniforms.swirl;
let _e89 = (*x_1);
param_7 = _e89;
let _e90 = (*e0_);
param_8 = _e90;
let _e91 = stir((&param_7), (&param_8));
let _e92 = (*x_1);
param_9 = _e92;
let _e93 = (*e1_);
param_10 = _e93;
let _e94 = stir((&param_9), (&param_10));
let _e96 = (*x_1);
param_11 = _e96;
let _e97 = (*e2_);
param_12 = _e97;
let _e98 = stir((&param_11), (&param_12));
return (_e85 + (((_e91 + _e94) + _e98) * (_e87 * 9f)));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var d: vec2<f32>;
var s_1: vec2<f32>;
var x_2: vec2<f32>;
var e_1: f32;
var ha: f32;
var hb: f32;
var hf: f32;
var cell_1: vec2<f32>;
var e0_1: mat3x3<f32>;
var e1_1: mat3x3<f32>;
var e2_1: mat3x3<f32>;
var xf: vec2<f32>;
var i: i32;
var mid: vec2<f32>;
var param_13: vec2<f32>;
var param_14: vec2<f32>;
var param_15: vec2<f32>;
var param_16: mat3x3<f32>;
var param_17: mat3x3<f32>;
var param_18: mat3x3<f32>;
var param_19: vec2<f32>;
var param_20: vec2<f32>;
var param_21: vec2<f32>;
var param_22: mat3x3<f32>;
var param_23: mat3x3<f32>;
var param_24: mat3x3<f32>;
var ext: f32;
var f: f32;
var m_1: f32;
var xa: vec2<f32>;
var xb: vec2<f32>;
var a: vec4<f32>;
var b: vec4<f32>;
var wsum: f32;
var i_1: i32;
var t: f32;
var t2_: f32;
var t4_: f32;
var w: f32;
var param_25: vec2<f32>;
var param_26: vec2<f32>;
var param_27: vec2<f32>;
var param_28: mat3x3<f32>;
var param_29: mat3x3<f32>;
var param_30: mat3x3<f32>;
var c_3: vec4<f32>;
var param_31: vec2<f32>;
var param_32: vec2<f32>;
var param_33: vec2<f32>;
var param_34: vec2<f32>;
var param_35: vec2<f32>;
var param_36: vec2<f32>;
var param_37: mat3x3<f32>;
var param_38: mat3x3<f32>;
var param_39: mat3x3<f32>;
var c_4: vec4<f32>;
var param_40: vec2<f32>;
var param_41: vec2<f32>;
var param_42: vec2<f32>;
var c_5: vec4<f32>;
var local: vec4<f32>;
let _e115 = uniforms.direction;
d = normalize(_e115);
let _e118 = (nsh.size.x / nsh.size.y);
let _e121 = (nsh.size.x / nsh.size.y);
s_1 = (vec2<f32>(_e118, 1f) / vec2(min(_e121, 1f)));
let _e125 = (*uv_2);
let _e128 = s_1;
x_2 = ((_e125 - vec2(0.5f)) * _e128);
let _e131 = nsh.progress;
let _e133 = nsh.progress;
let _e136 = nsh.progress;
e_1 = ((_e131 * _e133) * (3f - (2f * _e136)));
let _e141 = uniforms.travel;
let _e143 = e_1;
ha = ((-(_e141) * _e143) / 16f);
let _e147 = uniforms.travel;
let _e148 = e_1;
hb = ((_e147 * (1f - _e148)) / 16f);
let _e153 = nsh.progress;
hf = (-0.07f * sin((3.1415927f * _e153)));
cell_1 = vec2<f32>(100000f, 100000f);
e0_1 = mat3x3<f32>(vec3<f32>(0f, 0f, 0f), vec3<f32>(0f, 0f, 0f), vec3<f32>(0f, 0f, 0f));
e1_1 = mat3x3<f32>(vec3<f32>(0f, 0f, 0f), vec3<f32>(0f, 0f, 0f), vec3<f32>(0f, 0f, 0f));
e2_1 = mat3x3<f32>(vec3<f32>(0f, 0f, 0f), vec3<f32>(0f, 0f, 0f), vec3<f32>(0f, 0f, 0f));
let _e157 = x_2;
xf = _e157;
i = 0i;
loop {
let _e158 = i;
if (_e158 < 16i) {
let _e160 = xf;
let _e161 = hf;
let _e163 = xf;
param_13 = _e163;
param_14 = vec2<f32>(0f, 0f);
let _e164 = cell_1;
param_15 = _e164;
let _e165 = e0_1;
param_16 = _e165;
let _e166 = e1_1;
param_17 = _e166;
let _e167 = e2_1;
param_18 = _e167;
let _e168 = flow((&param_13), (&param_14), (&param_15), (&param_16), (&param_17), (&param_18));
let _e169 = param_15;
cell_1 = _e169;
let _e170 = param_16;
e0_1 = _e170;
let _e171 = param_17;
e1_1 = _e171;
let _e172 = param_18;
e2_1 = _e172;
mid = (_e160 + (_e168 * (0.5f * _e161)));
let _e175 = hf;
let _e176 = mid;
param_19 = _e176;
param_20 = vec2<f32>(0f, 0f);
let _e177 = cell_1;
param_21 = _e177;
let _e178 = e0_1;
param_22 = _e178;
let _e179 = e1_1;
param_23 = _e179;
let _e180 = e2_1;
param_24 = _e180;
let _e181 = flow((&param_19), (&param_20), (&param_21), (&param_22), (&param_23), (&param_24));
let _e182 = param_21;
cell_1 = _e182;
let _e183 = param_22;
e0_1 = _e183;
let _e184 = param_23;
e1_1 = _e184;
let _e185 = param_24;
e2_1 = _e185;
let _e187 = xf;
xf = (_e187 + (_e181 * _e175));
continue;
} else {
break;
}
continuing {
let _e189 = i;
i = (_e189 + 1i);
}
}
let _e191 = d;
let _e193 = s_1;
ext = ((0.5f * dot(abs(_e191), _e193)) + 0.02f);
let _e197 = ext;
let _e199 = ext;
let _e201 = nsh.progress;
let _e202 = e_1;
let _e206 = xf;
let _e207 = d;
f = (mix(-(_e197), _e199, (0.5f * (_e201 + _e202))) - dot(_e206, _e207));
let _e210 = f;
m_1 = smoothstep(-0.006f, 0.006f, _e210);
let _e212 = x_2;
xa = _e212;
let _e213 = x_2;
xb = _e213;
a = vec4<f32>(0f, 0f, 0f, 0f);
b = vec4<f32>(0f, 0f, 0f, 0f);
wsum = 0f;
i_1 = 1i;
loop {
let _e214 = i_1;
if (_e214 <= 16i) {
let _e216 = i_1;
t = (f32(_e216) / 16f);
let _e219 = t;
let _e220 = t;
t2_ = (_e219 * _e220);
let _e222 = t2_;
let _e223 = t2_;
t4_ = (_e222 * _e223);
let _e225 = t4_;
let _e226 = t4_;
w = (0.02f + (_e225 * _e226));
let _e229 = w;
let _e230 = wsum;
wsum = (_e230 + _e229);
let _e232 = m_1;
if (_e232 < 1f) {
let _e234 = ha;
let _e235 = d;
let _e237 = xa;
param_25 = _e237;
param_26 = (_e235 * 0.5f);
let _e238 = cell_1;
param_27 = _e238;
let _e239 = e0_1;
param_28 = _e239;
let _e240 = e1_1;
param_29 = _e240;
let _e241 = e2_1;
param_30 = _e241;
let _e242 = flow((&param_25), (&param_26), (&param_27), (&param_28), (&param_29), (&param_30));
let _e243 = param_27;
cell_1 = _e243;
let _e244 = param_28;
e0_1 = _e244;
let _e245 = param_29;
e1_1 = _e245;
let _e246 = param_30;
e2_1 = _e246;
let _e248 = xa;
xa = (_e248 + (_e242 * _e234));
let _e250 = xa;
param_31 = _e250;
let _e251 = s_1;
param_32 = _e251;
let _e252 = fold((&param_31), (&param_32));
param_33 = _e252;
let _e253 = getFromColor((&param_33));
c_3 = _e253;
let _e254 = w;
let _e255 = c_3;
let _e258 = c_3[3u];
let _e259 = (_e255.xyz * _e258);
let _e261 = c_3[3u];
let _e267 = a;
a = (_e267 + (vec4<f32>(_e259.x, _e259.y, _e259.z, _e261) * _e254));
}
let _e269 = m_1;
if (_e269 > 0f) {
let _e271 = hb;
let _e272 = d;
let _e274 = xb;
param_34 = _e274;
param_35 = (_e272 * 0.5f);
let _e275 = cell_1;
param_36 = _e275;
let _e276 = e0_1;
param_37 = _e276;
let _e277 = e1_1;
param_38 = _e277;
let _e278 = e2_1;
param_39 = _e278;
let _e279 = flow((&param_34), (&param_35), (&param_36), (&param_37), (&param_38), (&param_39));
let _e280 = param_36;
cell_1 = _e280;
let _e281 = param_37;
e0_1 = _e281;
let _e282 = param_38;
e1_1 = _e282;
let _e283 = param_39;
e2_1 = _e283;
let _e285 = xb;
xb = (_e285 + (_e279 * _e271));
let _e287 = xb;
param_40 = _e287;
let _e288 = s_1;
param_41 = _e288;
let _e289 = fold((&param_40), (&param_41));
param_42 = _e289;
let _e290 = getToColor((&param_42));
c_4 = _e290;
let _e291 = w;
let _e292 = c_4;
let _e295 = c_4[3u];
let _e296 = (_e292.xyz * _e295);
let _e298 = c_4[3u];
let _e304 = b;
b = (_e304 + (vec4<f32>(_e296.x, _e296.y, _e296.z, _e298) * _e291));
}
continue;
} else {
break;
}
continuing {
let _e306 = i_1;
i_1 = (_e306 + 1i);
}
}
let _e308 = a;
let _e309 = b;
let _e310 = m_1;
let _e313 = wsum;
c_5 = (mix(_e308, _e309, vec4(_e310)) / vec4(_e313));
let _e316 = m_1;
let _e319 = f;
let _e326 = nsh.progress;
let _e331 = c_5;
let _e333 = (_e331.xyz * (1f - (((0.3f * (1f - _e316)) * exp((-(abs(_e319)) / 0.03f))) * sin((3.1415927f * _e326)))));
c_5[0u] = _e333.x;
c_5[1u] = _e333.y;
c_5[2u] = _e333.z;
let _e341 = c_5[3u];
if (_e341 > 0f) {
let _e343 = c_5;
let _e346 = c_5[3u];
let _e348 = (_e343.xyz / vec3(_e346));
let _e350 = c_5[3u];
local = vec4<f32>(_e348.x, _e348.y, _e348.z, _e350);
} else {
local = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e355 = local;
return _e355;
}
`,
  },
  Globe: {
    author: "gre",
    licence: "MIT",
    params: {
      size: { kind: "number", value: 0.42, min: 0.25, max: 0.5 },
      shading: { kind: "number", value: 0.7, min: 0, max: 1 },
    },
    source: `// Globe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Globe.glsl
// Author: gre
// License: MIT
// Description: The outgoing image curls round into a shaded globe like a world map over a soft blurred backdrop; the globe spins half a turn to bring the incoming image round from its far side, which then unrolls flat to fill the frame
struct Uniforms {
size: f32,
shading: f32,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e69 = (*uv)[0u];
let _e71 = (*uv)[1u];
let _e74 = gl_from(vec2<f32>(_e69, (1f - _e71)));
return _e74;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e69 = (*uv_1)[0u];
let _e71 = (*uv_1)[1u];
let _e74 = gl_to(vec2<f32>(_e69, (1f - _e71)));
return _e74;
}
fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e68 = (*v);
let _e69 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e68 - (floor((_e68 / _e69)) * _e69)))));
}
fn backdrop(uv_2: ptr<function, vec2<f32>>, w: ptr<function, f32>, s: ptr<function, f32>) -> vec4<f32> {
var q: vec2<f32>;
var c: vec4<f32>;
var g: vec2<f32>;
var turn: mat2x2<f32>;
var i: i32;
var o: vec2<f32>;
var x: vec4<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
let _e81 = (*uv_2);
let _e84 = (*w);
q = (vec2(0.5f) + ((_e81 - vec2(0.5f)) * (1f - (0.1f * _e84))));
c = vec4<f32>(0f, 0f, 0f, 0f);
g = vec2<f32>(1f, 0f);
turn = mat2x2<f32>(vec2<f32>(-0.7373689f, 0.6754903f), vec2<f32>(-0.6754903f, -0.7373689f));
i = 0i;
loop {
let _e90 = i;
if (_e90 < 24i) {
let _e92 = (*w);
let _e94 = i;
let _e100 = g;
let _e103 = (nsh.size.x / nsh.size.y);
o = ((_e100 * ((0.04f * _e92) * sqrt(((f32(_e94) + 0.5f) / 24f)))) * vec2<f32>((1f / _e103), 1f));
let _e107 = q;
let _e108 = o;
param = (_e107 + _e108);
let _e110 = mirror((&param));
param_1 = _e110;
let _e111 = getFromColor((&param_1));
let _e112 = q;
let _e113 = o;
param_2 = (_e112 + _e113);
let _e115 = mirror((&param_2));
param_3 = _e115;
let _e116 = getToColor((&param_3));
let _e117 = (*s);
x = mix(_e111, _e116, vec4(_e117));
let _e120 = x;
let _e123 = x[3u];
let _e124 = (_e120.xyz * _e123);
let _e126 = x[3u];
let _e131 = c;
c = (_e131 + vec4<f32>(_e124.x, _e124.y, _e124.z, _e126));
let _e133 = turn;
let _e134 = g;
g = (_e133 * _e134);
continue;
} else {
break;
}
continuing {
let _e136 = i;
i = (_e136 + 1i);
}
}
let _e138 = c;
let _e141 = c[3u];
let _e145 = (*w);
let _e148 = ((_e138.xyz / vec3(max(_e141, 0.000001f))) * (1f - (0.4f * _e145)));
let _e150 = c[3u];
return vec4<f32>(_e148.x, _e148.y, _e148.z, (_e150 / 24f));
}
fn lat(s_1: ptr<function, f32>) -> f32 {
var s2_: f32;
var local: f32;
let _e70 = (*s_1);
let _e71 = (*s_1);
s2_ = (_e70 * _e71);
let _e73 = (*s_1);
if (abs(_e73) < 0.25f) {
let _e76 = (*s_1);
let _e77 = s2_;
let _e78 = s2_;
let _e79 = s2_;
local = (_e76 * (1f + (_e77 * (0.16666667f + (_e78 * (0.075f + (_e79 * 0.0446429f)))))));
} else {
let _e87 = (*s_1);
local = asin(clamp(_e87, -1f, 1f));
}
let _e90 = local;
return _e90;
}
fn arc(y: ptr<function, f32>, x_1: ptr<function, f32>) -> f32 {
var q_1: f32;
var q2_: f32;
var local_1: f32;
let _e72 = (*y);
let _e73 = (*x_1);
q_1 = (_e72 / max(_e73, 0.0000001f));
let _e76 = q_1;
let _e77 = q_1;
q2_ = (_e76 * _e77);
let _e79 = q_1;
if (abs(_e79) < 0.25f) {
let _e82 = q_1;
let _e83 = q2_;
let _e84 = q2_;
let _e85 = q2_;
local_1 = (_e82 * (1f - (_e83 * (0.33333334f - (_e84 * (0.2f - (_e85 / 7f)))))));
} else {
let _e93 = (*y);
let _e94 = (*x_1);
local_1 = atan2(_e93, max(_e94, 0.0000001f));
}
let _e97 = local_1;
return _e97;
}
fn transition(uv_3: ptr<function, vec2<f32>>) -> vec4<f32> {
var p: f32;
var w_1: f32;
var spin: f32;
var r1_: f32;
var wc: f32;
var R: f32;
var ax: f32;
var a: f32;
var closed: f32;
var L: f32;
var ay: f32;
var sc: vec2<f32>;
var d: vec3<f32>;
var b: f32;
var cc: f32;
var disc: f32;
var t: f32;
var h: vec3<f32>;
var n: vec3<f32>;
var cs: f32;
var sn: f32;
var m: vec3<f32>;
var back: bool;
var lon: f32;
var local_2: f32;
var param_4: f32;
var param_5: f32;
var param_6: f32;
var param_7: f32;
var tuv: vec2<f32>;
var param_8: f32;
var rs: f32;
var ds: f32;
var aa: f32;
var e: vec2<f32>;
var cov: f32;
var bg: vec4<f32>;
var local_3: vec4<f32>;
var param_9: vec2<f32>;
var param_10: f32;
var param_11: f32;
var shadow: f32;
var col: vec4<f32>;
var local_4: vec4<f32>;
var param_12: vec2<f32>;
var param_13: vec2<f32>;
var diff: f32;
var k: f32;
var seam: f32;
var spec: f32;
var o_1: vec4<f32>;
let _e120 = nsh.progress;
p = _e120;
let _e121 = p;
let _e123 = p;
w_1 = min(smoothstep(0f, 0.48f, _e121), (1f - smoothstep(0.52f, 1f, _e123)));
let _e127 = p;
spin = smoothstep(0.2f, 0.8f, _e127);
let _e130 = uniforms.size;
let _e132 = (nsh.size.x / nsh.size.y);
r1_ = (_e130 * min(_e132, 1f));
let _e135 = w_1;
wc = max(_e135, 0.0001f);
let _e137 = r1_;
let _e138 = wc;
R = (_e137 / _e138);
let _e141 = (nsh.size.x / nsh.size.y);
let _e142 = r1_;
let _e145 = w_1;
ax = mix(1f, (_e141 / (3.1415927f * _e142)), _e145);
let _e147 = spin;
a = (3.1415927f * _e147);
let _e149 = a;
let _e150 = a;
closed = smoothstep(0f, 0.6f, min(_e149, (3.1415927f - _e150)));
let _e155 = (nsh.size.x / nsh.size.y);
let _e157 = wc;
let _e159 = r1_;
let _e160 = ax;
let _e163 = closed;
L = mix((((0.5f * _e155) * _e157) / (_e159 * _e160)), 1.5707964f, _e163);
let _e165 = r1_;
let _e168 = w_1;
ay = mix(1f, (1f / (3.1415927f * _e165)), _e168);
let _e170 = (*uv_3);
let _e174 = (nsh.size.x / nsh.size.y);
sc = ((_e170 - vec2(0.5f)) * vec2<f32>(_e174, 1f));
let _e177 = sc;
d = normalize(vec3<f32>(_e177.x, _e177.y, 2f));
let _e182 = R;
let _e186 = d[2u];
b = (-((2f + _e182)) * _e186);
let _e188 = R;
cc = (4f + (4f * _e188));
let _e191 = b;
let _e192 = b;
let _e194 = cc;
disc = max(((_e191 * _e192) - _e194), 0f);
let _e197 = cc;
let _e198 = b;
let _e200 = disc;
t = (_e197 / (-(_e198) + sqrt(_e200)));
let _e204 = d;
let _e205 = t;
h = (_e204 * _e205);
let _e207 = h;
let _e208 = _e207.xy;
let _e210 = h[2u];
let _e212 = R;
let _e217 = R;
n = (vec3<f32>(_e208.x, _e208.y, ((_e210 - 2f) - _e212)) / vec3(_e217));
let _e220 = a;
cs = cos(_e220);
let _e222 = a;
sn = sin(_e222);
let _e224 = cs;
let _e226 = n[0u];
let _e228 = sn;
let _e230 = n[2u];
let _e234 = n[1u];
let _e235 = sn;
let _e238 = n[0u];
let _e240 = cs;
let _e242 = n[2u];
m = vec3<f32>(((_e224 * _e226) + (_e228 * _e230)), _e234, ((-(_e235) * _e238) + (_e240 * _e242)));
let _e247 = m[2u];
back = (_e247 > 0f);
let _e249 = back;
if _e249 {
let _e251 = m[0u];
param_4 = _e251;
let _e253 = m[2u];
param_5 = _e253;
let _e254 = arc((&param_4), (&param_5));
local_2 = -(_e254);
} else {
let _e257 = m[2u];
let _e260 = m[0u];
param_6 = _e260;
param_7 = -(_e257);
let _e261 = arc((&param_6), (&param_7));
local_2 = _e261;
}
let _e262 = local_2;
lon = _e262;
let _e263 = lon;
let _e265 = L;
let _e267 = R;
let _e269 = m[1u];
param_8 = _e269;
let _e270 = lat((&param_8));
let _e272 = ay;
tuv = (vec2<f32>(((0.5f * _e263) / _e265), ((_e267 * _e270) * _e272)) + vec2(0.5f));
let _e277 = R;
let _e279 = cc;
rs = ((2f * _e277) / sqrt(_e279));
let _e282 = sc;
ds = length(_e282);
let _e284 = w_1;
aa = ((0.003f * min(1f, (20f * _e284))) + 0.000001f);
let _e289 = tuv;
let _e290 = tuv;
let _e295 = (nsh.size.x / nsh.size.y);
let _e298 = closed;
let _e299 = aa;
e = ((min(_e289, (vec2(1f) - _e290)) * vec2<f32>(_e295, 1f)) + vec2<f32>((_e298 * _e299), 0f));
let _e304 = e[0u];
let _e306 = e[1u];
let _e308 = aa;
let _e312 = rs;
let _e313 = ds;
let _e315 = aa;
cov = (clamp((0.5f + (min(_e304, _e306) / _e308)), 0f, 1f) * clamp((0.5f + ((_e312 - _e313) / _e315)), 0f, 1f));
let _e320 = cov;
if (_e320 < 1f) {
let _e322 = (*uv_3);
param_9 = _e322;
let _e323 = w_1;
param_10 = _e323;
let _e324 = spin;
param_11 = _e324;
let _e325 = backdrop((&param_9), (&param_10), (&param_11));
local_3 = _e325;
} else {
local_3 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e326 = local_3;
bg = _e326;
let _e327 = rs;
let _e329 = rs;
let _e331 = sc;
let _e332 = rs;
shadow = (1f - smoothstep((0.85f * _e327), (1.3f * _e329), length((_e331 - (vec2<f32>(0.03f, -0.05f) * _e332)))));
let _e338 = w_1;
let _e340 = shadow;
let _e343 = bg;
let _e345 = (_e343.xyz * (1f - ((0.45f * _e338) * _e340)));
bg[0u] = _e345.x;
bg[1u] = _e345.y;
bg[2u] = _e345.z;
let _e352 = back;
if _e352 {
let _e353 = tuv;
param_12 = clamp(_e353, vec2(0f), vec2(1f));
let _e357 = getToColor((&param_12));
local_4 = _e357;
} else {
let _e358 = tuv;
param_13 = clamp(_e358, vec2(0f), vec2(1f));
let _e362 = getFromColor((&param_13));
local_4 = _e362;
}
let _e363 = local_4;
col = _e363;
let _e364 = n;
diff = (max(dot(_e364, vec3<f32>(-0.4499775f, 0.499975f, -0.739963f)), 0f) / 0.739963f);
let _e369 = uniforms.shading;
let _e370 = w_1;
k = (_e369 * _e370);
let _e372 = k;
let _e375 = m[2u];
seam = (1f - ((0.6f * _e372) * (1f - smoothstep(0f, 0.03f, abs(_e375)))));
let _e381 = n;
let _e383 = d;
spec = pow(max(dot(reflect(vec3<f32>(0.4499775f, -0.499975f, 0.739963f), _e381), -(_e383)), 0f), 30f);
let _e388 = col;
let _e390 = diff;
let _e393 = k;
let _e396 = seam;
let _e398 = k;
let _e400 = spec;
let _e403 = (((_e388.xyz * mix(1f, (0.2f + (0.85f * _e390)), _e393)) * _e396) + vec3(((0.3f * _e398) * _e400)));
col[0u] = _e403.x;
col[1u] = _e403.y;
col[2u] = _e403.z;
let _e410 = bg;
let _e413 = bg[3u];
let _e414 = (_e410.xyz * _e413);
let _e416 = bg[3u];
let _e421 = col;
let _e424 = col[3u];
let _e425 = (_e421.xyz * _e424);
let _e427 = col[3u];
let _e432 = cov;
o_1 = mix(vec4<f32>(_e414.x, _e414.y, _e414.z, _e416), vec4<f32>(_e425.x, _e425.y, _e425.z, _e427), vec4(_e432));
let _e435 = o_1;
let _e438 = o_1[3u];
let _e441 = (_e435.xyz / vec3(max(_e438, 0.000001f)));
let _e443 = o_1[3u];
return vec4<f32>(_e441.x, _e441.y, _e441.z, _e443);
}
`,
  },
  GooeyWipe: {
    author: "gre",
    licence: "MIT",
    params: {
      blobs: { kind: "number", value: 5, min: 2, max: 12 },
      smoothness: { kind: "number", value: 0.5, min: 0, max: 1 },
      highlight: { kind: "color", value: [1, 1, 1, 0.7] },
      shadow: { kind: "color", value: [0, 0, 0, 0.3] },
    },
    source: `// GooeyWipe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/GooeyWipe.glsl
// Author: gre
// License: MIT
// Description: Soft, glossy blobs of liquid pop up over the outgoing image, swell and melt into each other, revealing the incoming image until they cover the whole frame
struct Uniforms {
blobs: f32,
smoothness: f32,
highlight: vec4<f32>,
shadow: vec4<f32>,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e58 = (*uv)[0u];
let _e60 = (*uv)[1u];
let _e63 = gl_from(vec2<f32>(_e58, (1f - _e60)));
return _e63;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e58 = (*uv_1)[0u];
let _e60 = (*uv_1)[1u];
let _e63 = gl_to(vec2<f32>(_e58, (1f - _e60)));
return _e63;
}
fn fold(p: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e57 = (*p);
let _e58 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e57 - (floor((_e57 / _e58)) * _e58)))));
}
fn hash(p_1: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e58 = (*p_1);
p3_ = fract((_e58.xyx * 0.1031f));
let _e62 = p3_;
let _e63 = p3_;
let _e68 = p3_;
p3_ = (_e68 + vec3(dot(_e62, (_e63.yzx + vec3(33.33f)))));
let _e72 = p3_[0u];
let _e74 = p3_[1u];
let _e77 = p3_[2u];
return fract(((_e72 + _e74) * _e77));
}
fn blob(cell: ptr<function, vec2<f32>>, rStart: ptr<function, f32>, rEnd: ptr<function, f32>) -> vec3<f32> {
var c: vec2<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
var t0_: f32;
var param_2: vec2<f32>;
var s: f32;
var pop: f32;
var r: f32;
let _e67 = (*cell);
let _e70 = (*cell);
param = (_e70 + vec2(0.5f));
let _e73 = hash((&param));
let _e74 = (*cell);
param_1 = (_e74 + vec2(41.3f));
let _e77 = hash((&param_1));
c = ((_e67 + vec2(0.5f)) + ((vec2<f32>(_e73, _e77) - vec2(0.5f)) * 0.7f));
let _e83 = (*cell);
param_2 = (_e83 + vec2(17.9f));
let _e86 = hash((&param_2));
t0_ = (0.02f + (0.43f * _e86));
let _e90 = nsh.progress;
let _e91 = t0_;
let _e93 = t0_;
s = clamp(((_e90 - _e91) / (1f - _e93)), 0f, 1f);
let _e98 = nsh.progress;
let _e99 = t0_;
pop = clamp(((_e98 - _e99) / 0.12f), 0f, 1f);
let _e103 = pop;
let _e105 = pop;
let _e108 = pop;
pop = (1f - (((1f - _e103) * (1f - _e105)) * (1f - _e108)));
let _e112 = (*rStart);
let _e113 = pop;
let _e115 = (*rEnd);
let _e117 = s;
let _e119 = s;
r = (mix(_e112, 0.18f, _e113) + (((_e115 - 0.18f) * _e117) * sqrt(_e119)));
let _e123 = pop;
let _e127 = s;
let _e130 = pop;
let _e132 = r;
r = (_e132 + (((0.05f * sin((_e123 * 9f))) * (1f - _e127)) * _e130));
let _e134 = r;
let _e135 = c;
return vec3<f32>(_e134, _e135.x, _e135.y);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var n: f32;
var cellSize: f32;
var q: vec2<f32>;
var base: vec2<f32>;
var k: f32;
var w: f32;
var rStart_1: f32;
var rEnd_1: f32;
var m: f32;
var sum: f32;
var grad: vec2<f32>;
var rNear: f32;
var j: i32;
var i: i32;
var b: vec3<f32>;
var param_3: vec2<f32>;
var param_4: f32;
var param_5: f32;
var dq: vec2<f32>;
var l: f32;
var dist: f32;
var g: vec2<f32>;
var scale: f32;
var wt: f32;
var d: f32;
var aa: f32;
var inside: f32;
var h: f32;
var settle: f32;
var tilt: f32;
var nrm: vec3<f32>;
var halfway: vec3<f32>;
var spec: f32;
var shade: f32;
var to: vec4<f32>;
var param_6: vec2<f32>;
var param_7: vec2<f32>;
var t2_: f32;
var gloss: f32;
var from_: vec4<f32>;
var param_8: vec2<f32>;
var sh: f32;
let _e100 = uniforms.blobs;
n = max(1f, floor((_e100 + 0.5f)));
let _e105 = (nsh.size.x / nsh.size.y);
let _e107 = n;
cellSize = (max(_e105, 1f) / _e107);
let _e110 = (*uv_2)[0u];
let _e112 = (nsh.size.x / nsh.size.y);
let _e115 = (*uv_2)[1u];
let _e117 = cellSize;
q = (vec2<f32>((_e110 * _e112), _e115) / vec2(_e117));
let _e120 = q;
base = floor(_e120);
let _e123 = uniforms.smoothness;
k = (0.02f + (0.25f * _e123));
w = 0.16f;
let _e126 = k;
rStart_1 = -((0.03f + (4f * _e126)));
let _e130 = w;
rEnd_1 = ((1.2020816f + _e130) + 0.05f);
m = 1000f;
sum = 0f;
grad = vec2<f32>(0f, 0f);
rNear = 0f;
j = -3i;
loop {
let _e133 = j;
if (_e133 <= 3i) {
i = -3i;
loop {
let _e135 = i;
if (_e135 <= 3i) {
let _e137 = base;
let _e138 = i;
let _e140 = j;
param_3 = (_e137 + vec2<f32>(f32(_e138), f32(_e140)));
let _e144 = rStart_1;
param_4 = _e144;
let _e145 = rEnd_1;
param_5 = _e145;
let _e146 = blob((&param_3), (&param_4), (&param_5));
b = _e146;
let _e147 = q;
let _e148 = b;
dq = (_e147 - _e148.yz);
let _e151 = dq;
l = length(_e151);
let _e153 = l;
let _e155 = b[0u];
dist = (_e153 - _e155);
let _e157 = dq;
let _e158 = l;
g = (_e157 / vec2(max(_e158, 0.0001f)));
let _e162 = dist;
let _e163 = m;
if (_e162 < _e163) {
let _e165 = dist;
let _e166 = m;
let _e168 = k;
scale = exp(((_e165 - _e166) / _e168));
let _e171 = sum;
let _e172 = scale;
sum = ((_e171 * _e172) + 1f);
let _e175 = grad;
let _e176 = scale;
let _e178 = g;
grad = ((_e175 * _e176) + _e178);
let _e180 = dist;
m = _e180;
let _e182 = b[0u];
rNear = _e182;
} else {
let _e183 = m;
let _e184 = dist;
let _e186 = k;
wt = exp(((_e183 - _e184) / _e186));
let _e189 = wt;
let _e190 = sum;
sum = (_e190 + _e189);
let _e192 = wt;
let _e193 = g;
let _e195 = grad;
grad = (_e195 + (_e193 * _e192));
}
continue;
} else {
break;
}
continuing {
let _e197 = i;
i = (_e197 + 1i);
}
}
continue;
} else {
break;
}
continuing {
let _e199 = j;
j = (_e199 + 1i);
}
}
let _e201 = m;
let _e202 = k;
let _e203 = sum;
d = (_e201 - (_e202 * log(_e203)));
let _e207 = sum;
let _e208 = grad;
grad = (_e208 / vec2(_e207));
let _e211 = n;
aa = ((0.012f * _e211) / 5f);
let _e214 = aa;
let _e216 = aa;
let _e217 = d;
inside = (1f - smoothstep(-(_e214), _e216, _e217));
let _e220 = d;
let _e222 = w;
h = clamp((-(_e220) / _e222), 0f, 1f);
let _e226 = nsh.progress;
settle = (1f - smoothstep(0.45f, 0.85f, _e226));
let _e229 = h;
let _e231 = h;
let _e234 = settle;
tilt = (((1f - _e229) * (1f - _e231)) * _e234);
let _e236 = grad;
let _e237 = tilt;
let _e239 = ((_e236 * _e237) * 3f);
nrm = normalize(vec3<f32>(_e239.x, _e239.y, 1f));
halfway = vec3<f32>(-0.16829646f, 0.21638116f, 0.96169406f);
let _e244 = nrm;
let _e245 = halfway;
let _e249 = settle;
spec = (pow(max(dot(_e244, _e245), 0f), 200f) * _e249);
let _e251 = tilt;
let _e252 = grad;
shade = (1f - (_e251 * (0.25f + (0.3f * clamp((dot(_e252, vec2<f32>(0.6f, -0.8f)) + 0.3f), 0f, 1f)))));
let _e260 = (*uv_2);
let _e261 = grad;
let _e262 = tilt;
let _e265 = cellSize;
let _e268 = (nsh.size.x / nsh.size.y);
param_6 = (_e260 - ((((_e261 * _e262) * 0.01f) * _e265) / vec2<f32>(_e268, 1f)));
let _e272 = fold((&param_6));
param_7 = _e272;
let _e273 = getToColor((&param_7));
to = _e273;
let _e274 = tilt;
let _e275 = tilt;
t2_ = (_e274 * _e275);
let _e277 = t2_;
let _e279 = t2_;
gloss = ((0.3f * _e277) * _e279);
let _e281 = to;
let _e283 = shade;
let _e286 = uniforms.highlight;
let _e288 = spec;
let _e289 = gloss;
let _e294 = uniforms.highlight[3u];
let _e297 = mix((_e281.xyz * _e283), _e286.xyz, vec3((clamp((_e288 + _e289), 0f, 1f) * _e294)));
to[0u] = _e297.x;
to[1u] = _e297.y;
to[2u] = _e297.z;
let _e304 = (*uv_2);
param_8 = _e304;
let _e305 = getFromColor((&param_8));
from_ = _e305;
let _e308 = uniforms.shadow[3u];
let _e309 = d;
let _e314 = rNear;
sh = ((_e308 * (1f - smoothstep(0f, 0.15f, (_e309 + 0.03f)))) * smoothstep(0f, 0.3f, _e314));
let _e317 = from_;
let _e320 = uniforms.shadow;
let _e322 = sh;
let _e324 = mix(_e317.xyz, _e320.xyz, vec3(_e322));
from_[0u] = _e324.x;
from_[1u] = _e324.y;
from_[2u] = _e324.z;
let _e331 = from_;
let _e332 = to;
let _e333 = inside;
return mix(_e331, _e332, vec4(_e333));
}
`,
  },
  HeartWipe: {
    author: "gre",
    licence: "MIT",
    params: {
      center: { kind: "vector", value: [0.5, 0.5] },
      smoothness: { kind: "number", value: 0.006, min: 0, max: 0.1 },
      pulse: { kind: "number", value: 0.5, min: 0, max: 1 },
      glowColor: { kind: "color", value: [1, 0.85, 0.9] },
      glow: { kind: "number", value: 0.3, min: 0, max: 1 },
    },
    source: `// HeartWipe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/HeartWipe.glsl
// Author: gre
// License: MIT
// Description: A heart grows from the center with a little heartbeat to reveal the incoming image
struct Uniforms {
center: vec2<f32>,
smoothness: f32,
pulse: f32,
glowColor: vec3<f32>,
glow: f32,
}
fn dot2(v: ptr<function, vec2<f32>>) -> f32 {
let _e41 = (*v);
let _e42 = (*v);
return dot(_e41, _e42);
}
fn sdHeart(p: ptr<function, vec2<f32>>) -> f32 {
var param: vec2<f32>;
var param_1: vec2<f32>;
var param_2: vec2<f32>;
let _e45 = (*p)[0u];
(*p)[0u] = abs(_e45);
let _e49 = (*p)[0u];
let _e51 = (*p)[1u];
if ((_e49 + _e51) > 1f) {
let _e54 = (*p);
param = (_e54 - vec2<f32>(0.25f, 0.75f));
let _e56 = dot2((&param));
return (sqrt(_e56) - 0.35355338f);
}
let _e59 = (*p);
param_1 = (_e59 - vec2<f32>(0f, 1f));
let _e61 = dot2((&param_1));
let _e62 = (*p);
let _e64 = (*p)[0u];
let _e66 = (*p)[1u];
param_2 = (_e62 - vec2((0.5f * max((_e64 + _e66), 0f))));
let _e72 = dot2((&param_2));
let _e76 = (*p)[0u];
let _e78 = (*p)[1u];
return (sqrt(min(_e61, _e72)) * sign((_e76 - _e78)));
}
fn heartScale(p_1: ptr<function, vec2<f32>>) -> f32 {
var l: f32;
var d: vec2<f32>;
var m: vec2<f32>;
var b: f32;
var tDisk: f32;
var param_3: vec2<f32>;
var tSide: f32;
var local: f32;
var tTop: f32;
var local_1: f32;
let _e51 = (*p_1);
l = length(_e51);
let _e53 = l;
if (_e53 < 0.000001f) {
return 0f;
}
let _e56 = (*p_1)[0u];
let _e59 = (*p_1)[1u];
let _e61 = l;
d = (vec2<f32>(abs(_e56), _e59) / vec2(_e61));
m = vec2<f32>(-0.25f, -0.2f);
let _e64 = m;
let _e65 = d;
b = dot(_e64, _e65);
let _e67 = b;
let _e69 = b;
let _e70 = b;
let _e72 = m;
param_3 = _e72;
let _e73 = dot2((&param_3));
tDisk = (-(_e67) + sqrt((((_e69 * _e70) - _e73) + 0.125f)));
let _e79 = d[0u];
let _e81 = d[1u];
if (_e79 > _e81) {
let _e84 = d[0u];
let _e86 = d[1u];
local = (0.55f / (_e84 - _e86));
} else {
local = 1000000f;
}
let _e89 = local;
tSide = _e89;
let _e91 = d[0u];
let _e93 = d[1u];
if ((_e91 + _e93) > 0f) {
let _e97 = d[0u];
let _e99 = d[1u];
local_1 = (0.45f / (_e97 + _e99));
} else {
local_1 = 1000000f;
}
let _e102 = local_1;
tTop = _e102;
let _e103 = l;
let _e104 = tDisk;
let _e105 = tSide;
let _e106 = tTop;
return (_e103 / max(_e104, min(_e105, _e106)));
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e42 = (*uv)[0u];
let _e44 = (*uv)[1u];
let _e47 = gl_to(vec2<f32>(_e42, (1f - _e44)));
return _e47;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e42 = (*uv_1)[0u];
let _e44 = (*uv_1)[1u];
let _e47 = gl_from(vec2<f32>(_e42, (1f - _e44)));
return _e47;
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var a: vec4<f32>;
var param_4: vec2<f32>;
var b_1: vec4<f32>;
var param_5: vec2<f32>;
var asp: vec2<f32>;
var c: vec2<f32>;
var cx: f32;
var full: f32;
var param_6: vec2<f32>;
var param_7: vec2<f32>;
var param_8: vec2<f32>;
var param_9: vec2<f32>;
var param_10: vec2<f32>;
var sm: f32;
var p_2: f32;
var e: f32;
var env: f32;
var beat: f32;
var s: f32;
var q: vec2<f32>;
var d_1: f32;
var param_11: vec2<f32>;
var m_1: f32;
var col: vec4<f32>;
var light: f32;
let _e66 = (*uv_2);
param_4 = _e66;
let _e67 = getFromColor((&param_4));
a = _e67;
let _e68 = (*uv_2);
param_5 = _e68;
let _e69 = getToColor((&param_5));
b_1 = _e69;
let _e71 = (nsh.size.x / nsh.size.y);
asp = vec2<f32>(_e71, 1f);
let _e74 = uniforms.center;
let _e75 = asp;
c = (_e74 * _e75);
let _e79 = uniforms.center[0u];
let _e82 = (nsh.size.x / nsh.size.y);
cx = (clamp(_e79, 0f, 1f) * _e82);
let _e84 = c;
param_6 = (vec2<f32>(0f, 0f) - _e84);
let _e86 = heartScale((&param_6));
let _e88 = (nsh.size.x / nsh.size.y);
let _e90 = c;
param_7 = (vec2<f32>(_e88, 0f) - _e90);
let _e92 = heartScale((&param_7));
let _e94 = c;
param_8 = (vec2<f32>(0f, 1f) - _e94);
let _e96 = heartScale((&param_8));
let _e98 = (nsh.size.x / nsh.size.y);
let _e100 = c;
param_9 = (vec2<f32>(_e98, 1f) - _e100);
let _e102 = heartScale((&param_9));
let _e105 = cx;
let _e107 = c;
param_10 = (vec2<f32>(_e105, 1f) - _e107);
let _e109 = heartScale((&param_10));
full = max(max(max(_e86, _e92), max(_e96, _e102)), _e109);
let _e112 = uniforms.smoothness;
sm = max(_e112, 0.001f);
let _e114 = sm;
let _e116 = full;
full = (_e116 + (4f * _e114));
let _e119 = nsh.progress;
p_2 = _e119;
let _e120 = p_2;
let _e121 = p_2;
let _e123 = p_2;
e = ((_e120 * _e121) * (2f - _e123));
let _e126 = p_2;
env = max(sin((3.1415927f * _e126)), 0f);
let _e130 = p_2;
let _e133 = env;
let _e135 = env;
beat = ((sin((12.566371f * _e130)) * _e133) * _e135);
let _e137 = full;
let _e138 = e;
let _e140 = uniforms.pulse;
let _e142 = beat;
s = (_e137 * clamp((_e138 + ((0.09f * _e140) * _e142)), 0f, 1f));
let _e147 = s;
if (_e147 <= 0f) {
let _e149 = a;
return _e149;
}
let _e150 = (*uv_2);
let _e151 = asp;
let _e153 = c;
q = ((_e150 * _e151) - _e153);
let _e155 = s;
let _e156 = q;
let _e157 = s;
param_11 = ((_e156 / vec2(_e157)) + vec2<f32>(0f, 0.55f));
let _e161 = sdHeart((&param_11));
d_1 = (_e155 * _e161);
let _e163 = sm;
let _e164 = d_1;
m_1 = smoothstep(0f, _e163, -(_e164));
let _e167 = a;
let _e168 = b_1;
let _e169 = m_1;
col = mix(_e167, _e168, vec4(_e169));
let _e172 = d_1;
let _e175 = sm;
let _e179 = m_1;
let _e183 = uniforms.glow;
let _e185 = env;
light = (((exp((-(max(_e172, 0f)) / (0.008f + _e175))) * (1f - _e179)) * _e183) * min(1f, (4f * _e185)));
let _e189 = col;
let _e191 = uniforms.glowColor;
let _e192 = light;
let _e193 = (_e191 * _e192);
return (_e189 + vec4<f32>(_e193.x, _e193.y, _e193.z, 0f));
}
`,
  },
  Honeycomb: {
    author: "gre",
    licence: "MIT",
    params: {
      size: { kind: "number", value: 6, min: 2, max: 30 },
      center: { kind: "vector", value: [0.5, 0.5] },
    },
    source: `// Honeycomb — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Honeycomb.glsl
// Author: gre
// License: MIT
// Description: The image splits into hexagons that spin and shrink away in a wave from the center, uncovering the incoming image
struct Uniforms {
size: f32,
center: vec2<f32>,
}
fn hexDist(p: ptr<function, vec2<f32>>) -> f32 {
let _e34 = (*p);
(*p) = abs(_e34);
let _e37 = (*p)[0u];
let _e38 = (*p);
return max(_e37, dot(_e38, vec2<f32>(0.5f, 0.8660254f)));
}
fn rotation(a: ptr<function, f32>) -> mat2x2<f32> {
let _e34 = (*a);
let _e36 = (*a);
let _e38 = (*a);
let _e41 = (*a);
return mat2x2<f32>(vec2<f32>(cos(_e34), sin(_e36)), vec2<f32>(-(sin(_e38)), cos(_e41)));
}
fn hexMask(local: ptr<function, vec2<f32>>, s: ptr<function, f32>, a_1: ptr<function, f32>, e: ptr<function, f32>) -> f32 {
var r: f32;
var param: f32;
var param_1: vec2<f32>;
let _e40 = (*e);
let _e42 = (*s);
r = ((0.52f + _e40) * _e42);
let _e44 = r;
let _e45 = (*e);
let _e47 = r;
let _e48 = (*a_1);
param = -(_e48);
let _e50 = rotation((&param));
let _e51 = (*local);
param_1 = (_e50 * _e51);
let _e53 = hexDist((&param_1));
return (1f - smoothstep((_e44 - _e45), _e47, _e53));
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e35 = (*uv)[0u];
let _e37 = (*uv)[1u];
let _e40 = gl_to(vec2<f32>(_e35, (1f - _e37)));
return _e40;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e35 = (*uv_1)[0u];
let _e37 = (*uv_1)[1u];
let _e40 = gl_from(vec2<f32>(_e35, (1f - _e37)));
return _e40;
}
fn hexUv(uv_2: ptr<function, vec2<f32>>, local_1: ptr<function, vec2<f32>>, cellToUv: ptr<function, vec2<f32>>, s_1: ptr<function, f32>, a_2: ptr<function, f32>) -> vec2<f32> {
var param_2: f32;
let _e39 = (*uv_2);
let _e40 = (*cellToUv);
let _e41 = (*a_2);
param_2 = -(_e41);
let _e43 = rotation((&param_2));
let _e44 = (*local_1);
let _e46 = (*s_1);
let _e50 = (*local_1);
return (_e39 + (_e40 * (((_e43 * _e44) / vec2(max(_e46, 0.001f))) - _e50)));
}
fn transition(uv_3: ptr<function, vec2<f32>>) -> vec4<f32> {
var toCells: vec2<f32>;
var p_1: vec2<f32>;
var a_3: vec2<f32>;
var b: vec2<f32>;
var cell: vec2<f32>;
var local_2: vec2<f32>;
var d: f32;
var t: f32;
var s_2: f32;
var turn: f32;
var fromTile: vec4<f32>;
var param_3: vec2<f32>;
var param_4: vec2<f32>;
var param_5: vec2<f32>;
var param_6: f32;
var param_7: f32;
var param_8: vec2<f32>;
var below: vec4<f32>;
var param_9: vec2<f32>;
var param_10: vec2<f32>;
var param_11: f32;
var param_12: f32;
var param_13: f32;
var param_14: vec2<f32>;
var param_15: f32;
var param_16: f32;
var param_17: f32;
let _e62 = (nsh.size.x / nsh.size.y);
let _e65 = uniforms.size;
let _e68 = (nsh.size.x / nsh.size.y);
toCells = ((vec2<f32>(_e62, 1f) * _e65) / vec2(min(_e68, 1f)));
let _e72 = (*uv_3);
let _e74 = uniforms.center;
let _e76 = toCells;
p_1 = ((_e72 - _e74) * _e76);
let _e78 = p_1;
a_3 = ((floor((_e78 / vec2<f32>(1f, 1.7320508f))) + vec2(0.5f)) * vec2<f32>(1f, 1.7320508f));
let _e84 = p_1;
b = ((floor(((_e84 - vec2<f32>(0.5f, 0.8660254f)) / vec2<f32>(1f, 1.7320508f))) + vec2(1f)) * vec2<f32>(1f, 1.7320508f));
let _e91 = p_1;
let _e92 = a_3;
let _e94 = p_1;
let _e95 = a_3;
let _e98 = p_1;
let _e99 = b;
let _e101 = p_1;
let _e102 = b;
let _e106 = a_3;
let _e107 = b;
cell = select(_e107, _e106, vec2((dot((_e91 - _e92), (_e94 - _e95)) < dot((_e98 - _e99), (_e101 - _e102)))));
let _e110 = p_1;
let _e111 = cell;
local_2 = (_e110 - _e111);
let _e113 = cell;
let _e114 = toCells;
let _e117 = (nsh.size.x / nsh.size.y);
let _e122 = uniforms.center;
let _e124 = uniforms.center;
let _e129 = (nsh.size.x / nsh.size.y);
d = min((length(((_e113 / _e114) * vec2<f32>(_e117, 1f))) / length((max(_e122, (vec2(1f) - _e124)) * vec2<f32>(_e129, 1f)))), 1f);
let _e136 = nsh.progress;
let _e137 = d;
t = clamp(((_e136 - (0.6f * _e137)) / 0.4f), 0f, 1f);
let _e142 = t;
s_2 = (1f - smoothstep(0.1f, 1f, _e142));
let _e145 = t;
let _e147 = t;
turn = ((1.8f * _e145) * (2f - _e147));
let _e150 = toCells;
let _e153 = (*uv_3);
param_3 = _e153;
let _e154 = local_2;
param_4 = _e154;
param_5 = (vec2(1f) / _e150);
let _e155 = s_2;
param_6 = _e155;
let _e156 = turn;
param_7 = _e156;
let _e157 = hexUv((&param_3), (&param_4), (&param_5), (&param_6), (&param_7));
param_8 = _e157;
let _e158 = getFromColor((&param_8));
fromTile = _e158;
let _e159 = t;
let _e162 = fromTile;
let _e164 = (_e162.xyz * (1f - (0.3f * _e159)));
fromTile[0u] = _e164.x;
fromTile[1u] = _e164.y;
fromTile[2u] = _e164.z;
let _e171 = (*uv_3);
param_9 = _e171;
let _e172 = getToColor((&param_9));
below = _e172;
let _e173 = local_2;
let _e174 = s_2;
param_10 = (_e173 - (vec2<f32>(0.06f, -0.08f) * _e174));
let _e177 = s_2;
param_11 = _e177;
let _e178 = turn;
param_12 = _e178;
param_13 = 0.2f;
let _e179 = hexMask((&param_10), (&param_11), (&param_12), (&param_13));
let _e182 = below;
let _e184 = (_e182.xyz * (1f - (0.5f * _e179)));
below[0u] = _e184.x;
below[1u] = _e184.y;
below[2u] = _e184.z;
let _e191 = below;
let _e192 = fromTile;
let _e193 = local_2;
param_14 = _e193;
let _e194 = s_2;
param_15 = _e194;
let _e195 = turn;
param_16 = _e195;
param_17 = 0.03f;
let _e196 = hexMask((&param_14), (&param_15), (&param_16), (&param_17));
return mix(_e191, _e192, vec4(_e196));
}
`,
  },
  InkBleed: {
    author: "gre",
    licence: "MIT",
    params: {
      drops: { kind: "number", value: 4, min: 1, max: 8 },
      tendrils: { kind: "number", value: 0.7, min: 0, max: 1 },
      rim: { kind: "number", value: 0.5, min: 0, max: 1 },
      seed: { kind: "number", value: 3 },
    },
    source: `// InkBleed — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/InkBleed.glsl
// Author: gre
// License: MIT
// Description: The incoming image spreads over the outgoing one like drops of ink in water, blooming from a few points with curling, wispy edges and a darker rim, until it fills the frame
struct Uniforms {
drops: f32,
tendrils: f32,
rim: f32,
seed: f32,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e71 = (*uv)[0u];
let _e73 = (*uv)[1u];
let _e76 = gl_from(vec2<f32>(_e71, (1f - _e73)));
return _e76;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e71 = (*uv_1)[0u];
let _e73 = (*uv_1)[1u];
let _e76 = gl_to(vec2<f32>(_e71, (1f - _e73)));
return _e76;
}
fn fold(p: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e70 = (*p);
let _e71 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e70 - (floor((_e70 / _e71)) * _e71)))));
}
fn hash(p_1: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e71 = (*p_1);
p3_ = fract((_e71.xyx * 0.1031f));
let _e75 = p3_;
let _e76 = p3_;
let _e81 = p3_;
p3_ = (_e81 + vec3(dot(_e75, (_e76.yzx + vec3(33.33f)))));
let _e85 = p3_[0u];
let _e87 = p3_[1u];
let _e90 = p3_[2u];
return fract(((_e85 + _e87) * _e90));
}
fn vnoise(p_2: ptr<function, vec2<f32>>) -> f32 {
var i: vec2<f32>;
var f: vec2<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
let _e76 = (*p_2);
i = floor(_e76);
let _e78 = (*p_2);
f = fract(_e78);
let _e80 = f;
let _e81 = f;
let _e83 = f;
f = ((_e80 * _e81) * (vec2(3f) - (_e83 * 2f)));
let _e88 = i;
param = _e88;
let _e89 = hash((&param));
let _e90 = i;
param_1 = (_e90 + vec2<f32>(1f, 0f));
let _e92 = hash((&param_1));
let _e94 = f[0u];
let _e96 = i;
param_2 = (_e96 + vec2<f32>(0f, 1f));
let _e98 = hash((&param_2));
let _e99 = i;
param_3 = (_e99 + vec2<f32>(1f, 1f));
let _e101 = hash((&param_3));
let _e103 = f[0u];
let _e106 = f[1u];
return mix(mix(_e89, _e92, _e94), mix(_e98, _e101, _e103), _e106);
}
fn fbm(p_3: ptr<function, vec2<f32>>) -> f32 {
var v: f32;
var a: f32;
var i_1: i32;
var param_4: vec2<f32>;
v = 0f;
a = 0.5f;
i_1 = 0i;
loop {
let _e74 = i_1;
if (_e74 < 4i) {
let _e76 = a;
let _e77 = (*p_3);
param_4 = _e77;
let _e78 = vnoise((&param_4));
let _e80 = v;
v = (_e80 + (_e76 * _e78));
let _e82 = (*p_3);
(*p_3) = ((mat2x2<f32>(vec2<f32>(1.6f, 1.2f), vec2<f32>(-1.2f, 1.6f)) * _e82) + vec2(7.3f));
let _e86 = a;
a = (_e86 * 0.5f);
continue;
} else {
break;
}
continuing {
let _e88 = i_1;
i_1 = (_e88 + 1i);
}
}
let _e90 = v;
return (_e90 / 0.9375f);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var p_4: f32;
var q: vec2<f32>;
var o: vec2<f32>;
var sq: vec2<f32>;
var w1_: vec2<f32>;
var param_5: vec2<f32>;
var param_6: vec2<f32>;
var w2_: vec2<f32>;
var param_7: vec2<f32>;
var param_8: vec2<f32>;
var swirl: f32;
var param_9: vec2<f32>;
var flow: vec2<f32>;
var amp: f32;
var n: f32;
var rimW: f32;
var feather: f32;
var margin: f32;
var f_1: f32;
var fs: f32;
var i_2: i32;
var fi: f32;
var hs: vec2<f32>;
var c: vec2<f32>;
var param_10: vec2<f32>;
var param_11: vec2<f32>;
var start: f32;
var s: f32;
var m: vec2<f32>;
var far: f32;
var s3_: f32;
var r: f32;
var reach: f32;
var g: f32;
var aa: f32;
var inside: f32;
var wisp: f32;
var param_12: vec2<f32>;
var soft: f32;
var haze: f32;
var cover: f32;
var edge: f32;
var to: vec4<f32>;
var param_13: vec2<f32>;
var param_14: vec2<f32>;
var param_15: vec2<f32>;
let _e117 = nsh.progress;
p_4 = _e117;
let _e119 = (*uv_2)[0u];
let _e121 = (nsh.size.x / nsh.size.y);
let _e124 = (*uv_2)[1u];
q = vec2<f32>((_e119 * _e121), _e124);
let _e127 = uniforms.seed;
let _e130 = uniforms.seed;
o = vec2<f32>((_e127 * 3.1f), (_e130 * 1.7f));
let _e133 = q;
let _e135 = o;
sq = ((_e133 * 2.2f) + _e135);
let _e137 = sq;
let _e138 = p_4;
param_5 = (_e137 + vec2<f32>(0f, (0.6f * _e138)));
let _e142 = fbm((&param_5));
let _e143 = sq;
let _e145 = p_4;
param_6 = ((_e143 + vec2<f32>(5.2f, 1.3f)) - vec2<f32>((0.5f * _e145), 0f));
let _e149 = fbm((&param_6));
w1_ = vec2<f32>(_e142, _e149);
let _e151 = sq;
let _e152 = w1_;
param_7 = ((_e151 + (_e152 * 3f)) + vec2<f32>(1.7f, 9.2f));
let _e156 = fbm((&param_7));
let _e157 = sq;
let _e158 = w1_;
param_8 = ((_e157 + (_e158 * 3f)) + vec2<f32>(8.3f, 2.8f));
let _e162 = fbm((&param_8));
w2_ = vec2<f32>(_e156, _e162);
let _e164 = sq;
let _e166 = w2_;
param_9 = ((_e164 * 0.8f) + (_e166 * 2.5f));
let _e169 = fbm((&param_9));
swirl = (_e169 - 0.5f);
let _e171 = w2_;
flow = (_e171 - vec2(0.5f));
let _e175 = uniforms.tendrils;
amp = (0.05f + (0.35f * _e175));
let _e179 = uniforms.drops;
n = clamp(floor((_e179 + 0.5f)), 1f, 8f);
rimW = 0.1f;
feather = 0.05f;
let _e183 = amp;
let _e185 = rimW;
margin = (((1.2f * _e183) + _e185) + 0.08f);
f_1 = -1000f;
fs = -1000f;
i_2 = 0i;
loop {
let _e188 = i_2;
if (_e188 < 8i) {
let _e190 = i_2;
fi = f32(_e190);
let _e192 = fi;
let _e193 = n;
if (_e192 < _e193) {
let _e195 = fi;
let _e198 = uniforms.seed;
let _e200 = fi;
let _e203 = uniforms.seed;
hs = vec2<f32>(((_e195 * 7.13f) + _e198), ((_e200 * 3.71f) - _e203));
let _e206 = hs;
param_10 = _e206;
let _e207 = hash((&param_10));
let _e210 = (nsh.size.x / nsh.size.y);
let _e212 = hs;
param_11 = (_e212 + vec2(19.7f));
let _e215 = hash((&param_11));
c = vec2<f32>((mix(0.15f, 0.85f, _e207) * _e210), mix(0.15f, 0.85f, _e215));
let _e218 = fi;
let _e220 = n;
start = ((0.2f * _e218) / _e220);
let _e222 = p_4;
let _e223 = start;
let _e225 = start;
s = clamp(((_e222 - _e223) / (1f - _e225)), 0f, 1f);
let _e229 = c;
let _e231 = (nsh.size.x / nsh.size.y);
let _e233 = c;
m = max(_e229, (vec2<f32>(_e231, 1f) - _e233));
let _e236 = m;
let _e238 = margin;
far = (length(_e236) + _e238);
let _e240 = s;
let _e241 = s;
let _e243 = s;
s3_ = ((_e240 * _e241) * _e243);
let _e245 = far;
let _e247 = s;
let _e249 = s3_;
let _e251 = s3_;
r = ((((_e245 + 0.02f) * _e247) * (0.35f + ((0.65f * _e249) * _e251))) - 0.02f);
let _e256 = amp;
let _e257 = r;
reach = (_e256 * min(1f, (max(_e257, 0f) * 5f)));
let _e262 = r;
let _e263 = q;
let _e264 = c;
let _e266 = reach;
let _e268 = flow;
let _e273 = reach;
let _e275 = swirl;
g = ((_e262 - length(((_e263 - _e264) + (_e268 * (1.3f * _e266))))) + ((_e273 * 0.9f) * _e275));
let _e278 = f_1;
let _e279 = g;
f_1 = max(_e278, _e279);
let _e281 = fs;
let _e282 = g;
let _e283 = s;
fs = max(_e281, (_e282 - (0.15f * (1f - min(1f, (_e283 * 12f))))));
}
continue;
} else {
break;
}
continuing {
let _e290 = i_2;
i_2 = (_e290 + 1i);
}
}
aa = 0.003f;
let _e292 = aa;
let _e294 = aa;
let _e295 = f_1;
inside = smoothstep(-(_e292), _e294, _e295);
let _e297 = sq;
let _e299 = w2_;
param_12 = ((_e297 * 2f) + (_e299 * 5f));
let _e302 = fbm((&param_12));
wisp = (1f - smoothstep(0f, 0.08f, abs((_e302 - 0.5f))));
let _e307 = feather;
let _e309 = fs;
let _e311 = wisp;
soft = (smoothstep(-(_e307), 0f, _e309) * (0.35f + (0.4f * _e311)));
let _e315 = wisp;
let _e317 = fs;
haze = ((0.35f * _e315) * (1f - smoothstep(0f, 0.1f, -(_e317))));
let _e322 = inside;
let _e323 = soft;
let _e324 = haze;
cover = max(_e322, max(_e323, _e324));
let _e327 = rimW;
let _e328 = f_1;
edge = (1f - smoothstep(0f, _e327, _e328));
let _e331 = (*uv_2);
let _e332 = edge;
let _e334 = flow;
let _e337 = (nsh.size.x / nsh.size.y);
param_13 = (_e331 - ((_e334 * (0.015f * _e332)) / vec2<f32>(_e337, 1f)));
let _e341 = fold((&param_13));
param_14 = _e341;
let _e342 = getToColor((&param_14));
to = _e342;
let _e343 = to;
let _e345 = to;
let _e347 = to;
let _e352 = uniforms.rim;
let _e353 = edge;
let _e356 = mix(_e343.xyz, ((_e345.xyz * _e347.xyz) * 0.7f), vec3((_e352 * _e353)));
to[0u] = _e356.x;
to[1u] = _e356.y;
to[2u] = _e356.z;
let _e363 = (*uv_2);
param_15 = _e363;
let _e364 = getFromColor((&param_15));
let _e365 = to;
let _e366 = cover;
return mix(_e364, _e365, vec4(_e366));
}
`,
  },
  InsideCube: {
    author: "gre",
    licence: "MIT",
    params: {
      direction: { kind: "vector", value: [1, 0] },
      fov: { kind: "number", value: 90, min: 60, max: 120 },
      shading: { kind: "number", value: 0.6, min: 0, max: 1 },
      background: { kind: "color", value: [0.09, 0.09, 0.1, 1] },
    },
    source: `// InsideCube — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/InsideCube.glsl
// Author: gre
// License: MIT
// Description: The camera stands inside a cube: the outgoing image covers the wall in front of it and the view turns toward the next inner wall, so the outgoing image swings away in perspective as the incoming one turns into view, the walls darkening into the shaded inner corner between them
struct Uniforms {
direction: vec2<f32>,
fov: f32,
shading: f32,
background: vec4<f32>,
}
fn premultiply(c: ptr<function, vec4<f32>>) -> vec4<f32> {
let _e36 = (*c);
let _e39 = (*c)[3u];
let _e40 = (_e36.xyz * _e39);
let _e42 = (*c)[3u];
return vec4<f32>(_e40.x, _e40.y, _e40.z, _e42);
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e37 = (*uv)[0u];
let _e39 = (*uv)[1u];
let _e42 = gl_from(vec2<f32>(_e37, (1f - _e39)));
return _e42;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e37 = (*uv_1)[0u];
let _e39 = (*uv_1)[1u];
let _e42 = gl_to(vec2<f32>(_e37, (1f - _e39)));
return _e42;
}
fn wallColor(l: ptr<function, vec2<f32>>, incoming: ptr<function, bool>, vertical: ptr<function, bool>, s: ptr<function, f32>) -> vec4<f32> {
var h: vec2<f32>;
var p: vec2<f32>;
var local: vec2<f32>;
var st: vec2<f32>;
var local_1: vec4<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
var param_2: vec4<f32>;
let _e48 = (*l)[0u];
let _e49 = (*s);
let _e52 = (*l)[1u];
h = vec2<f32>((_e48 * _e49), _e52);
let _e54 = (*vertical);
if _e54 {
let _e55 = h;
local = _e55.yx;
} else {
let _e57 = h;
local = _e57;
}
let _e58 = local;
p = _e58;
let _e59 = p;
let _e61 = (nsh.size.x / nsh.size.y);
st = clamp(((_e59 / vec2<f32>(_e61, 1f)) + vec2(0.5f)), vec2(0f), vec2(1f));
let _e69 = (*incoming);
if _e69 {
let _e70 = st;
param = _e70;
let _e71 = getToColor((&param));
local_1 = _e71;
} else {
let _e72 = st;
param_1 = _e72;
let _e73 = getFromColor((&param_1));
local_1 = _e73;
}
let _e74 = local_1;
param_2 = _e74;
let _e75 = premultiply((&param_2));
return _e75;
}
fn cornerShadow(dist: ptr<function, f32>, size: ptr<function, f32>) -> f32 {
var k: f32;
let _e38 = (*size);
let _e39 = (*dist);
k = (1f - smoothstep(0f, _e38, _e39));
let _e42 = k;
let _e43 = k;
return (_e42 * _e43);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var vertical_1: bool;
var s_1: f32;
var local_2: f32;
var p_1: vec2<f32>;
var q: vec2<f32>;
var local_3: vec2<f32>;
var A: f32;
var local_4: f32;
var B: f32;
var local_5: f32;
var F: f32;
var e: f32;
var th: f32;
var c_1: f32;
var sn: f32;
var amount: f32;
var aa: f32;
var shadow: f32;
var cam: vec2<f32>;
var d: vec2<f32>;
var P: vec2<f32>;
var sc: f32;
var tf: f32;
var local_6: f32;
var af: f32;
var lf: vec2<f32>;
var ti: f32;
var local_7: f32;
var ai: f32;
var li: vec2<f32>;
var size_1: f32;
var edgeF: f32;
var param_3: f32;
var param_4: f32;
var param_5: f32;
var param_6: f32;
var edgeI: f32;
var param_7: f32;
var param_8: f32;
var param_9: f32;
var param_10: f32;
var shadeF: f32;
var shadeI: f32;
var wF: f32;
var covF: f32;
var covI: f32;
var colF: vec4<f32>;
var local_8: vec4<f32>;
var param_11: vec2<f32>;
var param_12: bool;
var param_13: bool;
var param_14: f32;
var colI: vec4<f32>;
var local_9: vec4<f32>;
var param_15: vec2<f32>;
var param_16: bool;
var param_17: bool;
var param_18: f32;
var bg: vec4<f32>;
var param_19: vec4<f32>;
var cov: f32;
var tb: f32;
var fl: vec2<f32>;
var edgeB: f32;
var param_20: f32;
var param_21: f32;
var param_22: f32;
var param_23: f32;
var col: vec4<f32>;
var local_10: vec4<f32>;
let _e108 = uniforms.direction[1u];
let _e112 = uniforms.direction[0u];
vertical_1 = (abs(_e108) > abs(_e112));
let _e115 = vertical_1;
if _e115 {
let _e118 = uniforms.direction[1u];
local_2 = _e118;
} else {
let _e121 = uniforms.direction[0u];
local_2 = _e121;
}
let _e122 = local_2;
s_1 = select(1f, -1f, (_e122 < 0f));
let _e125 = (*uv_2);
let _e129 = (nsh.size.x / nsh.size.y);
p_1 = ((_e125 - vec2(0.5f)) * vec2<f32>(_e129, 1f));
let _e132 = vertical_1;
if _e132 {
let _e133 = p_1;
local_3 = _e133.yx;
} else {
let _e135 = p_1;
local_3 = _e135;
}
let _e136 = local_3;
q = _e136;
let _e137 = s_1;
let _e139 = q[0u];
q[0u] = (_e139 * _e137);
let _e142 = vertical_1;
if _e142 {
local_4 = 0.5f;
} else {
let _e144 = (nsh.size.x / nsh.size.y);
local_4 = (0.5f * _e144);
}
let _e146 = local_4;
A = _e146;
let _e147 = vertical_1;
if _e147 {
let _e149 = (nsh.size.x / nsh.size.y);
local_5 = (0.5f * _e149);
} else {
local_5 = 0.5f;
}
let _e151 = local_5;
B = _e151;
let _e152 = A;
let _e154 = uniforms.fov;
F = (_e152 / tan((radians(clamp(_e154, 55f, 170f)) * 0.5f)));
let _e161 = nsh.progress;
e = smoothstep(0f, 1f, _e161);
let _e163 = e;
th = (1.5707964f * _e163);
let _e165 = th;
c_1 = cos(_e165);
let _e167 = th;
sn = sin(_e167);
let _e169 = e;
amount = max(sin((3.1415927f * _e169)), 0f);
let _e173 = amount;
aa = ((0.002f * min(1f, (40f * _e173))) + 0.000001f);
let _e179 = uniforms.shading;
let _e180 = amount;
shadow = (_e179 * min(1f, (4f * _e180)));
let _e184 = A;
let _e185 = F;
let _e187 = e;
cam = (vec2<f32>(1f, -1f) * ((_e184 - _e185) * _e187));
let _e191 = q[0u];
let _e192 = c_1;
let _e194 = F;
let _e195 = sn;
let _e198 = F;
let _e199 = c_1;
let _e202 = q[0u];
let _e203 = sn;
d = vec2<f32>(((_e191 * _e192) + (_e194 * _e195)), ((_e198 * _e199) - (_e202 * _e203)));
let _e207 = A;
let _e208 = F;
let _e210 = cam;
P = (vec2<f32>(_e207, _e208) - _e210);
let _e212 = F;
let _e214 = P[0u];
let _e215 = c_1;
let _e218 = P[1u];
let _e219 = sn;
let _e224 = P[0u];
let _e225 = sn;
let _e228 = P[1u];
let _e229 = c_1;
sc = ((_e212 * ((_e214 * _e215) - (_e218 * _e219))) / max(((_e224 * _e225) + (_e228 * _e229)), 0.000001f));
let _e235 = d[1u];
if (_e235 > 0.000001f) {
let _e237 = F;
let _e239 = cam[1u];
let _e242 = d[1u];
local_6 = ((_e237 - _e239) / _e242);
} else {
local_6 = 1000000f;
}
let _e244 = local_6;
tf = _e244;
let _e246 = cam[0u];
let _e247 = tf;
let _e249 = d[0u];
af = (_e246 + (_e247 * _e249));
let _e252 = af;
let _e254 = q[1u];
let _e255 = tf;
lf = vec2<f32>(_e252, (_e254 * _e255));
let _e259 = d[0u];
if (_e259 > 0.000001f) {
let _e261 = A;
let _e263 = cam[0u];
let _e266 = d[0u];
local_7 = ((_e261 - _e263) / _e266);
} else {
local_7 = 1000000f;
}
let _e268 = local_7;
ti = _e268;
let _e269 = F;
let _e270 = A;
let _e273 = cam[1u];
let _e274 = ti;
let _e276 = d[1u];
ai = ((_e269 - _e270) - (_e273 + (_e274 * _e276)));
let _e280 = ai;
let _e282 = q[1u];
let _e283 = ti;
li = vec2<f32>(_e280, (_e282 * _e283));
let _e286 = A;
let _e287 = B;
size_1 = (0.8f * min(_e286, _e287));
let _e290 = A;
let _e291 = af;
param_3 = (_e290 - _e291);
let _e293 = size_1;
param_4 = _e293;
let _e294 = cornerShadow((&param_3), (&param_4));
let _e295 = B;
let _e297 = lf[1u];
param_5 = (_e295 - abs(_e297));
let _e300 = size_1;
param_6 = _e300;
let _e301 = cornerShadow((&param_5), (&param_6));
edgeF = (_e294 + (0.5f * _e301));
let _e304 = ai;
let _e305 = A;
param_7 = (_e304 + _e305);
let _e307 = size_1;
param_8 = _e307;
let _e308 = cornerShadow((&param_7), (&param_8));
let _e309 = B;
let _e311 = li[1u];
param_9 = (_e309 - abs(_e311));
let _e314 = size_1;
param_10 = _e314;
let _e315 = cornerShadow((&param_9), (&param_10));
edgeI = (_e308 + (0.5f * _e315));
let _e319 = uniforms.shading;
let _e321 = c_1;
let _e325 = shadow;
let _e327 = edgeF;
shadeF = ((1f - ((_e319 * 0.8f) * (1f - _e321))) * (1f - ((0.7f * _e325) * min(_e327, 1f))));
let _e333 = uniforms.shading;
let _e335 = sn;
let _e339 = shadow;
let _e341 = edgeI;
shadeI = ((1f - ((_e333 * 0.8f) * (1f - _e335))) * (1f - ((0.7f * _e339) * min(_e341, 1f))));
let _e346 = sc;
let _e348 = q[0u];
let _e350 = aa;
wF = clamp((0.5f + ((_e346 - _e348) / _e350)), 0f, 1f);
let _e354 = wF;
let _e355 = B;
let _e356 = tf;
let _e359 = q[1u];
let _e362 = aa;
let _e367 = af;
let _e368 = A;
let _e371 = d[1u];
let _e373 = tf;
let _e374 = F;
let _e376 = aa;
covF = ((_e354 * clamp((0.5f + (((_e355 / _e356) - abs(_e359)) / _e362)), 0f, 1f)) * clamp((0.5f + (((_e367 + _e368) * _e371) / ((_e373 * _e374) * _e376))), 0f, 1f));
let _e382 = wF;
let _e384 = B;
let _e385 = ti;
let _e388 = q[1u];
let _e391 = aa;
let _e396 = A;
let _e397 = ai;
let _e400 = d[0u];
let _e402 = ti;
let _e403 = F;
let _e405 = aa;
covI = (((1f - _e382) * clamp((0.5f + (((_e384 / _e385) - abs(_e388)) / _e391)), 0f, 1f)) * clamp((0.5f + (((_e396 - _e397) * _e400) / ((_e402 * _e403) * _e405))), 0f, 1f));
let _e411 = covF;
if (_e411 > 0f) {
let _e413 = lf;
param_11 = _e413;
param_12 = false;
let _e414 = vertical_1;
param_13 = _e414;
let _e415 = s_1;
param_14 = _e415;
let _e416 = wallColor((&param_11), (&param_12), (&param_13), (&param_14));
local_8 = _e416;
} else {
local_8 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e417 = local_8;
colF = _e417;
let _e418 = covI;
if (_e418 > 0f) {
let _e420 = li;
param_15 = _e420;
param_16 = true;
let _e421 = vertical_1;
param_17 = _e421;
let _e422 = s_1;
param_18 = _e422;
let _e423 = wallColor((&param_15), (&param_16), (&param_17), (&param_18));
local_9 = _e423;
} else {
local_9 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e424 = local_9;
colI = _e424;
let _e425 = shadeF;
let _e426 = colF;
let _e428 = (_e426.xyz * _e425);
colF[0u] = _e428.x;
colF[1u] = _e428.y;
colF[2u] = _e428.z;
let _e435 = shadeI;
let _e436 = colI;
let _e438 = (_e436.xyz * _e435);
colI[0u] = _e438.x;
colI[1u] = _e438.y;
colI[2u] = _e438.z;
let _e446 = uniforms.background;
param_19 = _e446;
let _e447 = premultiply((&param_19));
bg = _e447;
let _e448 = covF;
let _e449 = covI;
cov = (_e448 + _e449);
let _e451 = cov;
if (_e451 < 1f) {
let _e453 = B;
let _e455 = q[1u];
let _e459 = tf;
let _e460 = ti;
tb = min((_e453 / max(abs(_e455), 0.000001f)), min(_e459, _e460));
let _e463 = cam;
let _e464 = tb;
let _e465 = d;
fl = (_e463 + (_e465 * _e464));
let _e468 = F;
let _e470 = fl[1u];
param_20 = (_e468 - _e470);
let _e472 = size_1;
param_21 = _e472;
let _e473 = cornerShadow((&param_20), (&param_21));
let _e474 = A;
let _e476 = fl[0u];
param_22 = (_e474 - _e476);
let _e478 = size_1;
param_23 = _e478;
let _e479 = cornerShadow((&param_22), (&param_23));
edgeB = (_e473 + _e479);
let _e481 = shadow;
let _e483 = edgeB;
let _e487 = bg;
let _e489 = (_e487.xyz * (1f - ((0.5f * _e481) * min(_e483, 1f))));
bg[0u] = _e489.x;
bg[1u] = _e489.y;
bg[2u] = _e489.z;
}
let _e496 = colF;
let _e497 = covF;
let _e499 = colI;
let _e500 = covI;
let _e503 = bg;
let _e504 = cov;
col = (((_e496 * _e497) + (_e499 * _e500)) + (_e503 * (1f - _e504)));
let _e509 = col[3u];
if (_e509 > 0f) {
let _e511 = col;
let _e514 = col[3u];
let _e516 = (_e511.xyz / vec3(_e514));
let _e518 = col[3u];
local_10 = vec4<f32>(_e516.x, _e516.y, _e516.z, _e518);
} else {
local_10 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e523 = local_10;
return _e523;
}
`,
  },
  InvertedPageCurl: {
    author: "Hewlett-Packard",
    licence: "BSD-3-Clause",
    params: {},
    source: `// InvertedPageCurl — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/InvertedPageCurl.glsl
// Author: Hewlett-Packard
// License: BSD 3 Clause
// Description: The outgoing image curls away like a page, revealing the incoming one
// http://rectalogic.github.io/webvfx/examples_2transition-shader-pagecurl_8html-example.html
/*
Copyright (c) 2010 Hewlett-Packard Development Company, L.P. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
     notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
     copyright notice, this list of conditions and the following disclaimer
     in the documentation and/or other materials provided with the
     distribution.
   * Neither the name of Hewlett-Packard nor the names of its
     contributors may be used to endorse or promote products derived from
     this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
*/
var<private> cylinderAngle: f32;
var<private> amount: f32;
var<private> cylinderCenter: f32;
fn distanceToEdge(point: ptr<function, vec3<f32>>) -> f32 {
var dx: f32;
var local: f32;
var dy: f32;
var local_1: f32;
var phi_222_: bool;
var phi_234_: bool;
var phi_235_: bool;
let _e52 = (*point)[0u];
if (_e52 > 0.5f) {
let _e55 = (*point)[0u];
local = (1f - _e55);
} else {
let _e58 = (*point)[0u];
local = _e58;
}
let _e59 = local;
dx = abs(_e59);
let _e62 = (*point)[1u];
if (_e62 > 0.5f) {
let _e65 = (*point)[1u];
local_1 = (1f - _e65);
} else {
let _e68 = (*point)[1u];
local_1 = _e68;
}
let _e69 = local_1;
dy = abs(_e69);
let _e72 = (*point)[0u];
if (_e72 < 0f) {
let _e75 = (*point)[0u];
dx = -(_e75);
}
let _e78 = (*point)[0u];
if (_e78 > 1f) {
let _e81 = (*point)[0u];
dx = (_e81 - 1f);
}
let _e84 = (*point)[1u];
if (_e84 < 0f) {
let _e87 = (*point)[1u];
dy = -(_e87);
}
let _e90 = (*point)[1u];
if (_e90 > 1f) {
let _e93 = (*point)[1u];
dy = (_e93 - 1f);
}
let _e96 = (*point)[0u];
let _e97 = (_e96 < 0f);
phi_222_ = _e97;
if !(_e97) {
let _e100 = (*point)[0u];
phi_222_ = (_e100 > 1f);
}
let _e103 = phi_222_;
phi_235_ = _e103;
if _e103 {
let _e105 = (*point)[1u];
let _e106 = (_e105 < 0f);
phi_234_ = _e106;
if !(_e106) {
let _e109 = (*point)[1u];
phi_234_ = (_e109 > 1f);
}
let _e112 = phi_234_;
phi_235_ = _e112;
}
let _e114 = phi_235_;
if _e114 {
let _e115 = dx;
let _e116 = dx;
let _e118 = dy;
let _e119 = dy;
return sqrt(((_e115 * _e116) + (_e118 * _e119)));
}
let _e123 = dx;
let _e124 = dy;
return min(_e123, _e124);
}
fn antiAlias(color1_: ptr<function, vec4<f32>>, color2_: ptr<function, vec4<f32>>, distanc: ptr<function, f32>) -> vec4<f32> {
var dd: f32;
let _e50 = (*distanc);
(*distanc) = (_e50 * 512f);
let _e52 = (*distanc);
if (_e52 < 0f) {
let _e54 = (*color2_);
return _e54;
}
let _e55 = (*distanc);
if (_e55 > 2f) {
let _e57 = (*color1_);
return _e57;
}
let _e58 = (*distanc);
dd = pow((1f - (_e58 / 2f)), 3f);
let _e62 = (*color2_);
let _e63 = (*color1_);
let _e65 = dd;
let _e67 = (*color1_);
return (((_e62 - _e63) * _e65) + _e67);
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e48 = (*uv)[0u];
let _e50 = (*uv)[1u];
let _e53 = gl_to(vec2<f32>(_e48, (1f - _e50)));
return _e53;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e48 = (*uv_1)[0u];
let _e50 = (*uv_1)[1u];
let _e53 = gl_from(vec2<f32>(_e48, (1f - _e50)));
return _e53;
}
fn backside(yc: ptr<function, f32>, point_1: ptr<function, vec3<f32>>) -> vec4<f32> {
var color: vec4<f32>;
var param: vec2<f32>;
var gray: f32;
let _e51 = (*point_1);
param = _e51.xy;
let _e53 = getFromColor((&param));
color = _e53;
let _e55 = color[0u];
let _e57 = color[2u];
let _e60 = color[1u];
gray = (((_e55 + _e57) + _e60) / 15f);
let _e63 = (*yc);
let _e72 = gray;
gray = (_e72 + (0.8f * ((pow(max(0f, (1f - abs((_e63 / 0.15915494f)))), 0.2f) / 2f) + 0.5f)));
let _e74 = gray;
let _e75 = vec3(_e74);
color[0u] = _e75.x;
color[1u] = _e75.y;
color[2u] = _e75.z;
let _e82 = color;
return _e82;
}
fn hitPoint_u0028_f1_u003b_f1_u003b_vf3_u003b_mf33_u003b(hitAngle: ptr<function, f32>, yc_1: ptr<function, f32>, point_2: ptr<function, vec3<f32>>, rrotation: ptr<function, mat3x3<f32>>) -> vec3<f32> {
var hitPoint: f32;
let _e51 = (*hitAngle);
hitPoint = (_e51 / 6.2831855f);
let _e53 = hitPoint;
(*point_2)[1u] = _e53;
let _e55 = (*rrotation);
let _e56 = (*point_2);
return (_e55 * _e56);
}
fn seeThrough(yc_2: ptr<function, f32>, p: ptr<function, vec2<f32>>, rotation: ptr<function, mat3x3<f32>>, rrotation_1: ptr<function, mat3x3<f32>>) -> vec4<f32> {
var hitAngle_1: f32;
var point_3: vec3<f32>;
var param_1: f32;
var param_2: f32;
var param_3: vec3<f32>;
var param_4: mat3x3<f32>;
var param_5: vec2<f32>;
var param_6: vec2<f32>;
var color_1: vec4<f32>;
var param_7: vec2<f32>;
var tcolor: vec4<f32>;
var param_8: vec3<f32>;
var param_9: vec4<f32>;
var param_10: vec4<f32>;
var param_11: f32;
var phi_293_: bool;
var phi_300_: bool;
var phi_307_: bool;
var phi_308_: bool;
let _e65 = (*yc_2);
let _e69 = cylinderAngle;
hitAngle_1 = (3.1415927f - (acos(clamp((_e65 / 0.15915494f), -1f, 1f)) - _e69));
let _e72 = (*rotation);
let _e73 = (*p);
let _e78 = hitAngle_1;
param_1 = _e78;
let _e79 = (*yc_2);
param_2 = _e79;
param_3 = (_e72 * vec3<f32>(_e73.x, _e73.y, 1f));
let _e80 = (*rrotation_1);
param_4 = _e80;
let _e81 = hitPoint_u0028_f1_u003b_f1_u003b_vf3_u003b_mf33_u003b((&param_1), (&param_2), (&param_3), (&param_4));
point_3 = _e81;
let _e82 = (*yc_2);
let _e83 = (_e82 <= 0f);
phi_308_ = _e83;
if _e83 {
let _e85 = point_3[0u];
let _e86 = (_e85 < 0f);
phi_293_ = _e86;
if !(_e86) {
let _e89 = point_3[1u];
phi_293_ = (_e89 < 0f);
}
let _e92 = phi_293_;
phi_300_ = _e92;
if !(_e92) {
let _e95 = point_3[0u];
phi_300_ = (_e95 > 1f);
}
let _e98 = phi_300_;
phi_307_ = _e98;
if !(_e98) {
let _e101 = point_3[1u];
phi_307_ = (_e101 > 1f);
}
let _e104 = phi_307_;
phi_308_ = _e104;
}
let _e106 = phi_308_;
if _e106 {
let _e107 = (*p);
param_5 = _e107;
let _e108 = getToColor((&param_5));
return _e108;
}
let _e109 = (*yc_2);
if (_e109 > 0f) {
let _e111 = (*p);
param_6 = _e111;
let _e112 = getFromColor((&param_6));
return _e112;
}
let _e113 = point_3;
param_7 = _e113.xy;
let _e115 = getFromColor((&param_7));
color_1 = _e115;
tcolor = vec4<f32>(0f, 0f, 0f, 0f);
let _e116 = point_3;
param_8 = _e116;
let _e117 = distanceToEdge((&param_8));
let _e118 = color_1;
param_9 = _e118;
let _e119 = tcolor;
param_10 = _e119;
param_11 = _e117;
let _e120 = antiAlias((&param_9), (&param_10), (&param_11));
return _e120;
}
fn seeThroughWithShadow(yc_3: ptr<function, f32>, p_1: ptr<function, vec2<f32>>, point_4: ptr<function, vec3<f32>>, rotation_1: ptr<function, mat3x3<f32>>, rrotation_2: ptr<function, mat3x3<f32>>) -> vec4<f32> {
var shadow: f32;
var param_12: vec3<f32>;
var shadowColor: vec4<f32>;
var param_13: f32;
var param_14: vec2<f32>;
var param_15: mat3x3<f32>;
var param_16: mat3x3<f32>;
let _e58 = (*point_4);
param_12 = _e58;
let _e59 = distanceToEdge((&param_12));
shadow = (_e59 * 30f);
let _e61 = shadow;
shadow = ((1f - _e61) / 3f);
let _e64 = shadow;
if (_e64 < 0f) {
shadow = 0f;
} else {
let _e66 = amount;
let _e67 = shadow;
shadow = (_e67 * _e66);
}
let _e69 = (*yc_3);
param_13 = _e69;
let _e70 = (*p_1);
param_14 = _e70;
let _e71 = (*rotation_1);
param_15 = _e71;
let _e72 = (*rrotation_2);
param_16 = _e72;
let _e73 = seeThrough((&param_13), (&param_14), (&param_15), (&param_16));
shadowColor = _e73;
let _e74 = shadow;
let _e76 = shadowColor[0u];
shadowColor[0u] = (_e76 - _e74);
let _e79 = shadow;
let _e81 = shadowColor[1u];
shadowColor[1u] = (_e81 - _e79);
let _e84 = shadow;
let _e86 = shadowColor[2u];
shadowColor[2u] = (_e86 - _e84);
let _e89 = shadowColor;
return _e89;
}
fn behindSurface(p_2: ptr<function, vec2<f32>>, yc_4: ptr<function, f32>, point_5: ptr<function, vec3<f32>>, rrotation_3: ptr<function, mat3x3<f32>>) -> vec4<f32> {
var safeAmount: f32;
var local_2: f32;
var shado: f32;
var hitAngle_2: f32;
var param_17: f32;
var param_18: f32;
var param_19: vec3<f32>;
var param_20: mat3x3<f32>;
var dx_1: f32;
var dy_1: f32;
var nyc: f32;
var to: vec4<f32>;
var param_21: vec2<f32>;
var phi_487_: bool;
var phi_493_: bool;
var phi_499_: bool;
var phi_505_: bool;
var phi_513_: bool;
let _e63 = amount;
if (_e63 >= 0f) {
let _e65 = amount;
local_2 = max(_e65, 0.0001f);
} else {
let _e67 = amount;
local_2 = min(_e67, -0.0001f);
}
let _e69 = local_2;
safeAmount = _e69;
let _e70 = (*yc_4);
let _e72 = safeAmount;
shado = ((1f - (((-0.15915494f - _e70) / _e72) * 7f)) / 6f);
let _e78 = (*point_5)[0u];
let _e82 = shado;
shado = (_e82 * (1f - abs((_e78 - 0.5f))));
let _e84 = (*yc_4);
(*yc_4) = (-0.31830987f - _e84);
let _e86 = (*yc_4);
let _e90 = cylinderAngle;
hitAngle_2 = ((acos(clamp((_e86 / 0.15915494f), -1f, 1f)) + _e90) - 3.1415927f);
let _e93 = hitAngle_2;
param_17 = _e93;
let _e94 = (*yc_4);
param_18 = _e94;
let _e95 = (*point_5);
param_19 = _e95;
let _e96 = (*rrotation_3);
param_20 = _e96;
let _e97 = hitPoint_u0028_f1_u003b_f1_u003b_vf3_u003b_mf33_u003b((&param_17), (&param_18), (&param_19), (&param_20));
(*point_5) = _e97;
let _e98 = (*yc_4);
let _e99 = (_e98 < 0f);
phi_487_ = _e99;
if _e99 {
let _e101 = (*point_5)[0u];
phi_487_ = (_e101 >= 0f);
}
let _e104 = phi_487_;
phi_493_ = _e104;
if _e104 {
let _e106 = (*point_5)[1u];
phi_493_ = (_e106 >= 0f);
}
let _e109 = phi_493_;
phi_499_ = _e109;
if _e109 {
let _e111 = (*point_5)[0u];
phi_499_ = (_e111 <= 1f);
}
let _e114 = phi_499_;
phi_505_ = _e114;
if _e114 {
let _e116 = (*point_5)[1u];
phi_505_ = (_e116 <= 1f);
}
let _e119 = phi_505_;
phi_513_ = _e119;
if _e119 {
let _e120 = hitAngle_2;
let _e122 = amount;
phi_513_ = ((_e120 < 3.1415927f) || (_e122 > 0.5f));
}
let _e126 = phi_513_;
if _e126 {
let _e128 = (*point_5)[0u];
dx_1 = (_e128 - 0.5f);
let _e131 = (*point_5)[1u];
dy_1 = (_e131 - 0.5f);
let _e133 = dx_1;
let _e134 = dx_1;
let _e136 = dy_1;
let _e137 = dy_1;
shado = (1f - (sqrt(((_e133 * _e134) + (_e136 * _e137))) / 0.71f));
let _e143 = (*yc_4);
nyc = (-(_e143) / 0.15915494f);
let _e146 = nyc;
let _e147 = nyc;
let _e149 = nyc;
let _e151 = shado;
shado = (_e151 * ((_e146 * _e147) * _e149));
let _e153 = shado;
shado = (_e153 * 0.5f);
} else {
shado = 0f;
}
let _e155 = (*p_2);
param_21 = _e155;
let _e156 = getToColor((&param_21));
to = _e156;
let _e157 = to;
let _e159 = shado;
let _e161 = (_e157.xyz - vec3(_e159));
let _e163 = to[3u];
return vec4<f32>(_e161.x, _e161.y, _e161.z, _e163);
}
fn transition(p_3: ptr<function, vec2<f32>>) -> vec4<f32> {
var c: f32;
var s: f32;
var rotation_2: mat3x3<f32>;
var rrotation_4: mat3x3<f32>;
var point_6: vec3<f32>;
var yc_5: f32;
var param_22: vec2<f32>;
var param_23: f32;
var param_24: vec3<f32>;
var param_25: mat3x3<f32>;
var param_26: vec2<f32>;
var hitAngle_3: f32;
var hitAngleMod: f32;
var param_27: f32;
var param_28: vec2<f32>;
var param_29: mat3x3<f32>;
var param_30: mat3x3<f32>;
var param_31: f32;
var param_32: f32;
var param_33: vec3<f32>;
var param_34: mat3x3<f32>;
var param_35: f32;
var param_36: vec2<f32>;
var param_37: vec3<f32>;
var param_38: mat3x3<f32>;
var param_39: mat3x3<f32>;
var color_2: vec4<f32>;
var param_40: f32;
var param_41: vec3<f32>;
var dx2_: f32;
var dy2_: f32;
var shado_1: f32;
var nyc2_: f32;
var otherColor: vec4<f32>;
var param_42: vec2<f32>;
var param_43: vec2<f32>;
var param_44: vec4<f32>;
var param_45: vec4<f32>;
var param_46: f32;
var cl: vec4<f32>;
var param_47: f32;
var param_48: vec2<f32>;
var param_49: vec3<f32>;
var param_50: mat3x3<f32>;
var param_51: mat3x3<f32>;
var dist: f32;
var param_52: vec3<f32>;
var param_53: vec4<f32>;
var param_54: vec4<f32>;
var param_55: f32;
var phi_670_: bool;
var phi_701_: bool;
var phi_708_: bool;
var phi_715_: bool;
let _e98 = nsh.progress;
amount = ((_e98 * 1.9f) + -0.4f);
let _e101 = amount;
cylinderCenter = _e101;
let _e102 = amount;
cylinderAngle = (6.2831855f * _e102);
c = -0.17364818f;
s = -0.9848077f;
let _e104 = c;
let _e105 = s;
let _e106 = s;
let _e108 = c;
rotation_2 = mat3x3<f32>(vec3<f32>(_e104, _e105, 0f), vec3<f32>(-(_e106), _e108, 0f), vec3<f32>(-0.801f, 0.89f, 1f));
c = -0.17364818f;
s = 0.9848077f;
let _e113 = c;
let _e114 = s;
let _e115 = s;
let _e117 = c;
rrotation_4 = mat3x3<f32>(vec3<f32>(_e113, _e114, 0f), vec3<f32>(-(_e115), _e117, 0f), vec3<f32>(0.985f, 0.985f, 1f));
let _e122 = rotation_2;
let _e123 = (*p_3);
point_6 = (_e122 * vec3<f32>(_e123.x, _e123.y, 1f));
let _e129 = point_6[1u];
let _e130 = cylinderCenter;
yc_5 = (_e129 - _e130);
let _e132 = yc_5;
if (_e132 < -0.15915494f) {
let _e134 = (*p_3);
param_22 = _e134;
let _e135 = yc_5;
param_23 = _e135;
let _e136 = point_6;
param_24 = _e136;
let _e137 = rrotation_4;
param_25 = _e137;
let _e138 = behindSurface((&param_22), (&param_23), (&param_24), (&param_25));
return _e138;
}
let _e139 = yc_5;
if (_e139 > 0.15915494f) {
let _e141 = (*p_3);
param_26 = _e141;
let _e142 = getFromColor((&param_26));
return _e142;
}
let _e143 = yc_5;
let _e147 = cylinderAngle;
hitAngle_3 = ((acos(clamp((_e143 / 0.15915494f), -1f, 1f)) + _e147) - 3.1415927f);
let _e150 = hitAngle_3;
hitAngleMod = (_e150 - (floor((_e150 / 6.2831855f)) * 6.2831855f));
let _e155 = hitAngleMod;
let _e157 = amount;
let _e159 = ((_e155 > 3.1415927f) && (_e157 < 0.5f));
phi_670_ = _e159;
if !(_e159) {
let _e161 = hitAngleMod;
let _e163 = amount;
phi_670_ = ((_e161 > 1.5707964f) && (_e163 < 0f));
}
let _e167 = phi_670_;
if _e167 {
let _e168 = yc_5;
param_27 = _e168;
let _e169 = (*p_3);
param_28 = _e169;
let _e170 = rotation_2;
param_29 = _e170;
let _e171 = rrotation_4;
param_30 = _e171;
let _e172 = seeThrough((&param_27), (&param_28), (&param_29), (&param_30));
return _e172;
}
let _e173 = hitAngle_3;
param_31 = _e173;
let _e174 = yc_5;
param_32 = _e174;
let _e175 = point_6;
param_33 = _e175;
let _e176 = rrotation_4;
param_34 = _e176;
let _e177 = hitPoint_u0028_f1_u003b_f1_u003b_vf3_u003b_mf33_u003b((&param_31), (&param_32), (&param_33), (&param_34));
point_6 = _e177;
let _e179 = point_6[0u];
let _e180 = (_e179 < 0f);
phi_701_ = _e180;
if !(_e180) {
let _e183 = point_6[1u];
phi_701_ = (_e183 < 0f);
}
let _e186 = phi_701_;
phi_708_ = _e186;
if !(_e186) {
let _e189 = point_6[0u];
phi_708_ = (_e189 > 1f);
}
let _e192 = phi_708_;
phi_715_ = _e192;
if !(_e192) {
let _e195 = point_6[1u];
phi_715_ = (_e195 > 1f);
}
let _e198 = phi_715_;
if _e198 {
let _e199 = yc_5;
param_35 = _e199;
let _e200 = (*p_3);
param_36 = _e200;
let _e201 = point_6;
param_37 = _e201;
let _e202 = rotation_2;
param_38 = _e202;
let _e203 = rrotation_4;
param_39 = _e203;
let _e204 = seeThroughWithShadow((&param_35), (&param_36), (&param_37), (&param_38), (&param_39));
return _e204;
}
let _e205 = yc_5;
param_40 = _e205;
let _e206 = point_6;
param_41 = _e206;
let _e207 = backside((&param_40), (&param_41));
color_2 = _e207;
let _e208 = yc_5;
if (_e208 < 0f) {
let _e211 = point_6[0u];
dx2_ = (_e211 - 0.5f);
let _e214 = point_6[1u];
dy2_ = (_e214 - 0.5f);
let _e216 = dx2_;
let _e217 = dx2_;
let _e219 = dy2_;
let _e220 = dy2_;
shado_1 = (1f - (sqrt(((_e216 * _e217) + (_e219 * _e220))) / 0.71f));
let _e226 = yc_5;
nyc2_ = (-(_e226) / 0.15915494f);
let _e229 = nyc2_;
let _e230 = nyc2_;
let _e232 = nyc2_;
let _e234 = shado_1;
shado_1 = (_e234 * ((_e229 * _e230) * _e232));
let _e236 = shado_1;
shado_1 = (_e236 * 0.5f);
let _e238 = shado_1;
let _e239 = (*p_3);
param_42 = _e239;
let _e240 = getToColor((&param_42));
otherColor = vec4<f32>(0f, 0f, 0f, (_e238 * _e240.w));
} else {
let _e244 = (*p_3);
param_43 = _e244;
let _e245 = getFromColor((&param_43));
otherColor = _e245;
}
let _e246 = yc_5;
let _e249 = color_2;
param_44 = _e249;
let _e250 = otherColor;
param_45 = _e250;
param_46 = (0.15915494f - abs(_e246));
let _e251 = antiAlias((&param_44), (&param_45), (&param_46));
color_2 = _e251;
let _e252 = yc_5;
param_47 = _e252;
let _e253 = (*p_3);
param_48 = _e253;
let _e254 = point_6;
param_49 = _e254;
let _e255 = rotation_2;
param_50 = _e255;
let _e256 = rrotation_4;
param_51 = _e256;
let _e257 = seeThroughWithShadow((&param_47), (&param_48), (&param_49), (&param_50), (&param_51));
cl = _e257;
let _e258 = point_6;
param_52 = _e258;
let _e259 = distanceToEdge((&param_52));
dist = _e259;
let _e260 = color_2;
param_53 = _e260;
let _e261 = cl;
param_54 = _e261;
let _e262 = dist;
param_55 = _e262;
let _e263 = antiAlias((&param_53), (&param_54), (&param_55));
return _e263;
}
`,
  },
  LightWipe: {
    author: "gre",
    licence: "MIT",
    params: {
      direction: { kind: "vector", value: [1, -0.35] },
      width: { kind: "number", value: 0.04, min: 0.005, max: 0.2 },
      intensity: { kind: "number", value: 1.2, min: 0, max: 3 },
      color: { kind: "color", value: [1, 0.86, 0.66] },
    },
    source: `// LightWipe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/LightWipe.glsl
// Author: gre
// License: MIT
// Description: A band of intense light sweeps across the frame like a glint on glass, blooming the highlights of both images, and leaves the incoming image behind it
struct Uniforms {
direction: vec2<f32>,
width: f32,
intensity: f32,
color: vec3<f32>,
}
fn highlight(c: ptr<function, vec4<f32>>) -> vec3<f32> {
var lum: f32;
let _e44 = (*c);
lum = dot(_e44.xyz, vec3<f32>(0.2126f, 0.7152f, 0.0722f));
let _e47 = (*c);
let _e50 = (*c)[3u];
let _e52 = lum;
return ((_e47.xyz * _e50) * smoothstep(0.45f, 1f, _e52));
}
fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e43 = (*v);
let _e44 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e43 - (floor((_e43 / _e44)) * _e44)))));
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e44 = (*uv)[0u];
let _e46 = (*uv)[1u];
let _e49 = gl_to(vec2<f32>(_e44, (1f - _e46)));
return _e49;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e44 = (*uv_1)[0u];
let _e46 = (*uv_1)[1u];
let _e49 = gl_from(vec2<f32>(_e44, (1f - _e46)));
return _e49;
}
fn frame(st: ptr<function, vec2<f32>>, m: ptr<function, f32>) -> vec4<f32> {
var param: vec2<f32>;
var param_1: vec2<f32>;
let _e46 = (*st);
param = _e46;
let _e47 = getFromColor((&param));
let _e48 = (*st);
param_1 = _e48;
let _e49 = getToColor((&param_1));
let _e50 = (*m);
return mix(_e47, _e49, vec4(_e50));
}
fn ease(t: ptr<function, f32>) -> f32 {
let _e43 = (*t);
let _e44 = (*t);
let _e45 = (*t);
let _e47 = (*t);
return (0.5f * (_e43 + ((_e44 * _e45) * (3f - (2f * _e47)))));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var dir: vec2<f32>;
var local: vec2<f32>;
var p: vec2<f32>;
var e: f32;
var w: f32;
var s: f32;
var margin: f32;
var pos: f32;
var param_2: f32;
var d: f32;
var m_1: f32;
var env: f32;
var core: f32;
var g: f32;
var glint: f32;
var halo: f32;
var band: f32;
var glow: f32;
var c_1: vec4<f32>;
var param_3: vec2<f32>;
var param_4: f32;
var bloom: vec3<f32>;
var spread: f32;
var i: i32;
var t_1: f32;
var st_1: vec2<f32>;
var param_5: vec2<f32>;
var dq: f32;
var param_6: vec2<f32>;
var param_7: f32;
var param_8: vec4<f32>;
var hue: vec3<f32>;
var lum_1: f32;
var light: vec3<f32>;
var rgb: vec3<f32>;
let _e79 = uniforms.direction;
if (length(_e79) > 0f) {
let _e83 = uniforms.direction;
local = normalize(_e83);
} else {
local = vec2<f32>(1f, 0f);
}
let _e85 = local;
dir = _e85;
let _e86 = (*uv_2);
let _e90 = (nsh.size.x / nsh.size.y);
p = ((_e86 - vec2(0.5f)) * vec2<f32>(_e90, 1f));
let _e94 = dir[0u];
let _e97 = (nsh.size.x / nsh.size.y);
let _e100 = dir[1u];
e = (0.5f * ((abs(_e94) * _e97) + abs(_e100)));
let _e105 = uniforms.width;
w = max(_e105, 0.001f);
let _e107 = w;
s = (0.35f * _e107);
let _e109 = s;
let _e110 = w;
margin = (_e109 + (2f * _e110));
let _e113 = e;
let _e115 = margin;
let _e117 = e;
let _e118 = margin;
let _e122 = nsh.progress;
param_2 = _e122;
let _e123 = ease((&param_2));
pos = ((-(_e113) - _e115) + ((2f * (_e117 + _e118)) * _e123));
let _e126 = p;
let _e127 = dir;
let _e129 = pos;
d = (dot(_e126, _e127) - _e129);
let _e131 = s;
let _e133 = s;
let _e134 = d;
m_1 = (1f - smoothstep(-(_e131), _e133, _e134));
let _e138 = nsh.progress;
let _e141 = nsh.progress;
env = (smoothstep(0f, 0.2f, _e138) * (1f - smoothstep(0.8f, 1f, _e141)));
let _e145 = d;
let _e147 = d;
let _e149 = w;
let _e150 = w;
core = exp(((-(_e145) * _e147) / (_e149 * _e150)));
let _e154 = d;
let _e155 = w;
let _e158 = w;
g = ((_e154 + (2.2f * _e155)) / (0.3f * _e158));
let _e161 = g;
let _e163 = g;
glint = (0.45f * exp((-(_e161) * _e163)));
let _e167 = d;
let _e170 = w;
halo = (0.35f * exp((-(abs(_e167)) / (5f * _e170))));
let _e175 = core;
let _e176 = glint;
let _e178 = halo;
let _e180 = env;
let _e183 = uniforms.intensity;
band = ((((_e175 + _e176) + _e178) * _e180) * _e183);
let _e185 = core;
let _e186 = glint;
let _e188 = env;
let _e191 = uniforms.intensity;
glow = (((_e185 + _e186) * _e188) * _e191);
let _e193 = (*uv_2);
param_3 = _e193;
let _e194 = m_1;
param_4 = _e194;
let _e195 = frame((&param_3), (&param_4));
c_1 = _e195;
bloom = vec3<f32>(0f, 0f, 0f);
let _e196 = w;
spread = min((3f * _e196), 0.12f);
i = 0i;
loop {
let _e199 = i;
if (_e199 < 12i) {
let _e201 = i;
t_1 = ((((f32(_e201) + 0.5f) / 12f) * 2f) - 1f);
let _e207 = p;
let _e208 = dir;
let _e209 = t_1;
let _e210 = spread;
let _e215 = (nsh.size.x / nsh.size.y);
param_5 = (((_e207 + (_e208 * (_e209 * _e210))) / vec2<f32>(_e215, 1f)) + vec2(0.5f));
let _e220 = mirror((&param_5));
st_1 = _e220;
let _e221 = st_1;
let _e225 = (nsh.size.x / nsh.size.y);
let _e228 = dir;
let _e230 = pos;
dq = (dot(((_e221 - vec2(0.5f)) * vec2<f32>(_e225, 1f)), _e228) - _e230);
let _e232 = t_1;
let _e235 = s;
let _e237 = s;
let _e238 = dq;
let _e241 = st_1;
param_6 = _e241;
param_7 = (1f - smoothstep(-(_e235), _e237, _e238));
let _e242 = frame((&param_6), (&param_7));
param_8 = _e242;
let _e243 = highlight((&param_8));
let _e245 = bloom;
bloom = (_e245 + (_e243 * (1f - abs(_e232))));
continue;
} else {
break;
}
continuing {
let _e247 = i;
i = (_e247 + 1i);
}
}
let _e249 = bloom;
bloom = (_e249 / vec3(6f));
let _e253 = uniforms.color;
let _e254 = core;
let _e255 = core;
hue = mix(_e253, vec3<f32>(1f, 1f, 1f), vec3((_e254 * _e255)));
let _e259 = c_1;
lum_1 = dot(_e259.xyz, vec3<f32>(0.2126f, 0.7152f, 0.0722f));
let _e262 = hue;
let _e263 = band;
let _e265 = lum_1;
let _e269 = hue;
let _e270 = bloom;
let _e272 = glow;
let _e276 = hue;
let _e277 = core;
let _e279 = env;
let _e282 = uniforms.intensity;
light = ((((_e262 * _e263) * (0.3f + (0.9f * _e265))) + (((_e269 * _e270) * _e272) * 4f)) + ((((_e276 * _e277) * _e279) * _e282) * 1.6f));
let _e286 = c_1;
let _e290 = light;
rgb = (vec3(1f) - ((vec3(1f) - _e286.xyz) * exp(-(_e290))));
let _e296 = rgb;
let _e298 = c_1[3u];
return vec4<f32>(_e296.x, _e296.y, _e296.z, _e298);
}
`,
  },
  LiquidFill: {
    author: "gre",
    licence: "MIT",
    params: {
      direction: { kind: "vector", value: [0, 1] },
      amplitude: { kind: "number", value: 0.06, min: 0, max: 0.3 },
      waves: { kind: "number", value: 1.5, min: 0.5, max: 6 },
      highlight: { kind: "color", value: [1, 1, 1, 0.8] },
      refraction: { kind: "number", value: 0.03, min: 0, max: 0.1 },
      bubbles: { kind: "number", value: 0.5, min: 0, max: 1 },
    },
    source: `// LiquidFill — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/LiquidFill.glsl
// Author: gre
// License: MIT
// Description: The incoming image rises over the outgoing one like liquid filling a glass, its surface sloshing in waves, lit by a bright meniscus line, bending the image just below it, with a few bubbles rising through it
struct Uniforms {
direction: vec2<f32>,
amplitude: f32,
waves: f32,
highlight: vec4<f32>,
refraction: f32,
bubbles: f32,
}
fn hash(p: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e68 = (*p);
p3_ = fract((_e68.xyx * 0.1031f));
let _e72 = p3_;
let _e73 = p3_;
let _e78 = p3_;
p3_ = (_e78 + vec3(dot(_e72, (_e73.yzx + vec3(33.33f)))));
let _e82 = p3_[0u];
let _e84 = p3_[1u];
let _e87 = p3_[2u];
return fract(((_e82 + _e84) * _e87));
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e68 = (*uv)[0u];
let _e70 = (*uv)[1u];
let _e73 = gl_to(vec2<f32>(_e68, (1f - _e70)));
return _e73;
}
fn surface(x: ptr<function, f32>, t: ptr<function, f32>) -> f32 {
var k: f32;
let _e70 = uniforms.waves;
k = (3.1415927f * max(_e70, 0.01f));
let _e73 = k;
let _e74 = (*x);
let _e79 = (*t);
let _e83 = k;
let _e85 = (*x);
let _e87 = (*t);
return (((0.6f * sin(((_e73 * _e74) + 1.5707964f))) * cos((8.168141f * _e79))) + (0.4f * sin(((((1.7f * _e83) * _e85) - (9f * _e87)) + 1.3f))));
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e68 = (*uv_1)[0u];
let _e70 = (*uv_1)[1u];
let _e73 = gl_from(vec2<f32>(_e68, (1f - _e70)));
return _e73;
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var a: vec4<f32>;
var param: vec2<f32>;
var dir: vec2<f32>;
var local: vec2<f32>;
var across: vec2<f32>;
var p_1: vec2<f32>;
var e: f32;
var w: f32;
var d: f32;
var x_1: f32;
var t_1: f32;
var stir: f32;
var amp: f32;
var margin: f32;
var mean: f32;
var level: f32;
var param_1: f32;
var param_2: f32;
var depth: f32;
var m: f32;
var bend: f32;
var offset: vec2<f32>;
var b: vec4<f32>;
var param_3: vec2<f32>;
var glow: f32;
var rise: f32;
var bq: vec2<f32>;
var cell: vec2<f32>;
var hs: f32;
var param_4: vec2<f32>;
var r: f32;
var param_5: vec2<f32>;
var px: f32;
var c: vec2<f32>;
var param_6: vec2<f32>;
var param_7: vec2<f32>;
var dist: f32;
var rim: f32;
var glint: f32;
var line: f32;
var light: f32;
var c_1: vec4<f32>;
var local_1: vec4<f32>;
let _e110 = (*uv_2);
param = _e110;
let _e111 = getFromColor((&param));
a = _e111;
let _e113 = uniforms.direction;
if (length(_e113) > 0f) {
let _e117 = uniforms.direction;
local = normalize(_e117);
} else {
local = vec2<f32>(0f, 1f);
}
let _e119 = local;
dir = _e119;
let _e121 = dir[1u];
let _e124 = dir[0u];
across = vec2<f32>(-(_e121), _e124);
let _e126 = (*uv_2);
let _e130 = (nsh.size.x / nsh.size.y);
p_1 = ((_e126 - vec2(0.5f)) * vec2<f32>(_e130, 1f));
let _e134 = dir[0u];
let _e137 = (nsh.size.x / nsh.size.y);
let _e140 = dir[1u];
e = (0.5f * ((abs(_e134) * _e137) + abs(_e140)));
let _e145 = dir[1u];
let _e148 = (nsh.size.x / nsh.size.y);
let _e151 = dir[0u];
w = (0.5f * ((abs(_e145) * _e148) + abs(_e151)));
let _e155 = p_1;
let _e156 = dir;
d = dot(_e155, _e156);
let _e158 = p_1;
let _e159 = across;
x_1 = dot(_e158, _e159);
let _e162 = nsh.progress;
t_1 = _e162;
let _e163 = t_1;
stir = sin((3.1415927f * _e163));
let _e167 = uniforms.amplitude;
let _e169 = stir;
amp = (max(_e167, 0f) * (0.35f + (0.65f * _e169)));
let _e174 = uniforms.amplitude;
margin = ((max(_e174, 0f) + 0.012f) + 0.0015f);
let _e178 = e;
let _e180 = margin;
let _e182 = e;
let _e183 = margin;
let _e185 = t_1;
let _e186 = t_1;
let _e187 = t_1;
let _e189 = t_1;
mean = mix((-(_e178) - _e180), (_e182 + _e183), mix(_e185, ((_e186 * _e187) * (3f - (2f * _e189))), 0.5f));
let _e195 = mean;
let _e196 = amp;
let _e197 = x_1;
let _e198 = w;
param_1 = (_e197 / _e198);
let _e200 = t_1;
param_2 = _e200;
let _e201 = surface((&param_1), (&param_2));
level = (_e195 + (_e196 * _e201));
let _e204 = level;
let _e205 = d;
depth = (_e204 - _e205);
let _e207 = depth;
m = smoothstep(-0.0015f, 0.0015f, _e207);
let _e210 = uniforms.refraction;
let _e211 = stir;
let _e213 = depth;
bend = ((_e210 * _e211) * exp((-(max(_e213, 0f)) / 0.06f)));
let _e219 = bend;
let _e220 = dir;
let _e221 = x_1;
let _e223 = t_1;
let _e228 = across;
let _e229 = x_1;
let _e231 = t_1;
offset = (((_e220 * sin(((18f * _e221) - (7f * _e223)))) + (_e228 * cos(((13f * _e229) + (5f * _e231))))) * _e219);
let _e238 = (*uv_2);
let _e239 = offset;
let _e241 = (nsh.size.x / nsh.size.y);
param_3 = clamp((_e238 + (_e239 / vec2<f32>(_e241, 1f))), vec2(0f), vec2(1f));
let _e248 = getToColor((&param_3));
b = _e248;
glow = 0f;
let _e249 = mean;
let _e250 = t_1;
rise = (_e249 + (0.5f * _e250));
let _e253 = x_1;
let _e254 = d;
let _e255 = rise;
bq = (vec2<f32>(_e253, (_e254 - _e255)) / vec2(0.08f));
let _e260 = bq;
cell = floor(_e260);
let _e262 = cell;
param_4 = (_e262 + vec2(7.1f));
let _e265 = hash((&param_4));
hs = _e265;
let _e266 = cell;
param_5 = (_e266 + vec2(3.7f));
let _e269 = hash((&param_5));
let _e272 = stir;
r = ((0.12f + (0.18f * _e269)) * _e272);
px = 0.01875f;
let _e274 = hs;
let _e276 = uniforms.bubbles;
let _e279 = r;
let _e280 = px;
if ((_e274 < (_e276 * 0.6f)) && (_e279 > _e280)) {
let _e283 = cell;
let _e286 = r;
let _e288 = px;
let _e290 = cell;
param_6 = (_e290 + vec2(1.3f));
let _e293 = hash((&param_6));
let _e294 = cell;
param_7 = (_e294 + vec2(9.4f));
let _e297 = hash((&param_7));
c = ((_e283 + vec2(0.5f)) + (((vec2<f32>(_e293, _e297) * 2f) - vec2(1f)) * ((0.42f - _e286) - _e288)));
let _e304 = t_1;
let _e306 = hs;
let _e312 = c[0u];
c[0u] = (_e312 + (0.08f * sin(((6f * _e304) + (6.28f * _e306)))));
let _e315 = bq;
let _e316 = c;
dist = length((_e315 - _e316));
let _e319 = r;
let _e321 = px;
let _e323 = r;
let _e325 = px;
let _e327 = dist;
let _e329 = r;
let _e330 = px;
let _e332 = r;
let _e333 = px;
let _e335 = dist;
rim = (smoothstep(((0.7f * _e319) - _e321), ((0.7f * _e323) + _e325), _e327) * (1f - smoothstep((_e329 - _e330), (_e332 + _e333), _e335)));
let _e339 = r;
let _e341 = px;
let _e343 = r;
let _e345 = px;
let _e347 = bq;
let _e348 = c;
let _e350 = r;
glint = (1f - smoothstep(((0.25f * _e339) - _e341), ((0.25f * _e343) + _e345), length(((_e347 - _e348) - (vec2<f32>(-0.7f, 0.7f) * (0.45f * _e350))))));
let _e357 = rim;
let _e359 = glint;
let _e361 = depth;
let _e364 = stir;
glow = ((max((_e357 * 0.6f), _e359) * smoothstep(0f, 0.05f, _e361)) * _e364);
}
let _e366 = depth;
line = (1f - smoothstep(0.0045f, 0.0075f, abs((_e366 - 0.006f))));
let _e371 = stir;
let _e373 = depth;
let _e379 = m;
let _e381 = line;
line = (_e381 + (((0.35f * _e371) * exp((-(max(_e373, 0f)) / 0.03f))) * _e379));
let _e385 = uniforms.highlight[3u];
let _e386 = line;
let _e387 = glow;
let _e391 = stir;
light = ((_e385 * clamp(max(_e386, _e387), 0f, 1f)) * (0.4f + (0.6f * _e391)));
let _e395 = b;
let _e398 = uniforms.highlight;
let _e400 = light;
let _e402 = mix(_e395.xyz, _e398.xyz, vec3(_e400));
b[0u] = _e402.x;
b[1u] = _e402.y;
b[2u] = _e402.z;
let _e409 = a;
let _e412 = a[3u];
let _e413 = (_e409.xyz * _e412);
let _e415 = a[3u];
let _e420 = b;
let _e423 = b[3u];
let _e424 = (_e420.xyz * _e423);
let _e426 = b[3u];
let _e431 = m;
c_1 = mix(vec4<f32>(_e413.x, _e413.y, _e413.z, _e415), vec4<f32>(_e424.x, _e424.y, _e424.z, _e426), vec4(_e431));
let _e435 = c_1[3u];
if (_e435 > 0f) {
let _e437 = c_1;
let _e440 = c_1[3u];
let _e442 = (_e437.xyz / vec3(_e440));
let _e444 = c_1[3u];
local_1 = vec4<f32>(_e442.x, _e442.y, _e442.z, _e444);
} else {
local_1 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e449 = local_1;
return _e449;
}
`,
  },
  PaintDissolve: {
    author: "gre",
    licence: "MIT",
    params: {
      brushSize: { kind: "number", value: 0.3, min: 0.12, max: 0.5 },
      angle: { kind: "number", value: 25, min: -90, max: 90 },
      crossing: { kind: "number", value: 0.5, min: 0, max: 1 },
      impasto: { kind: "number", value: 0.6, min: 0, max: 1 },
    },
    source: `// PaintDissolve — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/PaintDissolve.glsl
// Author: gre
// License: MIT
// Description: The incoming image is painted over the outgoing one in layers of brush strokes, broad flat strokes of its colors first, then smaller and smaller ones, until the last fine strokes lay down its full detail
struct Uniforms {
brushSize: f32,
angle: f32,
crossing: f32,
impasto: f32,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e90 = (*uv)[0u];
let _e92 = (*uv)[1u];
let _e95 = gl_from(vec2<f32>(_e90, (1f - _e92)));
return _e95;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e90 = (*uv_1)[0u];
let _e92 = (*uv_1)[1u];
let _e95 = gl_to(vec2<f32>(_e90, (1f - _e92)));
return _e95;
}
fn pdFold(p: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e89 = (*p);
let _e90 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e89 - (floor((_e89 / _e90)) * _e90)))));
}
fn pdToUv(p_1: ptr<function, vec2<f32>>, off: ptr<function, vec2<f32>>, size: ptr<function, f32>, dir: ptr<function, vec2<f32>>) -> vec2<f32> {
var l: vec2<f32>;
var q: vec2<f32>;
let _e94 = (*p_1);
let _e95 = (*off);
let _e97 = (*size);
let _e98 = (*size);
l = ((_e94 - _e95) * vec2<f32>(_e97, (_e98 * 0.4f)));
let _e102 = (*dir);
let _e104 = l[0u];
let _e107 = (*dir)[1u];
let _e110 = (*dir)[0u];
let _e113 = l[1u];
q = ((_e102 * _e104) + (vec2<f32>(-(_e107), _e110) * _e113));
let _e116 = q;
let _e118 = (nsh.size.x / nsh.size.y);
return ((_e116 / vec2<f32>(_e118, 1f)) + vec2(0.5f));
}
fn pdUnder(x: ptr<function, vec4<f32>>, y: ptr<function, vec4<f32>>) -> f32 {
var local: f32;
let _e92 = (*y)[2u];
let _e94 = (*x)[2u];
if (_e92 > _e94) {
let _e97 = (*y)[0u];
local = (1f - _e97);
} else {
local = 1f;
}
let _e99 = local;
return _e99;
}
fn pdHash(p_2: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e90 = (*p_2);
p3_ = fract((_e90.xyx * 0.1031f));
let _e94 = p3_;
let _e95 = p3_;
let _e100 = p3_;
p3_ = (_e100 + vec3(dot(_e94, (_e95.yzx + vec3(33.33f)))));
let _e104 = p3_[0u];
let _e106 = p3_[1u];
let _e109 = p3_[2u];
return fract(((_e104 + _e106) * _e109));
}
fn pdNoise(p_3: ptr<function, vec2<f32>>) -> f32 {
var i: vec2<f32>;
var f: vec2<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
let _e95 = (*p_3);
i = floor(_e95);
let _e97 = (*p_3);
f = fract(_e97);
let _e99 = f;
let _e100 = f;
let _e102 = f;
f = ((_e99 * _e100) * (vec2(3f) - (_e102 * 2f)));
let _e107 = i;
param = _e107;
let _e108 = pdHash((&param));
let _e109 = i;
param_1 = (_e109 + vec2<f32>(1f, 0f));
let _e111 = pdHash((&param_1));
let _e113 = f[0u];
let _e115 = i;
param_2 = (_e115 + vec2<f32>(0f, 1f));
let _e117 = pdHash((&param_2));
let _e118 = i;
param_3 = (_e118 + vec2<f32>(1f, 1f));
let _e120 = pdHash((&param_3));
let _e122 = f[0u];
let _e125 = f[1u];
return mix(mix(_e108, _e111, _e113), mix(_e117, _e120, _e122), _e125);
}
fn pdStroke(p_4: ptr<function, vec2<f32>>, c: ptr<function, vec2<f32>>, cell: ptr<function, vec2<f32>>, h: ptr<function, vec4<f32>>, size_1: ptr<function, f32>, k: ptr<function, f32>, off_1: ptr<function, vec2<f32>>, t0_: ptr<function, f32>, spread: ptr<function, f32>, dur: ptr<function, f32>, dry: ptr<function, f32>, dir_1: ptr<function, vec2<f32>>) -> vec4<f32> {
var d: vec2<f32>;
var tilt: f32;
var a: f32;
var b: f32;
var L: f32;
var W: f32;
var aa: f32;
var bw: f32;
var u: f32;
var world: vec2<f32>;
var order: f32;
var param_4: vec2<f32>;
var param_5: vec2<f32>;
var start: f32;
var s: f32;
var seed: f32;
var hairs: f32;
var br: f32;
var param_6: vec2<f32>;
var param_7: vec2<f32>;
var width: f32;
var param_8: vec2<f32>;
var side: f32;
var tail: f32;
var head: f32;
var lay: f32;
var lift: f32;
var fb: f32;
var param_9: vec2<f32>;
var dryness: f32;
var cover: f32;
var ridge: f32;
var facing: f32;
var phi_388_: bool;
var phi_402_: bool;
let _e133 = (*p_4);
let _e134 = (*c);
d = ((_e133 - _e134) * vec2<f32>(1f, 0.4f));
let _e138 = (*h)[2u];
tilt = ((_e138 - 0.5f) * 0.12f);
let _e142 = d[0u];
let _e143 = tilt;
let _e145 = d[1u];
a = (_e142 + (_e143 * _e145));
let _e149 = d[1u];
let _e150 = tilt;
let _e152 = d[0u];
let _e156 = (*h)[3u];
let _e159 = a;
let _e161 = a;
b = ((_e149 - (_e150 * _e152)) - ((((_e156 - 0.5f) * 0.12f) * _e159) * _e161));
let _e165 = (*h)[3u];
L = (0.66f + (0.1f * _e165));
let _e169 = (*h)[2u];
W = (0.17f + (0.03f * _e169));
let _e172 = (*size_1);
aa = (0.0025f / _e172);
let _e174 = b;
let _e175 = W;
bw = (_e174 / _e175);
let _e177 = a;
let _e178 = L;
u = clamp((_e177 / _e178), -1f, 1f);
let _e181 = bw;
let _e183 = u;
let _e185 = u;
let _e188 = aa;
let _e189 = W;
let _e192 = (abs(_e181) > ((1f - ((0.2f * _e183) * _e185)) + (_e188 / _e189)));
phi_388_ = _e192;
if !(_e192) {
let _e194 = a;
let _e195 = L;
let _e197 = aa;
phi_388_ = (_e194 > ((_e195 + 0.06f) + _e197));
}
let _e201 = phi_388_;
phi_402_ = _e201;
if !(_e201) {
let _e203 = a;
let _e204 = bw;
let _e206 = bw;
let _e208 = L;
let _e210 = aa;
phi_402_ = (_e203 < ((((0.12f * _e204) * _e206) - _e208) - _e210));
}
let _e214 = phi_402_;
if _e214 {
return vec4<f32>(0f, 0f, 0f, 0f);
}
let _e215 = (*c);
let _e216 = (*off_1);
let _e218 = (*size_1);
let _e219 = (*size_1);
world = ((_e215 - _e216) * vec2<f32>(_e218, (_e219 * 0.4f)));
let _e223 = world;
let _e225 = (*k);
param_4 = ((_e223 * 3f) + vec2((_e225 * 5f)));
let _e229 = pdNoise((&param_4));
let _e231 = (*cell);
let _e233 = (*k);
param_5 = ((_e231 * 1.7f) + vec2<f32>((_e233 * 9f), 3f));
let _e237 = pdHash((&param_5));
order = ((0.55f * _e229) + (0.45f * _e237));
let _e240 = (*t0_);
let _e241 = (*spread);
let _e242 = order;
start = (_e240 + (_e241 * clamp(((_e242 - 0.15f) / 0.7f), 0f, 1f)));
let _e249 = nsh.progress;
let _e250 = start;
let _e252 = (*dur);
s = clamp(((_e249 - _e250) / _e252), 0f, 1f);
let _e255 = s;
if (_e255 <= 0f) {
return vec4<f32>(0f, 0f, 0f, 0f);
}
let _e257 = s;
let _e259 = s;
s = (1f - ((1f - _e257) * (1f - _e259)));
let _e264 = (*h)[0u];
let _e266 = (*k);
seed = ((_e264 * 37f) + (_e266 * 11f));
let _e269 = (*size_1);
hairs = clamp((_e269 * 50f), 3f, 16f);
let _e272 = bw;
let _e274 = hairs;
let _e276 = seed;
let _e278 = a;
param_6 = vec2<f32>((((_e272 * 0.4f) * _e274) + _e276), (_e278 * 2f));
let _e281 = pdNoise((&param_6));
let _e283 = bw;
let _e285 = hairs;
let _e287 = seed;
let _e289 = a;
param_7 = vec2<f32>((((_e283 * 0.8f) * _e285) - _e287), ((_e289 * 1.2f) + 5f));
let _e293 = pdNoise((&param_7));
br = ((0.6f * _e281) + (0.4f * _e293));
let _e296 = u;
let _e297 = u;
let _e302 = a;
let _e304 = seed;
param_8 = vec2<f32>((_e302 * 6f), _e304);
let _e306 = pdNoise((&param_8));
let _e310 = br;
width = (((0.8f + (0.2f * (1f - (_e296 * _e297)))) * (0.92f + (0.08f * _e306))) - (0.1f * _e310));
let _e313 = width;
let _e314 = aa;
let _e315 = W;
let _e318 = width;
let _e319 = aa;
let _e320 = W;
let _e323 = bw;
side = (1f - smoothstep((_e313 - (_e314 / _e315)), (_e318 + (_e319 / _e320)), abs(_e323)));
let _e327 = aa;
let _e329 = aa;
let _e330 = a;
let _e331 = L;
let _e333 = bw;
let _e335 = bw;
tail = smoothstep(-(_e327), _e329, ((_e330 + _e331) - ((0.12f * _e333) * _e335)));
let _e339 = L;
let _e342 = L;
let _e344 = s;
head = mix((-(_e339) - 0.1f), (_e342 + 0.2f), _e344);
let _e346 = head;
let _e347 = a;
let _e350 = br;
lay = smoothstep(0f, 0.25f, (((_e346 - _e347) / 0.2f) - (0.6f * _e350)));
let _e354 = aa;
let _e356 = aa;
let _e357 = L;
let _e358 = br;
let _e362 = a;
lift = smoothstep(-(_e354), _e356, ((_e357 + (0.12f * (_e358 - 0.5f))) - _e362));
let _e365 = side;
let _e366 = lay;
let _e368 = lift;
if (((_e365 * _e366) * _e368) <= 0f) {
return vec4<f32>(0f, 0f, 0f, 0f);
}
let _e371 = bw;
let _e372 = hairs;
let _e374 = seed;
let _e376 = a;
let _e378 = seed;
param_9 = vec2<f32>(((_e371 * _e372) + _e374), ((_e376 * 0.9f) - _e378));
let _e381 = pdNoise((&param_9));
fb = _e381;
let _e382 = (*dry);
let _e383 = u;
dryness = (_e382 * smoothstep(0.1f, 1f, _e383));
let _e386 = side;
let _e387 = tail;
let _e389 = lay;
let _e391 = lift;
let _e393 = dryness;
let _e394 = fb;
cover = ((((_e386 * _e387) * _e389) * _e391) * (1f - (_e393 * (1f - smoothstep(0.3f, 0.6f, _e394)))));
let _e400 = bw;
let _e401 = bw;
let _e407 = br;
let _e410 = fb;
ridge = ((((_e400 * (1f - (0.5f * abs(_e401)))) * 0.8f) + (_e407 - 0.5f)) + (0.7f * (_e410 - 0.5f)));
let _e415 = (*dir_1)[1u];
let _e418 = (*dir_1)[0u];
facing = dot(vec2<f32>(-(_e415), _e418), vec2<f32>(-0.6f, 0.8f));
let _e421 = cover;
let _e422 = ridge;
let _e424 = facing;
let _e426 = start;
let _e427 = br;
return vec4<f32>(_e421, (-(_e422) * _e424), _e426, _e427);
}
fn pdCenter(cell_1: ptr<function, vec2<f32>>, shift: ptr<function, f32>, h_1: ptr<function, vec4<f32>>) -> vec2<f32> {
let _e92 = (*cell_1)[0u];
let _e94 = (*shift);
let _e97 = (*h_1)[0u];
let _e102 = (*cell_1)[1u];
let _e105 = (*h_1)[1u];
return vec2<f32>((((_e92 + 0.5f) + _e94) + ((_e97 - 0.5f) * 0.16f)), ((_e102 + 0.5f) + ((_e105 - 0.5f) * 0.1f)));
}
fn pdHash4(p_5: ptr<function, vec2<f32>>) -> vec4<f32> {
var p4_: vec4<f32>;
let _e90 = (*p_5);
p4_ = fract((_e90.xyxy * vec4<f32>(0.1031f, 0.103f, 0.0973f, 0.1099f)));
let _e94 = p4_;
let _e95 = p4_;
let _e100 = p4_;
p4_ = (_e100 + vec4(dot(_e94, (_e95.wzxy + vec4(33.33f)))));
let _e103 = p4_;
let _e105 = p4_;
let _e108 = p4_;
return fract(((_e103.xxyz + _e105.yzzw) * _e108.zywx));
}
fn pdLayer(acc: ptr<function, vec4<f32>>, left: ptr<function, f32>, q_1: ptr<function, vec2<f32>>, size_2: ptr<function, f32>, k_1: ptr<function, f32>, th: ptr<function, f32>, t0_1: ptr<function, f32>, spread_1: ptr<function, f32>, dur_1: ptr<function, f32>, solid: ptr<function, bool>, detail: ptr<function, vec4<f32>>) {
var dir_2: vec2<f32>;
var off_2: vec2<f32>;
var p_6: vec2<f32>;
var r: f32;
var sh0_: f32;
var param_10: vec2<f32>;
var sh1_: f32;
var param_11: vec2<f32>;
var x0_: f32;
var x1_: f32;
var c0_: vec2<f32>;
var c1_: vec2<f32>;
var c2_: vec2<f32>;
var c3_: vec2<f32>;
var kk: vec2<f32>;
var h0_: vec4<f32>;
var param_12: vec2<f32>;
var h1_: vec4<f32>;
var param_13: vec2<f32>;
var h2_: vec4<f32>;
var param_14: vec2<f32>;
var h3_: vec4<f32>;
var param_15: vec2<f32>;
var m0_: vec2<f32>;
var param_16: vec2<f32>;
var param_17: f32;
var param_18: vec4<f32>;
var m1_: vec2<f32>;
var param_19: vec2<f32>;
var param_20: f32;
var param_21: vec4<f32>;
var m2_: vec2<f32>;
var param_22: vec2<f32>;
var param_23: f32;
var param_24: vec4<f32>;
var m3_: vec2<f32>;
var param_25: vec2<f32>;
var param_26: f32;
var param_27: vec4<f32>;
var dry_1: f32;
var s0_: vec4<f32>;
var param_28: vec2<f32>;
var param_29: vec2<f32>;
var param_30: vec2<f32>;
var param_31: vec4<f32>;
var param_32: f32;
var param_33: f32;
var param_34: vec2<f32>;
var param_35: f32;
var param_36: f32;
var param_37: f32;
var param_38: f32;
var param_39: vec2<f32>;
var s1_: vec4<f32>;
var param_40: vec2<f32>;
var param_41: vec2<f32>;
var param_42: vec2<f32>;
var param_43: vec4<f32>;
var param_44: f32;
var param_45: f32;
var param_46: vec2<f32>;
var param_47: f32;
var param_48: f32;
var param_49: f32;
var param_50: f32;
var param_51: vec2<f32>;
var s2_: vec4<f32>;
var param_52: vec2<f32>;
var param_53: vec2<f32>;
var param_54: vec2<f32>;
var param_55: vec4<f32>;
var param_56: f32;
var param_57: f32;
var param_58: vec2<f32>;
var param_59: f32;
var param_60: f32;
var param_61: f32;
var param_62: f32;
var param_63: vec2<f32>;
var s3_: vec4<f32>;
var param_64: vec2<f32>;
var param_65: vec2<f32>;
var param_66: vec2<f32>;
var param_67: vec4<f32>;
var param_68: f32;
var param_69: f32;
var param_70: vec2<f32>;
var param_71: f32;
var param_72: f32;
var param_73: f32;
var param_74: f32;
var param_75: vec2<f32>;
var v0_: f32;
var param_76: vec4<f32>;
var param_77: vec4<f32>;
var param_78: vec4<f32>;
var param_79: vec4<f32>;
var param_80: vec4<f32>;
var param_81: vec4<f32>;
var v1_: f32;
var param_82: vec4<f32>;
var param_83: vec4<f32>;
var param_84: vec4<f32>;
var param_85: vec4<f32>;
var param_86: vec4<f32>;
var param_87: vec4<f32>;
var v2_: f32;
var param_88: vec4<f32>;
var param_89: vec4<f32>;
var param_90: vec4<f32>;
var param_91: vec4<f32>;
var param_92: vec4<f32>;
var param_93: vec4<f32>;
var v3_: f32;
var param_94: vec4<f32>;
var param_95: vec4<f32>;
var param_96: vec4<f32>;
var param_97: vec4<f32>;
var param_98: vec4<f32>;
var param_99: vec4<f32>;
var k0_: vec4<f32>;
var k1_: vec4<f32>;
var k2_: vec4<f32>;
var k3_: vec4<f32>;
var param_100: vec2<f32>;
var param_101: vec2<f32>;
var param_102: f32;
var param_103: vec2<f32>;
var param_104: vec2<f32>;
var param_105: vec2<f32>;
var param_106: vec2<f32>;
var param_107: vec2<f32>;
var param_108: f32;
var param_109: vec2<f32>;
var param_110: vec2<f32>;
var param_111: vec2<f32>;
var param_112: vec2<f32>;
var param_113: vec2<f32>;
var param_114: f32;
var param_115: vec2<f32>;
var param_116: vec2<f32>;
var param_117: vec2<f32>;
var param_118: vec2<f32>;
var param_119: vec2<f32>;
var param_120: f32;
var param_121: vec2<f32>;
var param_122: vec2<f32>;
var param_123: vec2<f32>;
var relief: f32;
var vis: f32;
var phi_702_: bool;
let _e250 = nsh.progress;
let _e251 = (*t0_1);
let _e252 = (_e250 <= _e251);
phi_702_ = _e252;
if !(_e252) {
let _e254 = (*left);
phi_702_ = (abs(_e254) < 0.001f);
}
let _e258 = phi_702_;
if _e258 {
return;
}
let _e259 = (*size_2);
(*size_2) = max(_e259, 0.042f);
let _e261 = (*th);
let _e263 = (*th);
dir_2 = vec2<f32>(cos(_e261), sin(_e263));
let _e266 = (*k_1);
let _e268 = (*k_1);
off_2 = vec2<f32>((_e266 * 0.37f), (_e268 * 0.61f));
let _e271 = (*q_1);
let _e272 = dir_2;
let _e274 = (*q_1);
let _e276 = dir_2[1u];
let _e279 = dir_2[0u];
let _e283 = (*size_2);
let _e284 = (*size_2);
let _e288 = off_2;
p_6 = ((vec2<f32>(dot(_e271, _e272), dot(_e274, vec2<f32>(-(_e276), _e279))) / vec2<f32>(_e283, (_e284 * 0.4f))) + _e288);
let _e291 = p_6[1u];
r = floor((_e291 - 0.5f));
let _e294 = r;
param_10 = vec2<f32>(_e294, 7.3f);
let _e296 = pdHash((&param_10));
sh0_ = _e296;
let _e297 = r;
param_11 = vec2<f32>((_e297 + 1f), 7.3f);
let _e300 = pdHash((&param_11));
sh1_ = _e300;
let _e302 = p_6[0u];
let _e303 = sh0_;
x0_ = floor(((_e302 - _e303) - 0.5f));
let _e308 = p_6[0u];
let _e309 = sh1_;
x1_ = floor(((_e308 - _e309) - 0.5f));
let _e313 = x0_;
let _e314 = r;
c0_ = vec2<f32>(_e313, _e314);
let _e316 = x0_;
let _e318 = r;
c1_ = vec2<f32>((_e316 + 1f), _e318);
let _e320 = x1_;
let _e321 = r;
c2_ = vec2<f32>(_e320, (_e321 + 1f));
let _e324 = x1_;
let _e326 = r;
c3_ = vec2<f32>((_e324 + 1f), (_e326 + 1f));
let _e329 = (*k_1);
let _e331 = (*k_1);
kk = vec2<f32>((_e329 * 41f), (_e331 * 17f));
let _e334 = c0_;
let _e335 = kk;
param_12 = (_e334 + _e335);
let _e337 = pdHash4((&param_12));
h0_ = _e337;
let _e338 = c1_;
let _e339 = kk;
param_13 = (_e338 + _e339);
let _e341 = pdHash4((&param_13));
h1_ = _e341;
let _e342 = c2_;
let _e343 = kk;
param_14 = (_e342 + _e343);
let _e345 = pdHash4((&param_14));
h2_ = _e345;
let _e346 = c3_;
let _e347 = kk;
param_15 = (_e346 + _e347);
let _e349 = pdHash4((&param_15));
h3_ = _e349;
let _e350 = c0_;
param_16 = _e350;
let _e351 = sh0_;
param_17 = _e351;
let _e352 = h0_;
param_18 = _e352;
let _e353 = pdCenter((&param_16), (&param_17), (&param_18));
m0_ = _e353;
let _e354 = c1_;
param_19 = _e354;
let _e355 = sh0_;
param_20 = _e355;
let _e356 = h1_;
param_21 = _e356;
let _e357 = pdCenter((&param_19), (&param_20), (&param_21));
m1_ = _e357;
let _e358 = c2_;
param_22 = _e358;
let _e359 = sh1_;
param_23 = _e359;
let _e360 = h2_;
param_24 = _e360;
let _e361 = pdCenter((&param_22), (&param_23), (&param_24));
m2_ = _e361;
let _e362 = c3_;
param_25 = _e362;
let _e363 = sh1_;
param_26 = _e363;
let _e364 = h3_;
param_27 = _e364;
let _e365 = pdCenter((&param_25), (&param_26), (&param_27));
m3_ = _e365;
let _e366 = (*solid);
dry_1 = select(0.4f, 0.85f, _e366);
let _e368 = p_6;
param_28 = _e368;
let _e369 = m0_;
param_29 = _e369;
let _e370 = c0_;
param_30 = _e370;
let _e371 = h0_;
param_31 = _e371;
let _e372 = (*size_2);
param_32 = _e372;
let _e373 = (*k_1);
param_33 = _e373;
let _e374 = off_2;
param_34 = _e374;
let _e375 = (*t0_1);
param_35 = _e375;
let _e376 = (*spread_1);
param_36 = _e376;
let _e377 = (*dur_1);
param_37 = _e377;
let _e378 = dry_1;
param_38 = _e378;
let _e379 = dir_2;
param_39 = _e379;
let _e380 = pdStroke((&param_28), (&param_29), (&param_30), (&param_31), (&param_32), (&param_33), (&param_34), (&param_35), (&param_36), (&param_37), (&param_38), (&param_39));
s0_ = _e380;
let _e381 = p_6;
param_40 = _e381;
let _e382 = m1_;
param_41 = _e382;
let _e383 = c1_;
param_42 = _e383;
let _e384 = h1_;
param_43 = _e384;
let _e385 = (*size_2);
param_44 = _e385;
let _e386 = (*k_1);
param_45 = _e386;
let _e387 = off_2;
param_46 = _e387;
let _e388 = (*t0_1);
param_47 = _e388;
let _e389 = (*spread_1);
param_48 = _e389;
let _e390 = (*dur_1);
param_49 = _e390;
let _e391 = dry_1;
param_50 = _e391;
let _e392 = dir_2;
param_51 = _e392;
let _e393 = pdStroke((&param_40), (&param_41), (&param_42), (&param_43), (&param_44), (&param_45), (&param_46), (&param_47), (&param_48), (&param_49), (&param_50), (&param_51));
s1_ = _e393;
let _e394 = p_6;
param_52 = _e394;
let _e395 = m2_;
param_53 = _e395;
let _e396 = c2_;
param_54 = _e396;
let _e397 = h2_;
param_55 = _e397;
let _e398 = (*size_2);
param_56 = _e398;
let _e399 = (*k_1);
param_57 = _e399;
let _e400 = off_2;
param_58 = _e400;
let _e401 = (*t0_1);
param_59 = _e401;
let _e402 = (*spread_1);
param_60 = _e402;
let _e403 = (*dur_1);
param_61 = _e403;
let _e404 = dry_1;
param_62 = _e404;
let _e405 = dir_2;
param_63 = _e405;
let _e406 = pdStroke((&param_52), (&param_53), (&param_54), (&param_55), (&param_56), (&param_57), (&param_58), (&param_59), (&param_60), (&param_61), (&param_62), (&param_63));
s2_ = _e406;
let _e407 = p_6;
param_64 = _e407;
let _e408 = m3_;
param_65 = _e408;
let _e409 = c3_;
param_66 = _e409;
let _e410 = h3_;
param_67 = _e410;
let _e411 = (*size_2);
param_68 = _e411;
let _e412 = (*k_1);
param_69 = _e412;
let _e413 = off_2;
param_70 = _e413;
let _e414 = (*t0_1);
param_71 = _e414;
let _e415 = (*spread_1);
param_72 = _e415;
let _e416 = (*dur_1);
param_73 = _e416;
let _e417 = dry_1;
param_74 = _e417;
let _e418 = dir_2;
param_75 = _e418;
let _e419 = pdStroke((&param_64), (&param_65), (&param_66), (&param_67), (&param_68), (&param_69), (&param_70), (&param_71), (&param_72), (&param_73), (&param_74), (&param_75));
s3_ = _e419;
let _e421 = s0_[0u];
let _e422 = s0_;
param_76 = _e422;
let _e423 = s1_;
param_77 = _e423;
let _e424 = pdUnder((&param_76), (&param_77));
let _e426 = s0_;
param_78 = _e426;
let _e427 = s2_;
param_79 = _e427;
let _e428 = pdUnder((&param_78), (&param_79));
let _e430 = s0_;
param_80 = _e430;
let _e431 = s3_;
param_81 = _e431;
let _e432 = pdUnder((&param_80), (&param_81));
v0_ = (((_e421 * _e424) * _e428) * _e432);
let _e435 = s1_[0u];
let _e436 = s1_;
param_82 = _e436;
let _e437 = s0_;
param_83 = _e437;
let _e438 = pdUnder((&param_82), (&param_83));
let _e440 = s1_;
param_84 = _e440;
let _e441 = s2_;
param_85 = _e441;
let _e442 = pdUnder((&param_84), (&param_85));
let _e444 = s1_;
param_86 = _e444;
let _e445 = s3_;
param_87 = _e445;
let _e446 = pdUnder((&param_86), (&param_87));
v1_ = (((_e435 * _e438) * _e442) * _e446);
let _e449 = s2_[0u];
let _e450 = s2_;
param_88 = _e450;
let _e451 = s0_;
param_89 = _e451;
let _e452 = pdUnder((&param_88), (&param_89));
let _e454 = s2_;
param_90 = _e454;
let _e455 = s1_;
param_91 = _e455;
let _e456 = pdUnder((&param_90), (&param_91));
let _e458 = s2_;
param_92 = _e458;
let _e459 = s3_;
param_93 = _e459;
let _e460 = pdUnder((&param_92), (&param_93));
v2_ = (((_e449 * _e452) * _e456) * _e460);
let _e463 = s3_[0u];
let _e464 = s3_;
param_94 = _e464;
let _e465 = s0_;
param_95 = _e465;
let _e466 = pdUnder((&param_94), (&param_95));
let _e468 = s3_;
param_96 = _e468;
let _e469 = s1_;
param_97 = _e469;
let _e470 = pdUnder((&param_96), (&param_97));
let _e472 = s3_;
param_98 = _e472;
let _e473 = s2_;
param_99 = _e473;
let _e474 = pdUnder((&param_98), (&param_99));
v3_ = (((_e463 * _e466) * _e470) * _e474);
let _e476 = (*detail);
k0_ = _e476;
let _e477 = (*detail);
k1_ = _e477;
let _e478 = (*detail);
k2_ = _e478;
let _e479 = (*detail);
k3_ = _e479;
let _e480 = (*solid);
if _e480 {
let _e481 = v0_;
if (_e481 > 0f) {
let _e483 = m0_;
param_100 = _e483;
let _e484 = off_2;
param_101 = _e484;
let _e485 = (*size_2);
param_102 = _e485;
let _e486 = dir_2;
param_103 = _e486;
let _e487 = pdToUv((&param_100), (&param_101), (&param_102), (&param_103));
param_104 = _e487;
let _e488 = pdFold((&param_104));
param_105 = _e488;
let _e489 = getToColor((&param_105));
k0_ = _e489;
}
let _e490 = v1_;
if (_e490 > 0f) {
let _e492 = m1_;
param_106 = _e492;
let _e493 = off_2;
param_107 = _e493;
let _e494 = (*size_2);
param_108 = _e494;
let _e495 = dir_2;
param_109 = _e495;
let _e496 = pdToUv((&param_106), (&param_107), (&param_108), (&param_109));
param_110 = _e496;
let _e497 = pdFold((&param_110));
param_111 = _e497;
let _e498 = getToColor((&param_111));
k1_ = _e498;
}
let _e499 = v2_;
if (_e499 > 0f) {
let _e501 = m2_;
param_112 = _e501;
let _e502 = off_2;
param_113 = _e502;
let _e503 = (*size_2);
param_114 = _e503;
let _e504 = dir_2;
param_115 = _e504;
let _e505 = pdToUv((&param_112), (&param_113), (&param_114), (&param_115));
param_116 = _e505;
let _e506 = pdFold((&param_116));
param_117 = _e506;
let _e507 = getToColor((&param_117));
k2_ = _e507;
}
let _e508 = v3_;
if (_e508 > 0f) {
let _e510 = m3_;
param_118 = _e510;
let _e511 = off_2;
param_119 = _e511;
let _e512 = (*size_2);
param_120 = _e512;
let _e513 = dir_2;
param_121 = _e513;
let _e514 = pdToUv((&param_118), (&param_119), (&param_120), (&param_121));
param_122 = _e514;
let _e515 = pdFold((&param_122));
param_123 = _e515;
let _e516 = getToColor((&param_123));
k3_ = _e516;
}
}
let _e518 = uniforms.impasto;
let _e519 = (*solid);
let _e523 = nsh.progress;
relief = ((_e518 * select(0.12f, 0.18f, _e519)) * (1f - smoothstep(0.7f, 0.95f, _e523)));
let _e527 = relief;
let _e529 = s0_[1u];
let _e531 = s0_[3u];
let _e537 = k0_;
let _e539 = (_e537.xyz * (1f + (_e527 * (_e529 + (0.5f * (_e531 - 0.5f))))));
k0_[0u] = _e539.x;
k0_[1u] = _e539.y;
k0_[2u] = _e539.z;
let _e546 = relief;
let _e548 = s1_[1u];
let _e550 = s1_[3u];
let _e556 = k1_;
let _e558 = (_e556.xyz * (1f + (_e546 * (_e548 + (0.5f * (_e550 - 0.5f))))));
k1_[0u] = _e558.x;
k1_[1u] = _e558.y;
k1_[2u] = _e558.z;
let _e565 = relief;
let _e567 = s2_[1u];
let _e569 = s2_[3u];
let _e575 = k2_;
let _e577 = (_e575.xyz * (1f + (_e565 * (_e567 + (0.5f * (_e569 - 0.5f))))));
k2_[0u] = _e577.x;
k2_[1u] = _e577.y;
k2_[2u] = _e577.z;
let _e584 = relief;
let _e586 = s3_[1u];
let _e588 = s3_[3u];
let _e594 = k3_;
let _e596 = (_e594.xyz * (1f + (_e584 * (_e586 + (0.5f * (_e588 - 0.5f))))));
k3_[0u] = _e596.x;
k3_[1u] = _e596.y;
k3_[2u] = _e596.z;
let _e603 = v0_;
let _e604 = v1_;
let _e606 = v2_;
let _e608 = v3_;
vis = (((_e603 + _e604) + _e606) + _e608);
let _e610 = (*left);
let _e611 = k0_;
let _e612 = v0_;
let _e614 = k1_;
let _e615 = v1_;
let _e618 = k2_;
let _e619 = v2_;
let _e622 = k3_;
let _e623 = v3_;
let _e627 = (*acc);
(*acc) = (_e627 + (((((_e611 * _e612) + (_e614 * _e615)) + (_e618 * _e619)) + (_e622 * _e623)) * _e610));
let _e629 = vis;
let _e631 = (*left);
(*left) = (_e631 * (1f - _e629));
return;
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var q_2: vec2<f32>;
var to: vec4<f32>;
var param_124: vec2<f32>;
var sz: f32;
var th_1: f32;
var x_1: f32;
var col: vec4<f32>;
var left_1: f32;
var param_125: vec4<f32>;
var param_126: f32;
var param_127: vec2<f32>;
var param_128: f32;
var param_129: f32;
var param_130: f32;
var param_131: f32;
var param_132: f32;
var param_133: f32;
var param_134: bool;
var param_135: vec4<f32>;
var param_136: vec4<f32>;
var param_137: f32;
var param_138: vec2<f32>;
var param_139: f32;
var param_140: f32;
var param_141: f32;
var param_142: f32;
var param_143: f32;
var param_144: f32;
var param_145: bool;
var param_146: vec4<f32>;
var param_147: vec4<f32>;
var param_148: f32;
var param_149: vec2<f32>;
var param_150: f32;
var param_151: f32;
var param_152: f32;
var param_153: f32;
var param_154: f32;
var param_155: f32;
var param_156: bool;
var param_157: vec4<f32>;
var param_158: vec4<f32>;
var param_159: f32;
var param_160: vec2<f32>;
var param_161: f32;
var param_162: f32;
var param_163: f32;
var param_164: f32;
var param_165: f32;
var param_166: f32;
var param_167: bool;
var param_168: vec4<f32>;
var param_169: vec4<f32>;
var param_170: f32;
var param_171: vec2<f32>;
var param_172: f32;
var param_173: f32;
var param_174: f32;
var param_175: f32;
var param_176: f32;
var param_177: f32;
var param_178: bool;
var param_179: vec4<f32>;
var param_180: vec2<f32>;
let _e153 = (*uv_2);
let _e157 = (nsh.size.x / nsh.size.y);
q_2 = ((_e153 - vec2(0.5f)) * vec2<f32>(_e157, 1f));
let _e160 = (*uv_2);
param_124 = _e160;
let _e161 = getToColor((&param_124));
to = _e161;
let _e163 = uniforms.brushSize;
sz = _e163;
let _e165 = uniforms.angle;
th_1 = ((_e165 * 3.1415927f) / 180f);
let _e169 = uniforms.crossing;
x_1 = (_e169 * 0.6f);
col = vec4<f32>(0f, 0f, 0f, 0f);
left_1 = 1f;
let _e171 = sz;
let _e173 = th_1;
let _e174 = x_1;
let _e177 = col;
param_125 = _e177;
let _e178 = left_1;
param_126 = _e178;
let _e179 = q_2;
param_127 = _e179;
param_128 = (_e171 * 0.2f);
param_129 = 4f;
param_130 = (_e173 - (_e174 * 0.3f));
param_131 = 0.68f;
param_132 = 0.2f;
param_133 = 0.08f;
param_134 = false;
let _e180 = to;
param_135 = _e180;
pdLayer((&param_125), (&param_126), (&param_127), (&param_128), (&param_129), (&param_130), (&param_131), (&param_132), (&param_133), (&param_134), (&param_135));
let _e181 = param_125;
col = _e181;
let _e182 = param_126;
left_1 = _e182;
let _e183 = sz;
let _e185 = th_1;
let _e186 = x_1;
let _e189 = col;
param_136 = _e189;
let _e190 = left_1;
param_137 = _e190;
let _e191 = q_2;
param_138 = _e191;
param_139 = (_e183 * 0.22f);
param_140 = 3f;
param_141 = (_e185 + (_e186 * 0.4f));
param_142 = 0.56f;
param_143 = 0.22f;
param_144 = 0.08f;
param_145 = false;
let _e192 = to;
param_146 = _e192;
pdLayer((&param_136), (&param_137), (&param_138), (&param_139), (&param_140), (&param_141), (&param_142), (&param_143), (&param_144), (&param_145), (&param_146));
let _e193 = param_136;
col = _e193;
let _e194 = param_137;
left_1 = _e194;
let _e195 = sz;
let _e197 = th_1;
let _e198 = x_1;
let _e201 = col;
param_147 = _e201;
let _e202 = left_1;
param_148 = _e202;
let _e203 = q_2;
param_149 = _e203;
param_150 = (_e195 * 0.36f);
param_151 = 2f;
param_152 = (_e197 - (_e198 * 0.7f));
param_153 = 0.38f;
param_154 = 0.26f;
param_155 = 0.09f;
param_156 = true;
let _e204 = to;
param_157 = _e204;
pdLayer((&param_147), (&param_148), (&param_149), (&param_150), (&param_151), (&param_152), (&param_153), (&param_154), (&param_155), (&param_156), (&param_157));
let _e205 = param_147;
col = _e205;
let _e206 = param_148;
left_1 = _e206;
let _e207 = sz;
let _e209 = th_1;
let _e210 = x_1;
let _e212 = col;
param_158 = _e212;
let _e213 = left_1;
param_159 = _e213;
let _e214 = q_2;
param_160 = _e214;
param_161 = (_e207 * 0.6f);
param_162 = 1f;
param_163 = (_e209 + _e210);
param_164 = 0.2f;
param_165 = 0.28f;
param_166 = 0.1f;
param_167 = true;
let _e215 = to;
param_168 = _e215;
pdLayer((&param_158), (&param_159), (&param_160), (&param_161), (&param_162), (&param_163), (&param_164), (&param_165), (&param_166), (&param_167), (&param_168));
let _e216 = param_158;
col = _e216;
let _e217 = param_159;
left_1 = _e217;
let _e218 = col;
param_169 = _e218;
let _e219 = left_1;
param_170 = _e219;
let _e220 = q_2;
param_171 = _e220;
let _e221 = sz;
param_172 = _e221;
param_173 = 0f;
let _e222 = th_1;
param_174 = _e222;
param_175 = 0f;
param_176 = 0.3f;
param_177 = 0.12f;
param_178 = true;
let _e223 = to;
param_179 = _e223;
pdLayer((&param_169), (&param_170), (&param_171), (&param_172), (&param_173), (&param_174), (&param_175), (&param_176), (&param_177), (&param_178), (&param_179));
let _e224 = param_169;
col = _e224;
let _e225 = param_170;
left_1 = _e225;
let _e226 = left_1;
let _e227 = (*uv_2);
param_180 = _e227;
let _e228 = getFromColor((&param_180));
let _e230 = col;
col = (_e230 + (_e228 * _e226));
let _e232 = col;
let _e233 = to;
let _e235 = nsh.progress;
col = mix(_e232, _e233, vec4(smoothstep(0.92f, 1f, _e235)));
let _e239 = col;
return clamp(_e239, vec4(0f), vec4(1f));
}
`,
  },
  PaperFold: {
    author: "gre",
    licence: "MIT",
    params: {
      direction: { kind: "vector", value: [1, 0.5] },
      tilt: { kind: "number", value: 0.6, min: 0, max: 1 },
      shading: { kind: "number", value: 0.6, min: 0, max: 1 },
      paper: { kind: "color", value: [0.95, 0.94, 0.9, 1] },
    },
    source: `// PaperFold — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/PaperFold.glsl
// Author: gre
// License: MIT
// Description: The outgoing image is a sheet of paper that folds in half in 3D along a vertical crease, then in half again along a horizontal one, its lit and shaded faces turning to show the back of the paper, and the small folded packet flies off the frame, leaving its shadow on the incoming image underneath
struct Uniforms {
direction: vec2<f32>,
tilt: f32,
shading: f32,
paper: vec4<f32>,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e52 = (*uv)[0u];
let _e54 = (*uv)[1u];
let _e57 = gl_from(vec2<f32>(_e52, (1f - _e54)));
return _e57;
}
fn front(st: ptr<function, vec2<f32>>) -> vec4<f32> {
var param: vec2<f32>;
let _e52 = (*st);
let _e54 = (nsh.size.x / nsh.size.y);
param = (_e52 / vec2<f32>(_e54, 1f));
let _e57 = getFromColor((&param));
return _e57;
}
fn back(st_1: ptr<function, vec2<f32>>) -> vec4<f32> {
var c: vec4<f32>;
var param_1: vec2<f32>;
let _e53 = (*st_1);
param_1 = _e53;
let _e54 = front((&param_1));
c = _e54;
let _e56 = uniforms.paper;
let _e58 = c;
let _e61 = mix(_e56.xyz, _e58.xyz, vec3(0.1f));
let _e63 = c[3u];
let _e66 = uniforms.paper[3u];
return vec4<f32>(_e61.x, _e61.y, _e61.z, (_e63 * _e66));
}
fn hitFlap(o: ptr<function, vec3<f32>>, v: ptr<function, vec3<f32>>, h: ptr<function, f32>, n: ptr<function, vec3<f32>>, along: ptr<function, vec3<f32>>) -> vec3<f32> {
var den: f32;
var hinge: vec3<f32>;
var t: f32;
var q: vec3<f32>;
let _e59 = (*n);
let _e60 = (*v);
den = dot(_e59, _e60);
let _e62 = den;
if (abs(_e62) < 0.00001f) {
return vec3<f32>(-1f, 0f, 0f);
}
let _e65 = (*h);
hinge = vec3<f32>(_e65, 0f, 0f);
let _e67 = (*n);
let _e68 = hinge;
let _e69 = (*o);
let _e72 = den;
t = (dot(_e67, (_e68 - _e69)) / _e72);
let _e74 = (*o);
let _e75 = t;
let _e76 = (*v);
q = (_e74 + (_e76 * _e75));
let _e79 = t;
let _e80 = q;
let _e81 = hinge;
let _e83 = (*along);
let _e86 = q[1u];
return vec3<f32>(_e79, dot((_e80 - _e81), _e83), _e86);
}
fn topFace(st_2: ptr<function, vec2<f32>>, second: ptr<function, bool>) -> vec4<f32> {
var local: vec4<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
let _e55 = (*second);
if _e55 {
let _e57 = (nsh.size.x / nsh.size.y);
let _e59 = (*st_2)[0u];
let _e62 = (*st_2)[1u];
param_2 = vec2<f32>((_e57 - _e59), _e62);
let _e64 = back((&param_2));
local = _e64;
} else {
let _e65 = (*st_2);
param_3 = _e65;
let _e66 = front((&param_3));
local = _e66;
}
let _e67 = local;
return _e67;
}
fn inside(p: ptr<function, vec2<f32>>, h_1: ptr<function, f32>, k: ptr<function, f32>) -> f32 {
let _e54 = (*p)[0u];
let _e55 = (*h_1);
let _e57 = (*p)[0u];
let _e61 = (*p)[1u];
let _e62 = (*k);
let _e64 = (*p)[1u];
return min(min(_e54, (_e55 - _e57)), min(_e61, (_e62 - _e64)));
}
fn shadowAt(q_1: ptr<function, vec3<f32>>, l: ptr<function, vec3<f32>>, h_2: ptr<function, f32>, k_1: ptr<function, f32>, n_1: ptr<function, vec3<f32>>, along_1: ptr<function, vec3<f32>>) -> f32 {
var sh: f32;
var soft: f32;
var param_4: vec2<f32>;
var param_5: f32;
var param_6: f32;
var hit: vec3<f32>;
var param_7: vec3<f32>;
var param_8: vec3<f32>;
var param_9: f32;
var param_10: vec3<f32>;
var param_11: vec3<f32>;
var height: f32;
var soft_1: f32;
var param_12: vec2<f32>;
var param_13: f32;
var param_14: f32;
sh = 0f;
let _e73 = (*q_1)[2u];
if (_e73 < -0.0001f) {
let _e76 = (*q_1)[2u];
soft = (0.004f - (0.4f * _e76));
let _e79 = soft;
let _e81 = soft;
let _e82 = (*q_1);
let _e85 = (*q_1)[2u];
let _e87 = (*l)[2u];
let _e89 = (*l);
param_4 = (_e82.xy - (_e89.xy * (_e85 / _e87)));
let _e93 = (*h_2);
param_5 = _e93;
let _e94 = (*k_1);
param_6 = _e94;
let _e95 = inside((&param_4), (&param_5), (&param_6));
sh = smoothstep(-(_e79), _e81, _e95);
}
let _e97 = (*q_1);
param_7 = _e97;
let _e98 = (*l);
param_8 = _e98;
let _e99 = (*h_2);
param_9 = _e99;
let _e100 = (*n_1);
param_10 = _e100;
let _e101 = (*along_1);
param_11 = _e101;
let _e102 = hitFlap((&param_7), (&param_8), (&param_9), (&param_10), (&param_11));
hit = _e102;
let _e104 = hit[0u];
if (_e104 > 0f) {
let _e107 = hit[0u];
let _e109 = (*l)[2u];
height = (_e107 * _e109);
let _e111 = height;
soft_1 = (0.004f + (0.3f * _e111));
let _e114 = sh;
let _e116 = (*n_1)[0u];
let _e119 = (*n_1)[0u];
let _e122 = soft_1;
let _e124 = soft_1;
let _e125 = hit;
param_12 = _e125.yz;
let _e127 = (*h_2);
param_13 = _e127;
let _e128 = (*k_1);
param_14 = _e128;
let _e129 = inside((&param_12), (&param_13), (&param_14));
let _e132 = height;
sh = max(_e114, ((min(((4f * _e116) * _e119), 1f) * smoothstep(-(_e122), _e124, _e129)) / (1f + (3f * _e132))));
}
let _e137 = sh;
return _e137;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e52 = (*uv_1)[0u];
let _e54 = (*uv_1)[1u];
let _e57 = gl_to(vec2<f32>(_e52, (1f - _e54)));
return _e57;
}
fn toSheet(v_1: ptr<function, vec3<f32>>, yaw: ptr<function, vec2<f32>>, pitch: ptr<function, vec2<f32>>, spin: ptr<function, vec2<f32>>) -> vec3<f32> {
let _e55 = (*yaw)[0u];
let _e57 = (*v_1)[0u];
let _e60 = (*yaw)[1u];
let _e62 = (*v_1)[2u];
let _e66 = (*v_1)[1u];
let _e68 = (*yaw)[0u];
let _e70 = (*v_1)[2u];
let _e73 = (*yaw)[1u];
let _e75 = (*v_1)[0u];
(*v_1) = vec3<f32>(((_e55 * _e57) + (_e60 * _e62)), _e66, ((_e68 * _e70) - (_e73 * _e75)));
let _e80 = (*v_1)[0u];
let _e82 = (*pitch)[0u];
let _e84 = (*v_1)[1u];
let _e87 = (*pitch)[1u];
let _e89 = (*v_1)[2u];
let _e93 = (*pitch)[0u];
let _e95 = (*v_1)[2u];
let _e98 = (*pitch)[1u];
let _e100 = (*v_1)[1u];
(*v_1) = vec3<f32>(_e80, ((_e82 * _e84) + (_e87 * _e89)), ((_e93 * _e95) - (_e98 * _e100)));
let _e105 = (*spin)[0u];
let _e107 = (*v_1)[0u];
let _e110 = (*spin)[1u];
let _e112 = (*v_1)[1u];
let _e116 = (*spin)[0u];
let _e118 = (*v_1)[1u];
let _e121 = (*spin)[1u];
let _e123 = (*v_1)[0u];
let _e127 = (*v_1)[2u];
return vec3<f32>(((_e105 * _e107) + (_e110 * _e112)), ((_e116 * _e118) - (_e121 * _e123)), _e127);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var w: f32;
var shade: f32;
var s: f32;
var second_1: bool;
var x: f32;
var local_1: f32;
var a: f32;
var f: f32;
var turn: f32;
var yaw_1: vec2<f32>;
var pitch_1: vec2<f32>;
var dist: f32;
var recede: f32;
var dir: vec2<f32>;
var local_2: vec2<f32>;
var c_1: vec2<f32>;
var reach: f32;
var lift: f32;
var turned: f32;
var spin_1: vec2<f32>;
var center: vec3<f32>;
var eye: vec3<f32>;
var e: vec3<f32>;
var param_15: vec3<f32>;
var param_16: vec2<f32>;
var param_17: vec2<f32>;
var param_18: vec2<f32>;
var d: vec3<f32>;
var param_19: vec3<f32>;
var param_20: vec2<f32>;
var param_21: vec2<f32>;
var param_22: vec2<f32>;
var l_1: vec3<f32>;
var param_23: vec3<f32>;
var param_24: vec2<f32>;
var param_25: vec2<f32>;
var param_26: vec2<f32>;
var h_3: f32;
var local_3: f32;
var k_2: f32;
var local_4: f32;
var creased: f32;
var n_2: vec3<f32>;
var along_2: vec3<f32>;
var col: vec4<f32>;
var param_27: vec2<f32>;
var g: vec3<f32>;
var param_28: vec3<f32>;
var param_29: vec3<f32>;
var param_30: f32;
var param_31: f32;
var param_32: vec3<f32>;
var param_33: vec3<f32>;
var t_1: f32;
var local_5: f32;
var p_1: vec3<f32>;
var m: f32;
var param_34: vec2<f32>;
var param_35: f32;
var param_36: f32;
var img: vec4<f32>;
var local_6: vec2<f32>;
var param_37: vec2<f32>;
var param_38: bool;
var sh_1: f32;
var param_39: vec3<f32>;
var param_40: vec3<f32>;
var param_41: f32;
var param_42: f32;
var param_43: vec3<f32>;
var param_44: vec3<f32>;
var hit_1: vec3<f32>;
var param_45: vec3<f32>;
var param_46: vec3<f32>;
var param_47: f32;
var param_48: vec3<f32>;
var param_49: vec3<f32>;
var r: f32;
var dr: f32;
var fore: f32;
var mf: f32;
var up: bool;
var st_3: vec2<f32>;
var img_1: vec4<f32>;
var local_7: vec4<f32>;
var param_50: vec2<f32>;
var param_51: bool;
var param_52: vec2<f32>;
var lit: f32;
var local_8: vec3<f32>;
let _e142 = (nsh.size.x / nsh.size.y);
w = _e142;
let _e144 = uniforms.shading;
shade = clamp(_e144, 0f, 1f);
let _e147 = nsh.progress;
s = (2f * smoothstep(0f, 0.62f, _e147));
let _e150 = s;
second_1 = (_e150 > 1f);
let _e152 = second_1;
if _e152 {
let _e153 = s;
local_1 = (_e153 - 1f);
} else {
let _e155 = s;
local_1 = _e155;
}
let _e156 = local_1;
x = _e156;
let _e157 = x;
let _e158 = x;
let _e159 = x;
let _e161 = x;
a = (3.1415927f * mix(_e157, ((_e158 * _e159) * (3f - (2f * _e161))), 0.6f));
let _e168 = nsh.progress;
f = clamp(((_e168 - 0.5f) / 0.47f), 0f, 1f);
let _e173 = uniforms.tilt;
let _e176 = nsh.progress;
let _e179 = nsh.progress;
turn = (clamp(_e173, 0f, 1f) * (smoothstep(0f, 0.25f, _e176) - smoothstep(0.4f, 0.8f, _e179)));
let _e183 = turn;
let _e186 = turn;
yaw_1 = vec2<f32>(cos((0.45f * _e183)), sin((0.45f * _e186)));
let _e190 = turn;
let _e193 = turn;
pitch_1 = vec2<f32>(cos((0.55f * _e190)), -(sin((0.55f * _e193))));
let _e198 = w;
dist = (2.5f * max(_e198, 1f));
let _e201 = dist;
let _e203 = turn;
recede = ((_e201 * 0.35f) * _e203);
let _e206 = uniforms.direction;
if (length(_e206) > 0f) {
let _e210 = uniforms.direction;
local_2 = normalize(_e210);
} else {
local_2 = vec2<f32>(1f, 0f);
}
let _e212 = local_2;
dir = _e212;
let _e213 = w;
let _e215 = w;
let _e217 = s;
let _e221 = s;
c_1 = vec2<f32>(((0.5f * _e213) - ((0.25f * _e215) * min(_e217, 1f))), (0.5f - (0.25f * max((_e221 - 1f), 0f))));
let _e228 = dir[0u];
let _e230 = w;
let _e233 = dir[1u];
let _e237 = w;
reach = (((0.5f * ((abs(_e228) * _e230) + abs(_e233))) + length(vec2<f32>((0.25f * _e237), 0.25f))) + 0.4f);
let _e243 = f;
lift = (0.3f * smoothstep(0f, 0.5f, _e243));
let _e247 = dir[0u];
let _e250 = f;
let _e252 = f;
turned = ((select(-0.7f, 0.7f, (_e247 < 0f)) * _e250) * _e252);
let _e254 = turned;
let _e256 = turned;
spin_1 = vec2<f32>(cos(_e254), sin(_e256));
let _e259 = w;
let _e262 = dir;
let _e263 = reach;
let _e265 = f;
let _e267 = f;
let _e269 = (vec2<f32>((0.5f * _e259), 0.5f) + (((_e262 * _e263) * _e265) * _e267));
let _e270 = recede;
center = vec3<f32>(_e269.x, _e269.y, -(_e270));
let _e275 = w;
let _e277 = dist;
eye = vec3<f32>((0.5f * _e275), 0.5f, _e277);
let _e279 = eye;
let _e280 = center;
param_15 = (_e279 - _e280);
let _e282 = yaw_1;
param_16 = _e282;
let _e283 = pitch_1;
param_17 = _e283;
let _e284 = spin_1;
param_18 = _e284;
let _e285 = toSheet((&param_15), (&param_16), (&param_17), (&param_18));
let _e286 = c_1;
e = (_e285 + vec3<f32>(_e286.x, _e286.y, 0f));
let _e292 = (*uv_2)[0u];
let _e293 = w;
let _e296 = (*uv_2)[1u];
let _e298 = eye;
param_19 = (vec3<f32>((_e292 * _e293), _e296, 0f) - _e298);
let _e300 = yaw_1;
param_20 = _e300;
let _e301 = pitch_1;
param_21 = _e301;
let _e302 = spin_1;
param_22 = _e302;
let _e303 = toSheet((&param_19), (&param_20), (&param_21), (&param_22));
d = _e303;
param_23 = vec3<f32>(-0.3995f, 0.4494f, 0.799f);
let _e304 = yaw_1;
param_24 = _e304;
let _e305 = pitch_1;
param_25 = _e305;
let _e306 = spin_1;
param_26 = _e306;
let _e307 = toSheet((&param_23), (&param_24), (&param_25), (&param_26));
l_1 = _e307;
let _e308 = second_1;
if _e308 {
let _e309 = e;
let _e310 = _e309.yx;
e[0u] = _e310.x;
e[1u] = _e310.y;
let _e315 = d;
let _e316 = _e315.yx;
d[0u] = _e316.x;
d[1u] = _e316.y;
let _e321 = l_1;
let _e322 = _e321.yx;
l_1[0u] = _e322.x;
l_1[1u] = _e322.y;
}
let _e327 = second_1;
if _e327 {
local_3 = 0.5f;
} else {
let _e328 = w;
local_3 = (0.5f * _e328);
}
let _e330 = local_3;
h_3 = _e330;
let _e331 = second_1;
if _e331 {
let _e332 = w;
local_4 = (0.5f * _e332);
} else {
local_4 = 1f;
}
let _e334 = local_4;
k_2 = _e334;
let _e335 = a;
creased = sin(_e335);
let _e337 = creased;
let _e339 = a;
n_2 = vec3<f32>(-(_e337), 0f, cos(_e339));
let _e342 = a;
let _e344 = creased;
along_2 = vec3<f32>(cos(_e342), 0f, _e344);
let _e346 = (*uv_2);
param_27 = _e346;
let _e347 = getToColor((&param_27));
col = _e347;
let _e349 = d[2u];
if (_e349 < 0f) {
let _e351 = e;
let _e352 = d;
let _e354 = e[2u];
let _e355 = lift;
let _e359 = d[2u];
g = (_e351 + ((_e352 * (_e354 + _e355)) / vec3(-(_e359))));
let _e364 = shade;
let _e366 = f;
let _e367 = f;
let _e371 = g;
param_28 = _e371;
let _e372 = l_1;
param_29 = _e372;
let _e373 = h_3;
param_30 = _e373;
let _e374 = k_2;
param_31 = _e374;
let _e375 = n_2;
param_32 = _e375;
let _e376 = along_2;
param_33 = _e376;
let _e377 = shadowAt((&param_28), (&param_29), (&param_30), (&param_31), (&param_32), (&param_33));
let _e380 = col;
let _e382 = (_e380.xyz * (1f - (((0.7f * _e364) * (1f - (_e366 * _e367))) * _e377)));
col[0u] = _e382.x;
col[1u] = _e382.y;
col[2u] = _e382.z;
}
let _e390 = d[2u];
if (_e390 < 0f) {
let _e393 = e[2u];
let _e395 = d[2u];
local_5 = (_e393 / -(_e395));
} else {
local_5 = -1f;
}
let _e398 = local_5;
t_1 = _e398;
let _e399 = e;
let _e400 = t_1;
let _e401 = d;
p_1 = (_e399 + (_e401 * _e400));
let _e404 = p_1;
param_34 = _e404.xy;
let _e406 = h_3;
param_35 = _e406;
let _e407 = k_2;
param_36 = _e407;
let _e408 = inside((&param_34), (&param_35), (&param_36));
let _e409 = t_1;
m = clamp(((_e408 / (0.0015f * _e409)) + 1f), 0f, 1f);
let _e414 = t_1;
let _e416 = m;
if ((_e414 > 0f) && (_e416 > 0f)) {
let _e419 = second_1;
if _e419 {
let _e420 = p_1;
local_6 = _e420.yx;
} else {
let _e422 = p_1;
local_6 = _e422.xy;
}
let _e424 = local_6;
param_37 = _e424;
let _e425 = second_1;
param_38 = _e425;
let _e426 = topFace((&param_37), (&param_38));
img = _e426;
let _e427 = p_1;
param_39 = _e427;
let _e428 = l_1;
param_40 = _e428;
let _e429 = h_3;
param_41 = _e429;
let _e430 = k_2;
param_42 = _e430;
let _e431 = n_2;
param_43 = _e431;
let _e432 = along_2;
param_44 = _e432;
let _e433 = shadowAt((&param_39), (&param_40), (&param_41), (&param_42), (&param_43), (&param_44));
sh_1 = _e433;
let _e434 = shade;
let _e436 = sh_1;
let _e439 = shade;
let _e441 = creased;
let _e443 = h_3;
let _e445 = p_1[0u];
let _e454 = img;
let _e456 = (_e454.xyz * ((1f - ((0.7f * _e434) * _e436)) * (1f - (((0.5f * _e439) * _e441) * exp((-(abs((_e443 - _e445))) / 0.02f))))));
img[0u] = _e456.x;
img[1u] = _e456.y;
img[2u] = _e456.z;
let _e463 = col;
let _e464 = img;
let _e465 = m;
col = mix(_e463, _e464, vec4(_e465));
}
let _e468 = e;
param_45 = _e468;
let _e469 = d;
param_46 = _e469;
let _e470 = h_3;
param_47 = _e470;
let _e471 = n_2;
param_48 = _e471;
let _e472 = along_2;
param_49 = _e472;
let _e473 = hitFlap((&param_45), (&param_46), (&param_47), (&param_48), (&param_49));
hit_1 = _e473;
let _e475 = hit_1[0u];
if (_e475 > 0f) {
let _e478 = hit_1[1u];
r = _e478;
let _e479 = along_2;
let _e480 = d;
dr = dot(_e479, normalize(_e480));
let _e483 = dr;
let _e484 = dr;
fore = sqrt(max((1f - (_e483 * _e484)), 0.0025f));
let _e489 = r;
let _e490 = h_3;
let _e491 = r;
let _e494 = fore;
let _e497 = hit_1[2u];
let _e498 = k_2;
let _e500 = hit_1[2u];
let _e505 = hit_1[0u];
mf = clamp(((min((min(_e489, (_e490 - _e491)) * _e494), min(_e497, (_e498 - _e500))) / (0.0015f * _e505)) + 1f), 0f, 1f);
let _e510 = mf;
if (_e510 > 0f) {
let _e512 = n_2;
let _e513 = e;
let _e514 = h_3;
up = (dot(_e512, (_e513 - vec3<f32>(_e514, 0f, 0f))) > 0f);
let _e519 = h_3;
let _e520 = r;
let _e523 = hit_1[2u];
st_3 = vec2<f32>((_e519 + _e520), _e523);
let _e525 = second_1;
if _e525 {
let _e526 = st_3;
st_3 = _e526.yx;
}
let _e528 = up;
if _e528 {
let _e529 = st_3;
param_50 = _e529;
let _e530 = second_1;
param_51 = _e530;
let _e531 = topFace((&param_50), (&param_51));
local_7 = _e531;
} else {
let _e532 = st_3;
param_52 = _e532;
let _e533 = back((&param_52));
local_7 = _e533;
}
let _e534 = local_7;
img_1 = _e534;
let _e535 = up;
if _e535 {
let _e536 = n_2;
local_8 = _e536;
} else {
let _e537 = n_2;
local_8 = -(_e537);
}
let _e539 = local_8;
let _e540 = l_1;
let _e543 = l_1[2u];
lit = (dot(_e539, _e540) - _e543);
let _e545 = shade;
let _e547 = lit;
let _e551 = shade;
let _e553 = creased;
let _e555 = r;
let _e563 = img_1;
let _e565 = (_e563.xyz * (max((1f + ((0.6f * _e545) * _e547)), 0f) * (1f - (((0.5f * _e551) * _e553) * exp((-(abs(_e555)) / 0.02f))))));
img_1[0u] = _e565.x;
img_1[1u] = _e565.y;
img_1[2u] = _e565.z;
let _e572 = col;
let _e573 = img_1;
let _e574 = mf;
col = mix(_e572, _e573, vec4(_e574));
}
}
let _e577 = col;
return _e577;
}
`,
  },
  PaperPlane: {
    author: "gre",
    licence: "MIT",
    params: {
      shading: { kind: "number", value: 0.5, min: 0, max: 1 },
      paper: { kind: "color", value: [0.96, 0.95, 0.91, 1] },
    },
    source: `// PaperPlane — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/PaperPlane.glsl
// Author: gre
// License: MIT
// Description: The outgoing image is folded into a paper plane: its two left corners fold back to the middle, it folds in half behind itself, the wings fold out, and the plane banks and glides away into the distance over the incoming image
struct Uniforms {
shading: f32,
paper: vec4<f32>,
}
var<private> hu: vec2<f32>;
var<private> af: f32;
var<private> ah: f32;
var<private> aw: f32;
var<private> W: f32;
var<private> roll: f32;
var<private> yaw: f32;
var<private> shift: vec3<f32>;
var<private> portrait: bool;
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e77 = (*uv)[0u];
let _e79 = (*uv)[1u];
let _e82 = gl_from(vec2<f32>(_e77, (1f - _e79)));
return _e82;
}
fn shadeFace(s: ptr<function, vec2<f32>>, n: ptr<function, vec3<f32>>, front: ptr<function, bool>) -> vec4<f32> {
var lit: f32;
var t: vec2<f32>;
var c: vec4<f32>;
var local: vec4<f32>;
var local_1: vec2<f32>;
var param: vec2<f32>;
var local_2: f32;
let _e85 = (*n);
lit = clamp(dot(_e85, vec3<f32>(-0.36f, 0.48f, 0.8f)), 0f, 1f);
let _e89 = (*s)[0u];
let _e90 = W;
let _e93 = (*s)[1u];
t = vec2<f32>((_e89 / _e90), (_e93 + 0.5f));
let _e96 = (*front);
if _e96 {
let _e97 = portrait;
if _e97 {
let _e99 = t[1u];
let _e101 = t[0u];
local_1 = vec2<f32>(_e99, (1f - _e101));
} else {
let _e104 = t;
local_1 = _e104;
}
let _e105 = local_1;
param = _e105;
let _e106 = getFromColor((&param));
local = _e106;
} else {
let _e108 = uniforms.paper;
local = _e108;
}
let _e109 = local;
c = _e109;
let _e110 = lit;
if (_e110 < 0.8f) {
let _e113 = uniforms.shading;
let _e114 = lit;
local_2 = (1f - ((_e113 * (0.8f - _e114)) / 0.8f));
} else {
let _e120 = uniforms.shading;
let _e122 = lit;
local_2 = (1f + (((0.3f * _e120) * (_e122 - 0.8f)) / 0.2f));
}
let _e127 = local_2;
let _e128 = c;
let _e130 = (_e128.xyz * _e127);
c[0u] = _e130.x;
c[1u] = _e130.y;
c[2u] = _e130.z;
let _e137 = c;
return _e137;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e77 = (*uv_1)[0u];
let _e79 = (*uv_1)[1u];
let _e82 = gl_to(vec2<f32>(_e77, (1f - _e79)));
return _e82;
}
fn inside(s_1: ptr<function, vec2<f32>>, top: ptr<function, bool>, flap: ptr<function, bool>, wing: ptr<function, bool>) -> vec2<f32> {
var d: f32;
var m: vec2<f32>;
var local_3: f32;
var hinge: f32;
var f: vec2<f32>;
var local_4: vec2<f32>;
var n_1: f32;
var crease: f32;
var c_1: f32;
var local_5: f32;
var local_6: f32;
let _e91 = (*s_1)[0u];
let _e92 = W;
let _e94 = (*s_1)[0u];
let _e98 = (*s_1)[1u];
let _e101 = (*s_1)[1u];
d = min(min(_e91, (_e92 - _e94)), min((_e98 + 0.5f), (0.5f - _e101)));
let _e106 = (*s_1)[0u];
let _e107 = (*top);
if _e107 {
let _e109 = (*s_1)[1u];
local_3 = _e109;
} else {
let _e111 = (*s_1)[1u];
local_3 = -(_e111);
}
let _e113 = local_3;
m = vec2<f32>(_e106, _e113);
let _e116 = m[0u];
let _e118 = hu[1u];
let _e121 = m[1u];
let _e123 = hu[0u];
hinge = ((_e116 * _e118) - (_e121 * _e123));
let _e126 = (*flap);
if _e126 {
let _e127 = m;
let _e128 = hu;
let _e131 = hu;
let _e133 = m;
local_4 = ((_e131 * (2f * dot(_e127, _e128))) - _e133);
} else {
let _e135 = m;
local_4 = _e135;
}
let _e136 = local_4;
f = _e136;
n_1 = 0.9950372f;
let _e138 = f[0u];
let _e141 = f[1u];
let _e143 = n_1;
crease = (((0.1f * _e138) - _e141) * _e143);
let _e146 = m[1u];
let _e147 = (*flap);
if _e147 {
let _e148 = hinge;
local_5 = -(_e148);
} else {
let _e150 = hinge;
local_5 = _e150;
}
let _e151 = local_5;
let _e153 = (*wing);
if _e153 {
let _e154 = crease;
local_6 = -(_e154);
} else {
let _e156 = crease;
local_6 = _e156;
}
let _e157 = local_6;
c_1 = min(min(_e146, _e151), _e157);
let _e159 = (*flap);
let _e160 = af;
if (_e159 && (_e160 > 1.8849556f)) {
let _e163 = c_1;
let _e165 = f[1u];
c_1 = min(_e163, _e165);
}
let _e167 = d;
let _e168 = c_1;
return vec2<f32>(_e167, _e168);
}
fn rot(p: ptr<function, vec3<f32>>, a: ptr<function, vec3<f32>>, d_1: ptr<function, vec3<f32>>, ang: ptr<function, f32>) -> vec3<f32> {
var c_2: f32;
var s_2: f32;
let _e81 = (*a);
let _e82 = (*p);
(*p) = (_e82 - _e81);
let _e84 = (*ang);
c_2 = cos(_e84);
let _e86 = (*ang);
s_2 = sin(_e86);
let _e88 = (*a);
let _e89 = (*p);
let _e90 = c_2;
let _e93 = (*d_1);
let _e94 = (*p);
let _e96 = s_2;
let _e99 = (*d_1);
let _e100 = (*d_1);
let _e101 = (*p);
let _e104 = c_2;
return (((_e88 + (_e89 * _e90)) + (cross(_e93, _e94) * _e96)) + ((_e99 * dot(_e100, _e101)) * (1f - _e104)));
}
fn place(p_1: ptr<function, vec3<f32>>, top_1: ptr<function, bool>, flap_1: ptr<function, bool>, wing_1: ptr<function, bool>) -> vec3<f32> {
var local_7: f32;
var local_8: f32;
var param_1: vec3<f32>;
var param_2: vec3<f32>;
var param_3: vec3<f32>;
var param_4: f32;
var param_5: vec3<f32>;
var param_6: vec3<f32>;
var param_7: vec3<f32>;
var param_8: f32;
var local_9: f32;
var param_9: vec3<f32>;
var param_10: vec3<f32>;
var param_11: vec3<f32>;
var param_12: f32;
var pivot: vec3<f32>;
var param_13: vec3<f32>;
var param_14: vec3<f32>;
var param_15: vec3<f32>;
var param_16: f32;
var param_17: vec3<f32>;
var param_18: vec3<f32>;
var param_19: vec3<f32>;
var param_20: f32;
let _e103 = (*flap_1);
if _e103 {
let _e105 = hu[0u];
let _e106 = (*top_1);
if _e106 {
let _e108 = hu[1u];
local_7 = _e108;
} else {
let _e110 = hu[1u];
local_7 = -(_e110);
}
let _e112 = local_7;
let _e114 = (*top_1);
if _e114 {
let _e115 = af;
local_8 = -(_e115);
} else {
let _e117 = af;
local_8 = _e117;
}
let _e118 = (*p_1);
param_1 = _e118;
param_2 = vec3<f32>(0f, 0f, 0f);
param_3 = vec3<f32>(_e105, _e112, 0f);
let _e119 = local_8;
param_4 = _e119;
let _e120 = rot((&param_1), (&param_2), (&param_3), (&param_4));
(*p_1) = _e120;
}
let _e121 = (*top_1);
if !(_e121) {
let _e123 = (*p_1);
param_5 = _e123;
param_6 = vec3<f32>(0f, 0f, 0f);
param_7 = vec3<f32>(1f, 0f, 0f);
let _e124 = ah;
param_8 = _e124;
let _e125 = rot((&param_5), (&param_6), (&param_7), (&param_8));
(*p_1) = _e125;
}
let _e126 = (*wing_1);
if _e126 {
let _e127 = (*top_1);
if _e127 {
let _e128 = aw;
local_9 = _e128;
} else {
let _e129 = aw;
local_9 = -(_e129);
}
let _e131 = (*p_1);
param_9 = _e131;
param_10 = vec3<f32>(0f, 0f, 0f);
param_11 = vec3<f32>(0.9950372f, 0.09950372f, 0f);
let _e132 = local_9;
param_12 = _e132;
let _e133 = rot((&param_9), (&param_10), (&param_11), (&param_12));
(*p_1) = _e133;
}
let _e134 = W;
pivot = vec3<f32>((0.5f * _e134), 0.1f, 0f);
let _e137 = (*p_1);
param_13 = _e137;
let _e138 = pivot;
param_14 = _e138;
param_15 = vec3<f32>(1f, 0f, 0f);
let _e139 = roll;
param_16 = _e139;
let _e140 = rot((&param_13), (&param_14), (&param_15), (&param_16));
(*p_1) = _e140;
let _e141 = (*p_1);
param_17 = _e141;
let _e142 = pivot;
param_18 = _e142;
param_19 = vec3<f32>(0f, 0f, 1f);
let _e143 = yaw;
param_20 = _e143;
let _e144 = rot((&param_17), (&param_18), (&param_19), (&param_20));
(*p_1) = _e144;
let _e145 = (*p_1);
let _e146 = W;
let _e150 = shift;
return ((_e145 - vec3<f32>((0.5f * _e146), 0f, 0f)) + _e150);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var local_10: f32;
var st: vec2<f32>;
var local_11: vec2<f32>;
var p_2: f32;
var e1_: f32;
var e2_: f32;
var e3_: f32;
var e4_: f32;
var f_1: f32;
var i: i32;
var top_2: bool;
var flap_2: bool;
var wing_2: bool;
var O: array<vec3<f32>, 8>;
var param_21: vec3<f32>;
var param_22: bool;
var param_23: bool;
var param_24: bool;
var EX: array<vec3<f32>, 8>;
var param_25: vec3<f32>;
var param_26: bool;
var param_27: bool;
var param_28: bool;
var EY: array<vec3<f32>, 8>;
var param_29: vec3<f32>;
var param_30: bool;
var param_31: bool;
var param_32: bool;
var ro: vec3<f32>;
var rd: vec3<f32>;
var px: f32;
var t1_: f32;
var t2_: f32;
var k1_: f32;
var k2_: f32;
var s1_: vec2<f32>;
var s2_: vec2<f32>;
var n1_: vec3<f32>;
var n2_: vec3<f32>;
var a1_: f32;
var a2_: f32;
var f1_: bool;
var f2_: bool;
var i_1: i32;
var top_3: bool;
var flap_3: bool;
var wing_3: bool;
var n_2: vec3<f32>;
var den: f32;
var t_1: f32;
var q: vec3<f32>;
var s_3: vec2<f32>;
var dd: vec2<f32>;
var param_33: vec2<f32>;
var param_34: bool;
var param_35: bool;
var param_36: bool;
var d_2: f32;
var a_1: f32;
var nf: vec3<f32>;
var local_12: vec3<f32>;
var take: bool;
var local_13: bool;
var local_14: bool;
var take_1: bool;
var local_15: bool;
var local_16: bool;
var bg: vec4<f32>;
var param_37: vec2<f32>;
var g: vec3<f32>;
var sh: f32;
var i_2: i32;
var top_4: bool;
var flap_4: bool;
var wing_4: bool;
var n_3: vec3<f32>;
var den_1: f32;
var t_2: f32;
var q_1: vec3<f32>;
var dd_1: vec2<f32>;
var param_38: vec2<f32>;
var param_39: bool;
var param_40: bool;
var param_41: bool;
var w: f32;
var col: vec4<f32>;
var param_42: vec2<f32>;
var param_43: vec3<f32>;
var param_44: bool;
var param_45: vec2<f32>;
var param_46: vec3<f32>;
var param_47: bool;
var phi_739_: bool;
var phi_802_: bool;
var phi_812_: bool;
var phi_886_: bool;
var phi_896_: bool;
let _e169 = (nsh.size.x / nsh.size.y);
portrait = (_e169 < 1f);
let _e171 = portrait;
if _e171 {
let _e173 = (nsh.size.x / nsh.size.y);
local_10 = (1f / _e173);
} else {
let _e176 = (nsh.size.x / nsh.size.y);
local_10 = _e176;
}
let _e177 = local_10;
W = _e177;
let _e178 = portrait;
if _e178 {
let _e180 = (*uv_2)[1u];
let _e183 = (*uv_2)[0u];
local_11 = vec2<f32>((1f - _e180), _e183);
} else {
let _e185 = (*uv_2);
local_11 = _e185;
}
let _e186 = local_11;
st = _e186;
let _e187 = W;
hu = normalize(vec2<f32>((0.75f * _e187), 0.5f));
let _e192 = nsh.progress;
p_2 = _e192;
let _e193 = p_2;
e1_ = smoothstep(0f, 0.24f, _e193);
let _e195 = p_2;
e2_ = smoothstep(0.2f, 0.42f, _e195);
let _e197 = p_2;
e3_ = smoothstep(0.4f, 0.62f, _e197);
let _e199 = p_2;
e4_ = smoothstep(0.55f, 1f, _e199);
let _e201 = e1_;
af = ((3.1415927f * _e201) * 0.999f);
let _e204 = e2_;
ah = ((3.1415927f * _e204) * 0.999f);
let _e207 = e3_;
aw = (1.2566371f * _e207);
let _e209 = e3_;
let _e211 = e4_;
roll = ((-0.9f * _e209) + (0.35f * sin((3.1415927f * _e211))));
let _e216 = e3_;
let _e218 = e4_;
yaw = ((-0.25f * _e216) - (0.2f * _e218));
let _e221 = e4_;
let _e222 = e4_;
f_1 = (_e221 * _e222);
let _e224 = e3_;
let _e226 = f_1;
let _e229 = e3_;
let _e231 = f_1;
let _e234 = e3_;
let _e236 = f_1;
shift = vec3<f32>(((0.35f * _e224) - (3.3f * _e226)), ((0.15f * _e229) + (2.2f * _e231)), ((-1.2f * _e234) - (5.5f * _e236)));
i = 0i;
loop {
let _e240 = i;
if (_e240 < 8i) {
let _e242 = i;
top_2 = (_e242 < 4i);
let _e244 = i;
let _e245 = f32(_e244);
flap_2 = ((_e245 - (floor((_e245 / 4f)) * 4f)) > 1.5f);
let _e251 = i;
let _e252 = f32(_e251);
wing_2 = ((_e252 - (floor((_e252 / 2f)) * 2f)) > 0.5f);
let _e258 = i;
param_21 = vec3<f32>(0f, 0f, 0f);
let _e259 = top_2;
param_22 = _e259;
let _e260 = flap_2;
param_23 = _e260;
let _e261 = wing_2;
param_24 = _e261;
let _e262 = place((&param_21), (&param_22), (&param_23), (&param_24));
O[_e258] = _e262;
let _e264 = i;
param_25 = vec3<f32>(1f, 0f, 0f);
let _e265 = top_2;
param_26 = _e265;
let _e266 = flap_2;
param_27 = _e266;
let _e267 = wing_2;
param_28 = _e267;
let _e268 = place((&param_25), (&param_26), (&param_27), (&param_28));
let _e269 = i;
let _e271 = O[_e269];
EX[_e264] = (_e268 - _e271);
let _e274 = i;
param_29 = vec3<f32>(0f, 1f, 0f);
let _e275 = top_2;
param_30 = _e275;
let _e276 = flap_2;
param_31 = _e276;
let _e277 = wing_2;
param_32 = _e277;
let _e278 = place((&param_29), (&param_30), (&param_31), (&param_32));
let _e279 = i;
let _e281 = O[_e279];
EY[_e274] = (_e278 - _e281);
continue;
} else {
break;
}
continuing {
let _e284 = i;
i = (_e284 + 1i);
}
}
ro = vec3<f32>(0f, 0f, 2.6f);
let _e286 = st;
let _e289 = W;
let _e291 = ((_e286 - vec2(0.5f)) * vec2<f32>(_e289, 1f));
let _e295 = ro;
rd = normalize((vec3<f32>(_e291.x, _e291.y, 0f) - _e295));
px = 0.003f;
t1_ = 10000f;
t2_ = 10000f;
k1_ = -1f;
k2_ = -1f;
s1_ = vec2<f32>(0f, 0f);
s2_ = vec2<f32>(0f, 0f);
n1_ = vec3<f32>(0f, 0f, 0f);
n2_ = vec3<f32>(0f, 0f, 0f);
a1_ = 0f;
a2_ = 0f;
f1_ = true;
f2_ = true;
i_1 = 0i;
loop {
let _e298 = i_1;
if (_e298 < 8i) {
let _e300 = i_1;
top_3 = (_e300 < 4i);
let _e302 = i_1;
let _e303 = f32(_e302);
flap_3 = ((_e303 - (floor((_e303 / 4f)) * 4f)) > 1.5f);
let _e309 = i_1;
let _e310 = f32(_e309);
wing_3 = ((_e310 - (floor((_e310 / 2f)) * 2f)) > 0.5f);
let _e316 = i_1;
let _e318 = EX[_e316];
let _e319 = i_1;
let _e321 = EY[_e319];
n_2 = cross(_e318, _e321);
let _e323 = rd;
let _e324 = n_2;
den = dot(_e323, _e324);
let _e326 = den;
if (abs(_e326) < 0.0001f) {
continue;
}
let _e329 = i_1;
let _e331 = O[_e329];
let _e332 = ro;
let _e334 = n_2;
let _e336 = den;
t_1 = (dot((_e331 - _e332), _e334) / _e336);
let _e338 = ro;
let _e339 = t_1;
let _e340 = rd;
let _e343 = i_1;
let _e345 = O[_e343];
q = ((_e338 + (_e340 * _e339)) - _e345);
let _e347 = q;
let _e348 = i_1;
let _e350 = EX[_e348];
let _e352 = q;
let _e353 = i_1;
let _e355 = EY[_e353];
s_3 = vec2<f32>(dot(_e347, _e350), dot(_e352, _e355));
let _e358 = s_3;
param_33 = _e358;
let _e359 = top_3;
param_34 = _e359;
let _e360 = flap_3;
param_35 = _e360;
let _e361 = wing_3;
param_36 = _e361;
let _e362 = inside((&param_33), (&param_34), (&param_35), (&param_36));
dd = _e362;
let _e364 = dd[0u];
let _e366 = dd[1u];
let _e368 = px;
d_2 = (min(_e364, _e366) + _e368);
let _e370 = t_1;
let _e371 = (_e370 <= 0f);
phi_739_ = _e371;
if !(_e371) {
let _e373 = d_2;
let _e374 = px;
phi_739_ = (_e373 <= -(_e374));
}
let _e378 = phi_739_;
if _e378 {
continue;
}
let _e379 = px;
let _e381 = px;
let _e382 = d_2;
let _e384 = den;
a_1 = (smoothstep(-(_e379), _e381, _e382) * smoothstep(0f, 0.1f, abs(_e384)));
let _e388 = den;
if (_e388 < 0f) {
let _e390 = n_2;
local_12 = _e390;
} else {
let _e391 = n_2;
local_12 = -(_e391);
}
let _e393 = local_12;
nf = _e393;
let _e394 = t_1;
let _e395 = t1_;
if (abs((_e394 - _e395)) < 0.01f) {
let _e399 = t_1;
let _e400 = t1_;
if (abs((_e399 - _e400)) < 0.0001f) {
let _e405 = dd[1u];
let _e406 = k1_;
local_13 = (_e405 > _e406);
} else {
let _e408 = t_1;
let _e409 = t1_;
if (_e408 < _e409) {
let _e412 = dd[1u];
let _e413 = (_e412 > 0f);
phi_802_ = _e413;
if !(_e413) {
let _e416 = dd[1u];
let _e417 = k1_;
phi_802_ = (_e416 > _e417);
}
let _e420 = phi_802_;
local_14 = _e420;
} else {
let _e421 = k1_;
let _e422 = (_e421 < 0f);
phi_812_ = _e422;
if _e422 {
let _e424 = dd[1u];
let _e425 = k1_;
phi_812_ = (_e424 > _e425);
}
let _e428 = phi_812_;
local_14 = _e428;
}
let _e429 = local_14;
local_13 = _e429;
}
let _e430 = local_13;
take = _e430;
let _e431 = take;
if _e431 {
let _e432 = t_1;
t1_ = _e432;
let _e433 = s_3;
s1_ = _e433;
let _e434 = nf;
n1_ = _e434;
let _e436 = dd[1u];
k1_ = _e436;
let _e437 = den;
f1_ = (_e437 < 0f);
}
let _e439 = a1_;
let _e440 = a_1;
a1_ = max(_e439, _e440);
} else {
let _e442 = t_1;
let _e443 = t1_;
if (_e442 < _e443) {
let _e445 = t1_;
t2_ = _e445;
let _e446 = s1_;
s2_ = _e446;
let _e447 = n1_;
n2_ = _e447;
let _e448 = a1_;
a2_ = _e448;
let _e449 = f1_;
f2_ = _e449;
let _e450 = k1_;
k2_ = _e450;
let _e451 = t_1;
t1_ = _e451;
let _e452 = s_3;
s1_ = _e452;
let _e453 = nf;
n1_ = _e453;
let _e454 = a_1;
a1_ = _e454;
let _e456 = dd[1u];
k1_ = _e456;
let _e457 = den;
f1_ = (_e457 < 0f);
} else {
let _e459 = t_1;
let _e460 = t2_;
if (abs((_e459 - _e460)) < 0.01f) {
let _e464 = t_1;
let _e465 = t2_;
if (abs((_e464 - _e465)) < 0.0001f) {
let _e470 = dd[1u];
let _e471 = k2_;
local_15 = (_e470 > _e471);
} else {
let _e473 = t_1;
let _e474 = t2_;
if (_e473 < _e474) {
let _e477 = dd[1u];
let _e478 = (_e477 > 0f);
phi_886_ = _e478;
if !(_e478) {
let _e481 = dd[1u];
let _e482 = k2_;
phi_886_ = (_e481 > _e482);
}
let _e485 = phi_886_;
local_16 = _e485;
} else {
let _e486 = k2_;
let _e487 = (_e486 < 0f);
phi_896_ = _e487;
if _e487 {
let _e489 = dd[1u];
let _e490 = k2_;
phi_896_ = (_e489 > _e490);
}
let _e493 = phi_896_;
local_16 = _e493;
}
let _e494 = local_16;
local_15 = _e494;
}
let _e495 = local_15;
take_1 = _e495;
let _e496 = take_1;
if _e496 {
let _e497 = t_1;
t2_ = _e497;
let _e498 = s_3;
s2_ = _e498;
let _e499 = nf;
n2_ = _e499;
let _e501 = dd[1u];
k2_ = _e501;
let _e502 = den;
f2_ = (_e502 < 0f);
}
let _e504 = a2_;
let _e505 = a_1;
a2_ = max(_e504, _e505);
} else {
let _e507 = t_1;
let _e508 = t2_;
if (_e507 < _e508) {
let _e510 = t_1;
t2_ = _e510;
let _e511 = s_3;
s2_ = _e511;
let _e512 = nf;
n2_ = _e512;
let _e513 = a_1;
a2_ = _e513;
let _e514 = den;
f2_ = (_e514 < 0f);
let _e517 = dd[1u];
k2_ = _e517;
}
}
}
}
continue;
} else {
break;
}
continuing {
let _e518 = i_1;
i_1 = (_e518 + 1i);
}
}
let _e520 = (*uv_2);
param_37 = _e520;
let _e521 = getToColor((&param_37));
bg = _e521;
let _e522 = ro;
let _e523 = rd;
let _e525 = shift[2u];
let _e530 = rd[2u];
g = (_e522 + ((_e523 * ((2.6f - _e525) + 0.6f)) / vec3(-(_e530))));
sh = 0f;
i_2 = 0i;
loop {
let _e535 = i_2;
if (_e535 < 8i) {
let _e537 = a1_;
if (_e537 >= 1f) {
break;
}
let _e539 = i_2;
top_4 = (_e539 < 4i);
let _e541 = i_2;
let _e542 = f32(_e541);
flap_4 = ((_e542 - (floor((_e542 / 4f)) * 4f)) > 1.5f);
let _e548 = i_2;
let _e549 = f32(_e548);
wing_4 = ((_e549 - (floor((_e549 / 2f)) * 2f)) > 0.5f);
let _e555 = i_2;
let _e557 = EX[_e555];
let _e558 = i_2;
let _e560 = EY[_e558];
n_3 = cross(_e557, _e560);
let _e562 = n_3;
den_1 = dot(vec3<f32>(-0.36f, 0.48f, 0.8f), _e562);
let _e564 = den_1;
if (abs(_e564) < 0.0001f) {
continue;
}
let _e567 = i_2;
let _e569 = O[_e567];
let _e570 = g;
let _e572 = n_3;
let _e574 = den_1;
t_2 = (dot((_e569 - _e570), _e572) / _e574);
let _e576 = g;
let _e577 = t_2;
let _e580 = i_2;
let _e582 = O[_e580];
q_1 = ((_e576 + (vec3<f32>(-0.36f, 0.48f, 0.8f) * _e577)) - _e582);
let _e584 = q_1;
let _e585 = i_2;
let _e587 = EX[_e585];
let _e589 = q_1;
let _e590 = i_2;
let _e592 = EY[_e590];
param_38 = vec2<f32>(dot(_e584, _e587), dot(_e589, _e592));
let _e595 = top_4;
param_39 = _e595;
let _e596 = flap_4;
param_40 = _e596;
let _e597 = wing_4;
param_41 = _e597;
let _e598 = inside((&param_38), (&param_39), (&param_40), (&param_41));
dd_1 = _e598;
let _e599 = t_2;
w = (0.005f + (0.03f * _e599));
let _e602 = t_2;
if (_e602 > 0f) {
let _e604 = sh;
let _e605 = w;
let _e607 = w;
let _e609 = dd_1[0u];
let _e611 = dd_1[1u];
let _e612 = w;
let _e617 = t_2;
sh = max(_e604, (smoothstep(-(_e605), _e607, min(_e609, (_e611 + (2f * _e612)))) / (1f + _e617)));
}
continue;
} else {
break;
}
continuing {
let _e621 = i_2;
i_2 = (_e621 + 1i);
}
}
let _e624 = uniforms.shading;
let _e626 = sh;
let _e628 = e4_;
let _e632 = bg;
let _e634 = (_e632.xyz * (1f - (((0.6f * _e624) * _e626) * (1f - _e628))));
bg[0u] = _e634.x;
bg[1u] = _e634.y;
bg[2u] = _e634.z;
let _e641 = bg;
col = _e641;
let _e642 = a2_;
if (_e642 > 0f) {
let _e644 = col;
let _e645 = s2_;
param_42 = _e645;
let _e646 = n2_;
param_43 = _e646;
let _e647 = f2_;
param_44 = _e647;
let _e648 = shadeFace((&param_42), (&param_43), (&param_44));
let _e649 = a2_;
col = mix(_e644, _e648, vec4(_e649));
}
let _e652 = a1_;
if (_e652 > 0f) {
let _e654 = col;
let _e655 = s1_;
param_45 = _e655;
let _e656 = n1_;
param_46 = _e656;
let _e657 = f1_;
param_47 = _e657;
let _e658 = shadeFace((&param_45), (&param_46), (&param_47));
let _e659 = a1_;
col = mix(_e654, _e658, vec4(_e659));
}
let _e662 = col;
return _e662;
}
`,
  },
  PaperTear: {
    author: "gre",
    licence: "MIT",
    params: {
      roughness: { kind: "number", value: 0.12, min: 0, max: 0.3 },
      tilt: { kind: "number", value: 0.1, min: 0, max: 0.5 },
      rim: { kind: "number", value: 0.012, min: 0, max: 0.05 },
      paper: { kind: "color", value: [1, 0.98, 0.94, 1] },
      shadow: { kind: "color", value: [0, 0, 0, 0.35] },
    },
    source: `// PaperTear — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/PaperTear.glsl
// Author: gre
// License: MIT
// Description: The outgoing image tears in two along a ragged line, and the halves are pulled apart to reveal the incoming one
struct Uniforms {
roughness: f32,
tilt: f32,
rim: f32,
paper: vec4<f32>,
shadow: vec4<f32>,
}
fn torn(bg: ptr<function, vec4<f32>>, col: ptr<function, vec4<f32>>, e: ptr<function, f32>, limit: ptr<function, f32>, aa: ptr<function, f32>) -> vec4<f32> {
var c: vec4<f32>;
let _e53 = (*col);
let _e56 = uniforms.paper;
let _e58 = (*e);
let _e59 = (*aa);
let _e65 = uniforms.paper[3u];
let _e68 = mix(_e53.xyz, _e56.xyz, vec3((clamp((0.5f + (_e58 / _e59)), 0f, 1f) * _e65)));
let _e70 = (*col)[3u];
c = vec4<f32>(_e68.x, _e68.y, _e68.z, _e70);
let _e75 = (*bg);
let _e76 = c;
let _e77 = (*e);
let _e78 = (*limit);
let _e80 = (*aa);
return mix(_e75, _e76, vec4(clamp((0.5f - ((_e77 - _e78) / _e80)), 0f, 1f)));
}
fn tri(x: ptr<function, f32>) -> f32 {
let _e48 = (*x);
return (abs((fract(_e48) - 0.5f)) - 0.25f);
}
fn fibers(y: ptr<function, f32>, seed: ptr<function, f32>) -> f32 {
var param: f32;
let _e51 = uniforms.rim;
let _e52 = (*y);
let _e54 = (*seed);
let _e59 = (*y);
let _e61 = (*seed);
param = ((_e59 * 83f) + _e61);
let _e63 = tri((&param));
return (_e51 * ((0.7f + (0.3f * sin(((_e52 * 37f) + _e54)))) + (0.4f * _e63)));
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e49 = (*uv)[0u];
let _e51 = (*uv)[1u];
let _e54 = gl_from(vec2<f32>(_e49, (1f - _e51)));
return _e54;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e49 = (*uv_1)[0u];
let _e51 = (*uv_1)[1u];
let _e54 = gl_to(vec2<f32>(_e49, (1f - _e51)));
return _e54;
}
fn meander(y_1: ptr<function, f32>) -> f32 {
let _e49 = (nsh.size.x / nsh.size.y);
let _e52 = uniforms.roughness;
let _e53 = (*y_1);
let _e58 = (*y_1);
return ((0.5f * _e49) + (_e52 * ((0.5f * sin(((_e53 * 4.7f) + 1.3f))) + (0.25f * sin(((_e58 * 11.3f) + 4.1f))))));
}
fn tear(y_2: ptr<function, f32>) -> f32 {
var param_1: f32;
var param_2: f32;
var param_3: f32;
let _e51 = (*y_2);
param_1 = _e51;
let _e52 = meander((&param_1));
let _e54 = uniforms.roughness;
let _e55 = (*y_2);
let _e60 = (*y_2);
let _e62 = (*y_2);
param_2 = ((_e60 * 19f) + sin((_e62 * 7f)));
let _e66 = tri((&param_2));
let _e69 = (*y_2);
let _e71 = (*y_2);
param_3 = ((_e69 * 47f) + (0.6f * sin((_e71 * 13f))));
let _e76 = tri((&param_3));
return (_e52 + (_e54 * (((0.1f * sin(((_e55 * 29f) + 0.7f))) + (0.35f * _e66)) + (0.12f * _e76))));
}
fn unfold(q: ptr<function, vec2<f32>>, away: ptr<function, f32>, lean: ptr<function, f32>) -> vec2<f32> {
let _e51 = (*q)[0u];
let _e52 = (*away);
let _e54 = (*lean);
let _e56 = (*q)[1u];
let _e60 = (*q)[1u];
return vec2<f32>(((_e51 + _e52) + (_e54 * _e56)), _e60);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var p: f32;
var away_1: f32;
var lean_1: f32;
var fiber: f32;
var aa_1: f32;
var q_1: vec2<f32>;
var l: vec2<f32>;
var param_4: vec2<f32>;
var param_5: f32;
var param_6: f32;
var r: vec2<f32>;
var param_7: vec2<f32>;
var param_8: f32;
var param_9: f32;
var el: f32;
var param_10: f32;
var er: f32;
var param_11: f32;
var sq: vec2<f32>;
var dl: f32;
var param_12: vec2<f32>;
var param_13: f32;
var param_14: f32;
var param_15: f32;
var dr: f32;
var param_16: vec2<f32>;
var param_17: f32;
var param_18: f32;
var param_19: f32;
var to: vec4<f32>;
var param_20: vec2<f32>;
var sh: f32;
var c_1: vec4<f32>;
var param_21: vec2<f32>;
var param_22: f32;
var param_23: f32;
var param_24: vec4<f32>;
var param_25: vec4<f32>;
var param_26: f32;
var param_27: f32;
var param_28: f32;
var param_29: vec2<f32>;
var param_30: f32;
var param_31: f32;
var param_32: vec4<f32>;
var param_33: vec4<f32>;
var param_34: f32;
var param_35: f32;
var param_36: f32;
let _e98 = nsh.progress;
p = _e98;
let _e99 = p;
let _e100 = p;
let _e103 = (nsh.size.x / nsh.size.y);
let _e107 = uniforms.roughness;
let _e110 = uniforms.rim;
away_1 = ((_e99 * _e100) * ((((0.5f * _e103) + 0.1f) + _e107) + (2f * _e110)));
let _e115 = uniforms.tilt;
let _e116 = p;
let _e118 = p;
lean_1 = ((_e115 * _e116) * (2f - _e118));
let _e121 = p;
fiber = smoothstep(0f, 0.15f, _e121);
let _e123 = fiber;
aa_1 = ((0.002f * _e123) + 0.000001f);
let _e127 = (*uv_2)[0u];
let _e129 = (nsh.size.x / nsh.size.y);
let _e132 = (*uv_2)[1u];
q_1 = vec2<f32>((_e127 * _e129), _e132);
let _e134 = q_1;
param_4 = _e134;
let _e135 = away_1;
param_5 = _e135;
let _e136 = lean_1;
param_6 = _e136;
let _e137 = unfold((&param_4), (&param_5), (&param_6));
l = _e137;
let _e139 = (nsh.size.x / nsh.size.y);
let _e141 = q_1[0u];
let _e144 = q_1[1u];
param_7 = vec2<f32>((_e139 - _e141), _e144);
let _e146 = away_1;
param_8 = _e146;
let _e147 = lean_1;
param_9 = _e147;
let _e148 = unfold((&param_7), (&param_8), (&param_9));
r = _e148;
let _e150 = l[0u];
let _e152 = l[1u];
param_10 = _e152;
let _e153 = tear((&param_10));
el = (_e150 - _e153);
let _e156 = r[0u];
let _e158 = (nsh.size.x / nsh.size.y);
let _e160 = r[1u];
param_11 = _e160;
let _e161 = tear((&param_11));
er = (_e156 - (_e158 - _e161));
let _e164 = q_1;
sq = (_e164 - vec2<f32>(0.01f, 0f));
let _e166 = sq;
param_12 = _e166;
let _e167 = away_1;
param_13 = _e167;
let _e168 = lean_1;
param_14 = _e168;
let _e169 = unfold((&param_12), (&param_13), (&param_14));
let _e172 = sq[1u];
param_15 = _e172;
let _e173 = meander((&param_15));
dl = (_e169.x - _e173);
let _e176 = (nsh.size.x / nsh.size.y);
let _e178 = sq[0u];
let _e181 = sq[1u];
param_16 = vec2<f32>((_e176 - _e178), _e181);
let _e183 = away_1;
param_17 = _e183;
let _e184 = lean_1;
param_18 = _e184;
let _e185 = unfold((&param_16), (&param_17), (&param_18));
let _e188 = (nsh.size.x / nsh.size.y);
let _e190 = sq[1u];
param_19 = _e190;
let _e191 = meander((&param_19));
dr = (_e185.x - (_e188 - _e191));
let _e194 = (*uv_2);
param_20 = _e194;
let _e195 = getToColor((&param_20));
to = _e195;
let _e198 = uniforms.shadow[3u];
let _e199 = dl;
let _e200 = dr;
sh = (_e198 * (1f - smoothstep(-0.02f, 0.08f, min(_e199, _e200))));
let _e205 = to;
let _e208 = uniforms.shadow;
let _e210 = sh;
let _e212 = mix(_e205.xyz, _e208.xyz, vec3(_e210));
let _e214 = to[3u];
c_1 = vec4<f32>(_e212.x, _e212.y, _e212.z, _e214);
let _e220 = r[0u];
if (_e220 >= 0f) {
let _e223 = r[0u];
let _e225 = (nsh.size.x / nsh.size.y);
let _e229 = r[1u];
param_21 = vec2<f32>((1f - (_e223 / _e225)), _e229);
let _e231 = getFromColor((&param_21));
let _e233 = r[1u];
param_22 = _e233;
param_23 = 2f;
let _e234 = fibers((&param_22), (&param_23));
let _e236 = fiber;
let _e238 = c_1;
param_24 = _e238;
param_25 = _e231;
let _e239 = er;
param_26 = _e239;
param_27 = ((_e234 * 1.5f) * _e236);
let _e240 = aa_1;
param_28 = _e240;
let _e241 = torn((&param_24), (&param_25), (&param_26), (&param_27), (&param_28));
c_1 = _e241;
}
let _e243 = l[0u];
if (_e243 >= 0f) {
let _e246 = l[0u];
let _e248 = (nsh.size.x / nsh.size.y);
let _e251 = l[1u];
param_29 = vec2<f32>((_e246 / _e248), _e251);
let _e253 = getFromColor((&param_29));
let _e255 = l[1u];
param_30 = _e255;
param_31 = 0f;
let _e256 = fibers((&param_30), (&param_31));
let _e257 = fiber;
let _e259 = c_1;
param_32 = _e259;
param_33 = _e253;
let _e260 = el;
param_34 = _e260;
param_35 = (_e256 * _e257);
let _e261 = aa_1;
param_36 = _e261;
let _e262 = torn((&param_32), (&param_33), (&param_34), (&param_35), (&param_36));
c_1 = _e262;
}
let _e263 = c_1;
return _e263;
}
`,
  },
  PetalGust: {
    author: "gre",
    licence: "MIT",
    params: {
      density: { kind: "number", value: 0.7, min: 0, max: 1 },
      flutter: { kind: "number", value: 0.6, min: 0, max: 1 },
      petalColor: { kind: "color", value: [1, 0.76, 0.84, 1] },
    },
    source: `// PetalGust — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/PetalGust.glsl
// Author: gre
// License: MIT
// Description: A gust of wind blows a storm of cherry blossom petals across the outgoing picture from the left: hundreds of pink petals tumble, flip and flutter past at three depths, the nearest ones big and soft, and the picture changes to the incoming one under the thick of the storm, and the last stragglers thin out as the gust dies down on the right
struct Uniforms {
density: f32,
flutter: f32,
petalColor: vec4<f32>,
}
fn pgTint(shade: ptr<function, f32>) -> vec3<f32> {
var pc: vec3<f32>;
let _e85 = uniforms.petalColor;
pc = _e85.xyz;
let _e87 = pc;
let _e88 = (*shade);
let _e90 = pc;
let _e91 = (*shade);
return clamp(((_e87 * _e88) * mix(vec3<f32>(1f, 1f, 1f), _e90, vec3(clamp((2f * (1f - _e91)), 0f, 1f)))), vec3(0f), vec3(1f));
}
fn pgFront(t: ptr<function, f32>) -> f32 {
let _e83 = (*t);
let _e84 = (*t);
let _e85 = (*t);
let _e87 = (*t);
return (-0.42f + (1.74f * mix(_e83, ((_e84 * _e85) * (3f - (2f * _e87))), 0.25f)));
}
fn pgGust(x: ptr<function, f32>, y: ptr<function, f32>, t_1: ptr<function, f32>) -> f32 {
var d: f32;
var param: f32;
var env: f32;
let _e88 = (*x);
let _e89 = (*t_1);
param = _e89;
let _e90 = pgFront((&param));
let _e93 = (*y);
let _e95 = (*t_1);
d = (((_e88 - _e90) - 0.04f) - (0.06f * sin(((_e93 * 4f) + (_e95 * 5f)))));
let _e101 = (*t_1);
let _e103 = (*t_1);
env = (smoothstep(0f, 0.1f, _e101) * (1f - smoothstep(0.9f, 1f, _e103)));
let _e107 = env;
let _e108 = d;
let _e111 = d;
return (_e107 * (1f - smoothstep(0.1f, mix(0.28f, 0.4f, step(0f, _e108)), abs(_e111))));
}
fn pgPetal(d_1: ptr<function, vec2<f32>>, flip: ptr<function, f32>, soft: ptr<function, f32>) -> f32 {
var e: f32;
var notch: f32;
let _e87 = (*flip);
let _e91 = (*d_1)[1u];
(*d_1)[1u] = (_e91 / max(abs(_e87), 0.3f));
let _e94 = (*d_1);
e = (length((_e94 * vec2<f32>(1f, 1.75f))) - 1f);
let _e98 = (*d_1);
notch = (length((_e98 - vec2<f32>(1.12f, 0f))) - 0.3f);
let _e102 = (*soft);
let _e104 = (*soft);
let _e105 = e;
let _e106 = notch;
return (1f - smoothstep(-(_e102), _e104, max(_e105, -(_e106))));
}
fn pgHash(p: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e84 = (*p);
p3_ = fract((_e84.xyx * 0.1031f));
let _e88 = p3_;
let _e89 = p3_;
let _e94 = p3_;
p3_ = (_e94 + vec3(dot(_e88, (_e89.yzx + vec3(33.33f)))));
let _e98 = p3_[0u];
let _e100 = p3_[1u];
let _e103 = p3_[2u];
return fract(((_e98 + _e100) * _e103));
}
fn pgLayer(q: ptr<function, vec2<f32>>, t_2: ptr<function, f32>, cell: ptr<function, f32>, speed: ptr<function, f32>, soft_1: ptr<function, f32>, tilt: ptr<function, f32>, seed: ptr<function, f32>) -> vec3<f32> {
var drift: vec2<f32>;
var lat: mat2x2<f32>;
var inv: mat2x2<f32>;
var g: vec2<f32>;
var id0_: vec2<f32>;
var best: vec3<f32>;
var j: i32;
var i: i32;
var id: vec2<f32>;
var hid: vec2<f32>;
var h: f32;
var param_1: vec2<f32>;
var h2_: f32;
var param_2: vec2<f32>;
var h3_: f32;
var param_3: vec2<f32>;
var k: vec2<f32>;
var cp: vec2<f32>;
var s: f32;
var param_4: f32;
var param_5: f32;
var param_6: f32;
var ph: f32;
var c: vec2<f32>;
var a: f32;
var rot: mat2x2<f32>;
var flip_1: f32;
var r: f32;
var l: vec2<f32>;
var dk: vec2<f32>;
var win: f32;
var cov: f32;
var param_7: vec2<f32>;
var param_8: f32;
var param_9: f32;
var sh: f32;
var param_10: vec2<f32>;
var param_11: f32;
var param_12: f32;
var shade_1: f32;
let _e129 = (*t_2);
let _e130 = (*speed);
let _e133 = (nsh.size.x / nsh.size.y);
let _e135 = (*t_2);
let _e137 = (*speed);
drift = vec2<f32>(((_e129 * _e130) * _e133), ((-0.1f * _e135) * _e137));
let _e140 = (*tilt);
let _e142 = (*tilt);
let _e144 = (*tilt);
let _e147 = (*tilt);
lat = mat2x2<f32>(vec2<f32>(cos(_e140), sin(_e142)), vec2<f32>(-(sin(_e144)), cos(_e147)));
let _e152 = (*tilt);
let _e154 = (*tilt);
let _e157 = (*tilt);
let _e159 = (*tilt);
inv = mat2x2<f32>(vec2<f32>(cos(_e152), -(sin(_e154))), vec2<f32>(sin(_e157), cos(_e159)));
let _e164 = lat;
let _e165 = (*q);
let _e166 = drift;
let _e169 = (*cell);
g = ((_e164 * (_e165 - _e166)) / vec2(_e169));
let _e173 = g[0u];
let _e175 = (*t_2);
let _e178 = (*seed);
let _e183 = g[1u];
g[1u] = (_e183 + (0.35f * sin((((_e173 * 0.3f) + (_e175 * 6f)) + _e178))));
let _e186 = g;
id0_ = floor((_e186 - vec2(0.5f)));
best = vec3<f32>(0f, 0f, 0f);
j = 0i;
loop {
let _e190 = j;
if (_e190 <= 1i) {
i = 0i;
loop {
let _e192 = i;
if (_e192 <= 1i) {
let _e194 = id0_;
let _e195 = i;
let _e197 = j;
id = (_e194 + vec2<f32>(f32(_e195), f32(_e197)));
let _e201 = id;
let _e202 = vec2(289f);
let _e207 = (*seed);
hid = ((_e201 - (floor((_e201 / _e202)) * _e202)) + vec2(_e207));
let _e210 = hid;
param_1 = _e210;
let _e211 = pgHash((&param_1));
h = _e211;
let _e212 = hid;
param_2 = (_e212 + vec2(4.7f));
let _e215 = pgHash((&param_2));
h2_ = _e215;
let _e216 = hid;
param_3 = (_e216 + vec2(9.1f));
let _e219 = pgHash((&param_3));
h3_ = _e219;
let _e220 = id;
k = (_e220 + vec2(0.5f));
let _e223 = inv;
let _e225 = k[0u];
let _e227 = k[1u];
let _e229 = k[0u];
let _e231 = (*t_2);
let _e234 = (*seed);
let _e241 = (*cell);
let _e243 = drift;
cp = (((_e223 * vec2<f32>(_e225, (_e227 - (0.35f * sin((((_e229 * 0.3f) + (_e231 * 6f)) + _e234)))))) * _e241) + _e243);
let _e245 = h3_;
let _e247 = h3_;
let _e251 = uniforms.density;
let _e254 = cp[0u];
let _e256 = (nsh.size.x / nsh.size.y);
param_4 = (_e254 / _e256);
let _e259 = cp[1u];
param_5 = _e259;
let _e260 = (*t_2);
param_6 = _e260;
let _e261 = pgGust((&param_4), (&param_5), (&param_6));
s = smoothstep((0.8f * _e245), ((0.8f * _e247) + 0.25f), ((_e251 * 1.25f) * _e261));
let _e264 = s;
if (_e264 <= 0f) {
continue;
}
let _e266 = h;
let _e268 = (*t_2);
let _e269 = h2_;
let _e274 = uniforms.flutter;
ph = ((_e266 * 6.283f) + ((_e268 * (10f + (14f * _e269))) * (0.4f + _e274)));
let _e278 = k;
let _e279 = h2_;
let _e281 = h;
let _e287 = uniforms.flutter;
let _e288 = ph;
let _e292 = ph;
c = ((_e278 + (vec2<f32>((_e279 - 0.5f), (_e281 - 0.5f)) * 0.14f)) + (vec2<f32>((0.03f * sin((_e288 * 0.7f))), (0.05f * sin(_e292))) * _e287));
let _e298 = h2_;
let _e300 = ph;
let _e303 = uniforms.flutter;
a = ((_e298 * 6.283f) + ((_e300 * 0.5f) * _e303));
let _e306 = a;
let _e308 = a;
let _e310 = a;
let _e313 = a;
rot = mat2x2<f32>(vec2<f32>(cos(_e306), sin(_e308)), vec2<f32>(-(sin(_e310)), cos(_e313)));
let _e318 = ph;
let _e320 = h;
let _e325 = uniforms.flutter;
flip_1 = mix(1f, cos(((_e318 * 0.8f) + (_e320 * 3f))), _e325);
let _e327 = s;
r = (0.4f * _e327);
let _e329 = rot;
let _e330 = g;
let _e331 = c;
let _e334 = r;
l = ((_e329 * (_e330 - _e331)) / vec2(_e334));
let _e337 = g;
let _e338 = k;
dk = abs((_e337 - _e338));
let _e342 = dk[0u];
let _e344 = dk[1u];
win = (1f - smoothstep(0.4f, 0.5f, max(_e342, _e344)));
let _e348 = win;
let _e349 = l;
param_7 = _e349;
let _e350 = flip_1;
param_8 = _e350;
let _e351 = (*soft_1);
param_9 = _e351;
let _e352 = pgPetal((&param_7), (&param_8), (&param_9));
cov = (_e348 * _e352);
let _e354 = win;
let _e355 = rot;
let _e356 = g;
let _e357 = c;
let _e361 = r;
param_10 = ((_e355 * ((_e356 - _e357) - vec2<f32>(0.1f, -0.15f))) / vec2(_e361));
let _e364 = flip_1;
param_11 = _e364;
param_12 = 0.5f;
let _e365 = pgPetal((&param_10), (&param_11), (&param_12));
sh = (_e354 * _e365);
let _e367 = h3_;
let _e371 = flip_1;
let _e375 = l[0u];
let _e382 = l[0u];
shade_1 = ((((0.9f + (0.1f * (_e367 - 0.5f))) + (0.08f * _e371)) - (0.2f * clamp((-(_e375) - 0.1f), 0f, 1f))) + (0.06f * clamp(_e382, 0f, 1f)));
let _e386 = cov;
let _e388 = best[0u];
if (_e386 > _e388) {
let _e390 = cov;
let _e391 = shade_1;
let _e392 = vec2<f32>(_e390, _e391);
best[0u] = _e392.x;
best[1u] = _e392.y;
}
let _e398 = best[2u];
let _e399 = sh;
best[2u] = max(_e398, _e399);
continue;
} else {
break;
}
continuing {
let _e402 = i;
i = (_e402 + 1i);
}
}
continue;
} else {
break;
}
continuing {
let _e404 = j;
j = (_e404 + 1i);
}
}
let _e406 = best;
return _e406;
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e84 = (*uv)[0u];
let _e86 = (*uv)[1u];
let _e89 = gl_to(vec2<f32>(_e84, (1f - _e86)));
return _e89;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e84 = (*uv_1)[0u];
let _e86 = (*uv_1)[1u];
let _e89 = gl_from(vec2<f32>(_e84, (1f - _e86)));
return _e89;
}
fn pgNoise(p_1: ptr<function, vec2<f32>>) -> f32 {
var i_1: vec2<f32>;
var f: vec2<f32>;
var param_13: vec2<f32>;
var param_14: vec2<f32>;
var param_15: vec2<f32>;
var param_16: vec2<f32>;
let _e89 = (*p_1);
i_1 = floor(_e89);
let _e91 = (*p_1);
let _e92 = i_1;
f = (_e91 - _e92);
let _e94 = f;
let _e95 = f;
let _e97 = f;
f = ((_e94 * _e95) * (vec2(3f) - (_e97 * 2f)));
let _e102 = i_1;
param_13 = _e102;
let _e103 = pgHash((&param_13));
let _e104 = i_1;
param_14 = (_e104 + vec2<f32>(1f, 0f));
let _e106 = pgHash((&param_14));
let _e108 = f[0u];
let _e110 = i_1;
param_15 = (_e110 + vec2<f32>(0f, 1f));
let _e112 = pgHash((&param_15));
let _e113 = i_1;
param_16 = (_e113 + vec2<f32>(1f, 1f));
let _e115 = pgHash((&param_16));
let _e117 = f[0u];
let _e120 = f[1u];
return mix(mix(_e103, _e106, _e108), mix(_e112, _e115, _e117), _e120);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var q_1: vec2<f32>;
var t_3: f32;
var sc: f32;
var edge: f32;
var param_17: vec2<f32>;
var param_18: vec2<f32>;
var m: f32;
var param_19: f32;
var base: vec4<f32>;
var param_20: vec2<f32>;
var param_21: vec2<f32>;
var far: vec3<f32>;
var param_22: vec2<f32>;
var param_23: f32;
var param_24: f32;
var param_25: f32;
var param_26: f32;
var param_27: f32;
var param_28: f32;
var mid: vec3<f32>;
var param_29: vec2<f32>;
var param_30: f32;
var param_31: f32;
var param_32: f32;
var param_33: f32;
var param_34: f32;
var param_35: f32;
var near: vec3<f32>;
var param_36: vec2<f32>;
var param_37: f32;
var param_38: f32;
var param_39: f32;
var param_40: f32;
var param_41: f32;
var param_42: f32;
var param_43: f32;
var param_44: f32;
var param_45: f32;
var pm: vec3<f32>;
var a_1: f32;
var fa: f32;
var param_46: f32;
var ma: f32;
var param_47: f32;
var na: f32;
var param_48: f32;
let _e130 = (*uv_2)[0u];
let _e132 = (nsh.size.x / nsh.size.y);
let _e135 = (*uv_2)[1u];
q_1 = vec2<f32>((_e130 * _e132), _e135);
let _e138 = nsh.progress;
t_3 = _e138;
let _e140 = (nsh.size.x / nsh.size.y);
sc = sqrt(min(_e140, 1f));
let _e144 = (*uv_2)[0u];
let _e145 = q_1;
param_17 = ((_e145 * vec2<f32>(1.2f, 4f)) + vec2(3f));
let _e149 = pgNoise((&param_17));
let _e153 = q_1;
param_18 = (_e153 * vec2<f32>(5f, 14f));
let _e155 = pgNoise((&param_18));
let _e160 = (*uv_2)[1u];
let _e162 = t_3;
edge = (((_e144 + (0.16f * (_e149 - 0.5f))) + (0.05f * (_e155 - 0.5f))) + (0.06f * sin(((_e160 * 4f) + (_e162 * 5f)))));
let _e168 = edge;
let _e169 = t_3;
param_19 = _e169;
let _e170 = pgFront((&param_19));
m = (1f - smoothstep(-0.01f, 0.01f, (_e168 - _e170)));
let _e174 = (*uv_2);
param_20 = _e174;
let _e175 = getFromColor((&param_20));
let _e176 = (*uv_2);
param_21 = _e176;
let _e177 = getToColor((&param_21));
let _e178 = m;
base = mix(_e175, _e177, vec4(_e178));
let _e181 = sc;
let _e183 = q_1;
param_22 = _e183;
let _e184 = t_3;
param_23 = _e184;
param_24 = (0.035f * _e181);
param_25 = 1.7f;
param_26 = 0.18f;
param_27 = 0.5f;
param_28 = 1f;
let _e185 = pgLayer((&param_22), (&param_23), (&param_24), (&param_25), (&param_26), (&param_27), (&param_28));
far = _e185;
let _e186 = sc;
let _e188 = q_1;
param_29 = _e188;
let _e189 = t_3;
param_30 = _e189;
param_31 = (0.065f * _e186);
param_32 = 2.3f;
param_33 = 0.1f;
param_34 = -0.35f;
param_35 = 21f;
let _e190 = pgLayer((&param_29), (&param_30), (&param_31), (&param_32), (&param_33), (&param_34), (&param_35));
mid = _e190;
let _e191 = sc;
let _e193 = q_1;
param_36 = _e193;
let _e194 = t_3;
param_37 = _e194;
param_38 = (0.12f * _e191);
param_39 = 3.1f;
param_40 = 0.22f;
param_41 = 0.2f;
param_42 = 47f;
let _e195 = pgLayer((&param_36), (&param_37), (&param_38), (&param_39), (&param_40), (&param_41), (&param_42));
near = _e195;
let _e197 = uniforms.density;
let _e200 = (*uv_2)[0u];
param_43 = _e200;
let _e202 = (*uv_2)[1u];
param_44 = _e202;
let _e203 = t_3;
param_45 = _e203;
let _e204 = pgGust((&param_43), (&param_44), (&param_45));
let _e208 = mid[2u];
let _e210 = near[2u];
let _e214 = base;
let _e216 = (_e214.xyz * ((1f - ((0.12f * _e197) * _e204)) - (0.18f * max(_e208, _e210))));
base[0u] = _e216.x;
base[1u] = _e216.y;
base[2u] = _e216.z;
let _e223 = base;
let _e226 = base[3u];
pm = (_e223.xyz * _e226);
let _e229 = base[3u];
a_1 = _e229;
let _e231 = far[0u];
let _e235 = uniforms.petalColor[3u];
fa = ((_e231 * 0.85f) * _e235);
let _e237 = pm;
let _e239 = far[1u];
param_46 = (_e239 * 0.9f);
let _e241 = pgTint((&param_46));
let _e242 = fa;
pm = mix(_e237, _e241, vec3(_e242));
let _e245 = fa;
let _e246 = a_1;
let _e247 = fa;
a_1 = (_e245 + (_e246 * (1f - _e247)));
let _e252 = mid[0u];
let _e255 = uniforms.petalColor[3u];
ma = (_e252 * _e255);
let _e257 = pm;
let _e259 = mid[1u];
param_47 = _e259;
let _e260 = pgTint((&param_47));
let _e261 = ma;
pm = mix(_e257, _e260, vec3(_e261));
let _e264 = ma;
let _e265 = a_1;
let _e266 = ma;
a_1 = (_e264 + (_e265 * (1f - _e266)));
let _e271 = near[0u];
let _e274 = uniforms.petalColor[3u];
na = (_e271 * _e274);
let _e276 = pm;
let _e278 = near[1u];
param_48 = (_e278 * 1.03f);
let _e280 = pgTint((&param_48));
let _e281 = na;
pm = mix(_e276, _e280, vec3(_e281));
let _e284 = na;
let _e285 = a_1;
let _e286 = na;
a_1 = (_e284 + (_e285 * (1f - _e286)));
let _e290 = pm;
let _e291 = a_1;
let _e294 = (_e290 / vec3(max(_e291, 0.0001f)));
let _e295 = a_1;
return vec4<f32>(_e294.x, _e294.y, _e294.z, _e295);
}
`,
  },
  Puzzle: {
    author: "gre",
    licence: "MIT",
    params: {
      pieces: { kind: "number", value: 5, min: 2, max: 12 },
      shadow: { kind: "number", value: 0.6, min: 0, max: 1 },
    },
    source: `// Puzzle — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Puzzle.glsl
// Author: gre
// License: MIT
// Description: The image is cut into jigsaw puzzle pieces that lift one after another and fall away, revealing the incoming image
struct Uniforms {
pieces: f32,
shadow: f32,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e64 = (*uv)[0u];
let _e66 = (*uv)[1u];
let _e69 = gl_from(vec2<f32>(_e64, (1f - _e66)));
return _e69;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e64 = (*uv_1)[0u];
let _e66 = (*uv_1)[1u];
let _e69 = gl_to(vec2<f32>(_e64, (1f - _e66)));
return _e69;
}
fn hash(c: ptr<function, vec2<f32>>) -> f32 {
var p: vec2<f32>;
let _e64 = (*c);
p = fract((_e64 * vec2<f32>(0.1031f, 0.103f)));
let _e67 = p;
let _e68 = p;
let _e73 = p;
p = (_e73 + vec2(dot(_e67, (_e68.yx + vec2(33.33f)))));
let _e77 = p[0u];
let _e79 = p[1u];
let _e82 = p[0u];
return fract(((_e77 + _e79) * _e82));
}
fn boxDist(p_1: ptr<function, vec2<f32>>, halfSize: ptr<function, vec2<f32>>) -> f32 {
var q: vec2<f32>;
let _e65 = (*p_1);
let _e67 = (*halfSize);
q = (abs(_e65) - _e67);
let _e69 = q;
let _e74 = q[0u];
let _e76 = q[1u];
return (length(max(_e69, vec2(0f))) + min(max(_e74, _e76), 0f));
}
fn pieceDist(p_2: ptr<function, vec2<f32>>, c_1: ptr<function, vec2<f32>>, grid: ptr<function, vec2<f32>>, aspect: ptr<function, f32>) -> f32 {
var halfSize_1: vec2<f32>;
var d: f32;
var param: vec2<f32>;
var param_1: vec2<f32>;
var tabs: f32;
var e: i32;
var dir: vec2<f32>;
var local: vec2<f32>;
var local_1: vec2<f32>;
var key: vec2<f32>;
var next: vec2<f32>;
var h: f32;
var param_2: vec2<f32>;
var tab: bool;
var out1_: vec2<f32>;
var along: vec2<f32>;
var edge: vec2<f32>;
var k: f32;
var param_3: vec2<f32>;
var param_4: vec2<f32>;
var phi_191_: bool;
var phi_199_: bool;
var phi_207_: bool;
let _e86 = (*aspect);
halfSize_1 = vec2<f32>((0.5f * _e86), 0.5f);
let _e89 = (*p_2);
param = _e89;
let _e90 = halfSize_1;
param_1 = _e90;
let _e91 = boxDist((&param), (&param_1));
d = _e91;
tabs = 1000f;
e = 0i;
loop {
let _e92 = e;
if (_e92 < 4i) {
let _e94 = e;
if (_e94 == 0i) {
local = vec2<f32>(1f, 0f);
} else {
let _e96 = e;
if (_e96 == 1i) {
local_1 = vec2<f32>(-1f, 0f);
} else {
let _e98 = e;
local_1 = select(vec2<f32>(0f, -1f), vec2<f32>(0f, 1f), vec2((_e98 == 2i)));
}
let _e102 = local_1;
local = _e102;
}
let _e103 = local;
dir = _e103;
let _e104 = (*c_1);
let _e105 = dir;
key = (_e104 + min(_e105, vec2(0f)));
let _e109 = (*c_1);
let _e110 = dir;
next = (_e109 + _e110);
let _e113 = next[0u];
let _e114 = (_e113 >= 0f);
phi_191_ = _e114;
if _e114 {
let _e116 = next[1u];
phi_191_ = (_e116 >= 0f);
}
let _e119 = phi_191_;
phi_199_ = _e119;
if _e119 {
let _e121 = next[0u];
let _e123 = (*grid)[0u];
phi_199_ = (_e121 < _e123);
}
let _e126 = phi_199_;
phi_207_ = _e126;
if _e126 {
let _e128 = next[1u];
let _e130 = (*grid)[1u];
phi_207_ = (_e128 < _e130);
}
let _e133 = phi_207_;
if _e133 {
let _e134 = key;
let _e135 = e;
param_2 = (_e134 + select(vec2<f32>(71f, 37f), vec2<f32>(0f, 0f), vec2((_e135 < 2i))));
let _e140 = hash((&param_2));
h = _e140;
let _e141 = h;
let _e144 = dir[0u];
let _e146 = dir[1u];
tab = ((_e141 < 0.5f) == ((_e144 + _e146) > 0f));
let _e150 = dir;
let _e151 = tab;
out1_ = (_e150 * select(-1f, 1f, _e151));
let _e155 = dir[1u];
let _e158 = dir[0u];
along = vec2<f32>(abs(_e155), abs(_e158));
let _e161 = dir;
let _e162 = halfSize_1;
let _e164 = along;
let _e165 = h;
edge = ((_e161 * _e162) + ((_e164 * (fract((_e165 * 2f)) - 0.5f)) * 0.16f));
let _e172 = (*p_2);
let _e173 = edge;
let _e175 = out1_;
let _e180 = (*p_2);
let _e181 = edge;
let _e183 = out1_;
let _e186 = dir;
let _e189 = along;
param_3 = ((_e180 - _e181) - (_e183 * 0.06f));
param_4 = ((abs(_e186) * 0.08f) + (_e189 * 0.085f));
let _e192 = boxDist((&param_3), (&param_4));
k = min((length(((_e172 - _e173) - (_e175 * 0.15f))) - 0.125f), _e192);
let _e194 = tab;
if _e194 {
let _e195 = tabs;
let _e196 = k;
tabs = min(_e195, _e196);
} else {
let _e198 = d;
let _e199 = k;
d = max(_e198, -(_e199));
}
}
continue;
} else {
break;
}
continuing {
let _e202 = e;
e = (_e202 + 1i);
}
}
let _e204 = d;
let _e205 = tabs;
return min(_e204, _e205);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var rows: f32;
var local_2: f32;
var cols: f32;
var local_3: f32;
var grid_1: vec2<f32>;
var aspect_1: f32;
var g: vec2<f32>;
var cell: vec2<f32>;
var boardSum: f32;
var allSum: f32;
var prio1_: f32;
var prio2_: f32;
var cov1_: f32;
var cov2_: f32;
var shade1_: f32;
var shade2_: f32;
var uv1_: vec2<f32>;
var uv2_: vec2<f32>;
var shadowAll: f32;
var seam: f32;
var i: i32;
var c_2: vec2<f32>;
var center: vec2<f32>;
var local_4: vec2<f32>;
var h_1: f32;
var param_5: vec2<f32>;
var diag: f32;
var delay: f32;
var t: f32;
var d0_: f32;
var param_6: vec2<f32>;
var param_7: vec2<f32>;
var param_8: vec2<f32>;
var param_9: f32;
var w: f32;
var lift: f32;
var fall: f32;
var s: f32;
var a: f32;
var off: vec2<f32>;
var rot: mat2x2<f32>;
var pl: vec2<f32>;
var dp: f32;
var param_10: vec2<f32>;
var param_11: vec2<f32>;
var param_12: vec2<f32>;
var param_13: f32;
var cov: f32;
var shade: f32;
var puv: vec2<f32>;
var sl: vec2<f32>;
var sh: f32;
var param_14: vec2<f32>;
var param_15: vec2<f32>;
var param_16: vec2<f32>;
var param_17: f32;
var prio: f32;
var base: vec4<f32>;
var param_18: vec2<f32>;
var param_19: vec2<f32>;
var p2_: vec4<f32>;
var param_20: vec2<f32>;
var p1_: vec4<f32>;
var param_21: vec2<f32>;
var phi_413_: bool;
var phi_421_: bool;
var phi_429_: bool;
let _e128 = (nsh.size.x / nsh.size.y);
if (_e128 < 1f) {
let _e131 = uniforms.pieces;
let _e133 = (nsh.size.x / nsh.size.y);
local_2 = floor(((_e131 / _e133) + 0.5f));
} else {
let _e138 = uniforms.pieces;
local_2 = _e138;
}
let _e139 = local_2;
rows = _e139;
let _e141 = (nsh.size.x / nsh.size.y);
if (_e141 < 1f) {
let _e144 = uniforms.pieces;
local_3 = _e144;
} else {
let _e146 = uniforms.pieces;
let _e148 = (nsh.size.x / nsh.size.y);
local_3 = floor(((_e146 * _e148) + 0.5f));
}
let _e152 = local_3;
cols = _e152;
let _e153 = cols;
let _e154 = rows;
grid_1 = vec2<f32>(_e153, _e154);
let _e157 = (nsh.size.x / nsh.size.y);
let _e158 = rows;
let _e160 = cols;
aspect_1 = ((_e157 * _e158) / _e160);
let _e162 = (*uv_2);
let _e163 = grid_1;
g = (_e162 * _e163);
let _e165 = g;
cell = floor(_e165);
boardSum = 0f;
allSum = 0f;
prio1_ = -1f;
prio2_ = -1f;
cov1_ = 0f;
cov2_ = 0f;
shade1_ = 1f;
shade2_ = 1f;
let _e167 = (*uv_2);
uv1_ = _e167;
let _e168 = (*uv_2);
uv2_ = _e168;
shadowAll = 0f;
seam = 1f;
i = 0i;
loop {
let _e169 = i;
if (_e169 < 9i) {
let _e171 = cell;
let _e172 = i;
let _e173 = f32(_e172);
let _e178 = i;
c_2 = ((_e171 + vec2<f32>((_e173 - (floor((_e173 / 3f)) * 3f)), floor((f32(_e178) / 3f)))) - vec2(1f));
let _e187 = c_2[0u];
let _e188 = (_e187 < 0f);
phi_413_ = _e188;
if !(_e188) {
let _e191 = c_2[1u];
phi_413_ = (_e191 < 0f);
}
let _e194 = phi_413_;
phi_421_ = _e194;
if !(_e194) {
let _e197 = c_2[0u];
let _e198 = cols;
phi_421_ = (_e197 >= _e198);
}
let _e201 = phi_421_;
phi_429_ = _e201;
if !(_e201) {
let _e204 = c_2[1u];
let _e205 = rows;
phi_429_ = (_e204 >= _e205);
}
let _e208 = phi_429_;
if _e208 {
continue;
}
let _e209 = c_2;
center = (_e209 + vec2(0.5f));
let _e212 = g;
let _e213 = center;
let _e215 = aspect_1;
local_4 = ((_e212 - _e213) * vec2<f32>(_e215, 1f));
let _e218 = c_2;
param_5 = (_e218 + vec2<f32>(13f, 7f));
let _e220 = hash((&param_5));
h_1 = _e220;
let _e222 = c_2[0u];
let _e223 = cols;
let _e227 = rows;
let _e230 = c_2[1u];
let _e232 = rows;
diag = (((_e222 / max((_e223 - 1f), 1f)) + (((_e227 - 1f) - _e230) / max((_e232 - 1f), 1f))) * 0.5f);
let _e238 = diag;
let _e239 = h_1;
let _e242 = diag;
let _e244 = diag;
delay = ((_e238 + (((1.2f * (_e239 - 0.5f)) * _e242) * (1f - _e244))) * 0.6f);
let _e250 = nsh.progress;
let _e251 = delay;
t = clamp(((_e250 - _e251) / 0.4f), 0f, 1f);
let _e255 = local_4;
param_6 = _e255;
let _e256 = c_2;
param_7 = _e256;
let _e257 = grid_1;
param_8 = _e257;
let _e258 = aspect_1;
param_9 = _e258;
let _e259 = pieceDist((&param_6), (&param_7), (&param_8), (&param_9));
d0_ = _e259;
let _e260 = d0_;
w = (1f - smoothstep(-0.01f, 0.01f, _e260));
let _e263 = w;
let _e264 = allSum;
allSum = (_e264 + _e263);
let _e266 = t;
if (_e266 <= 0f) {
let _e268 = w;
let _e269 = boardSum;
boardSum = (_e269 + _e268);
let _e271 = seam;
let _e272 = d0_;
seam = min(_e271, abs(_e272));
continue;
}
let _e275 = t;
lift = smoothstep(0f, 0.25f, _e275);
let _e277 = w;
let _e278 = t;
let _e282 = boardSum;
boardSum = (_e282 + (_e277 * (1f - smoothstep(0f, 0.1f, _e278))));
let _e284 = t;
fall = clamp(((_e284 - 0.2f) / 0.8f), 0f, 1f);
let _e288 = fall;
let _e289 = fall;
fall = (_e289 * _e288);
let _e291 = fall;
s = max((1f - _e291), 0.001f);
let _e294 = h_1;
let _e297 = fall;
a = (((_e294 - 0.5f) * 3f) * _e297);
let _e299 = fall;
off = vec2<f32>(0f, (-1.2f * _e299));
let _e302 = a;
let _e304 = a;
let _e307 = a;
let _e309 = a;
rot = mat2x2<f32>(vec2<f32>(cos(_e302), -(sin(_e304))), vec2<f32>(sin(_e307), cos(_e309)));
let _e314 = rot;
let _e315 = local_4;
let _e316 = off;
let _e319 = s;
pl = ((_e314 * (_e315 - _e316)) / vec2(_e319));
let _e322 = pl;
param_10 = _e322;
let _e323 = c_2;
param_11 = _e323;
let _e324 = grid_1;
param_12 = _e324;
let _e325 = aspect_1;
param_13 = _e325;
let _e326 = pieceDist((&param_10), (&param_11), (&param_12), (&param_13));
dp = _e326;
let _e327 = dp;
let _e328 = s;
let _e332 = s;
cov = ((1f - smoothstep(-0.01f, 0.01f, (_e327 * _e328))) * min((_e332 * 20f), 1f));
let _e336 = fall;
let _e339 = lift;
let _e341 = dp;
shade = ((1f - (0.5f * _e336)) * (1f - ((0.3f * _e339) * (1f - smoothstep(0f, 0.035f, -(_e341))))));
let _e348 = center;
let _e349 = pl;
let _e350 = aspect_1;
let _e354 = grid_1;
puv = ((_e348 + (_e349 / vec2<f32>(_e350, 1f))) / _e354);
let _e356 = rot;
let _e357 = local_4;
let _e358 = off;
let _e360 = lift;
let _e364 = s;
sl = ((_e356 * ((_e357 - _e358) - (vec2<f32>(0.08f, -0.1f) * _e360))) / vec2(_e364));
let _e367 = sl;
param_14 = _e367;
let _e368 = c_2;
param_15 = _e368;
let _e369 = grid_1;
param_16 = _e369;
let _e370 = aspect_1;
param_17 = _e370;
let _e371 = pieceDist((&param_14), (&param_15), (&param_16), (&param_17));
let _e372 = s;
let _e376 = lift;
let _e378 = fall;
let _e382 = uniforms.shadow;
sh = ((((1f - smoothstep(-0.05f, 0.12f, (_e371 * _e372))) * _e376) * (1f - _e378)) * _e382);
let _e384 = shadowAll;
let _e385 = sh;
let _e386 = w;
let _e387 = lift;
let _e389 = t;
let _e394 = uniforms.shadow;
shadowAll = max(_e384, max(_e385, (((_e386 * _e387) * (1f - smoothstep(0.2f, 0.5f, _e389))) * _e394)));
let _e398 = delay;
prio = _e398;
let _e399 = cov;
let _e401 = prio;
let _e402 = prio1_;
if ((_e399 > 0f) && (_e401 > _e402)) {
let _e405 = prio1_;
prio2_ = _e405;
let _e406 = cov1_;
cov2_ = _e406;
let _e407 = uv1_;
uv2_ = _e407;
let _e408 = shade1_;
shade2_ = _e408;
let _e409 = prio;
prio1_ = _e409;
let _e410 = cov;
cov1_ = _e410;
let _e411 = puv;
uv1_ = _e411;
let _e412 = shade;
shade1_ = _e412;
} else {
let _e413 = cov;
let _e415 = prio;
let _e416 = prio2_;
if ((_e413 > 0f) && (_e415 > _e416)) {
let _e419 = prio;
prio2_ = _e419;
let _e420 = cov;
cov2_ = _e420;
let _e421 = puv;
uv2_ = _e421;
let _e422 = shade;
shade2_ = _e422;
}
}
continue;
} else {
break;
}
continuing {
let _e423 = i;
i = (_e423 + 1i);
}
}
let _e425 = (*uv_2);
param_18 = _e425;
let _e426 = getToColor((&param_18));
let _e427 = (*uv_2);
param_19 = _e427;
let _e428 = getFromColor((&param_19));
let _e429 = boardSum;
let _e430 = allSum;
base = mix(_e426, _e428, vec4((_e429 / max(_e430, 0.001f))));
let _e435 = shadowAll;
let _e438 = nsh.progress;
let _e441 = seam;
let _e447 = base;
let _e449 = (_e447.xyz * ((1f - _e435) * (1f - ((0.4f * smoothstep(0f, 0.1f, _e438)) * (1f - smoothstep(0f, 0.015f, _e441))))));
base[0u] = _e449.x;
base[1u] = _e449.y;
base[2u] = _e449.z;
let _e456 = uv2_;
param_20 = _e456;
let _e457 = getFromColor((&param_20));
p2_ = _e457;
let _e458 = shade2_;
let _e459 = p2_;
let _e461 = (_e459.xyz * _e458);
p2_[0u] = _e461.x;
p2_[1u] = _e461.y;
p2_[2u] = _e461.z;
let _e468 = uv1_;
param_21 = _e468;
let _e469 = getFromColor((&param_21));
p1_ = _e469;
let _e470 = shade1_;
let _e471 = p1_;
let _e473 = (_e471.xyz * _e470);
p1_[0u] = _e473.x;
p1_[1u] = _e473.y;
p1_[2u] = _e473.z;
let _e480 = base;
let _e481 = p2_;
let _e482 = cov2_;
let _e485 = p1_;
let _e486 = cov1_;
return mix(mix(_e480, _e481, vec4(_e482)), _e485, vec4(_e486));
}
`,
  },
  Shatter: {
    author: "lbl",
    licence: "MIT",
    params: {
      center: { kind: "vector", value: [0.5, 0.5] },
      shards: { kind: "number", value: 6, min: 3, max: 8 },
      gravity: { kind: "number", value: 1, min: 0.5, max: 3 },
      seed: { kind: "number", value: 0 },
    },
    source: `// Shatter — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Shatter.glsl
// Author: lbl
// License: MIT
// Description: The outgoing image cracks like a pane of glass from an impact point, then its shards break loose from the impact outward, tumbling in 3D and falling away with gravity to reveal the incoming image behind
struct Uniforms {
center: vec2<f32>,
shards: f32,
gravity: f32,
seed: f32,
}
fn impact_u0028_() -> vec2<f32> {
let _e99 = uniforms.center;
let _e104 = (nsh.size.x / nsh.size.y);
return (clamp(_e99, vec2(0f), vec2(1f)) * vec2<f32>(_e104, 1f));
}
fn flash(q: ptr<function, vec2<f32>>) -> f32 {
var f: f32;
var d: vec2<f32>;
let _e102 = nsh.progress;
f = sin((3.1415927f * clamp((_e102 / 0.12f), 0f, 1f)));
let _e107 = (*q);
let _e108 = impact_u0028_();
d = (_e107 - _e108);
let _e110 = f;
let _e112 = d;
let _e113 = d;
let _e117 = nsh.progress;
return ((0.6f * _e110) * exp((-(dot(_e112, _e113)) / (0.004f + (0.02f * _e117)))));
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e100 = (*uv)[0u];
let _e102 = (*uv)[1u];
let _e105 = gl_to(vec2<f32>(_e100, (1f - _e102)));
return _e105;
}
fn side(q_1: ptr<function, vec2<f32>>, a: ptr<function, vec2<f32>>, b: ptr<function, vec2<f32>>) -> f32 {
var d_1: vec2<f32>;
let _e102 = (*b);
let _e103 = (*a);
d_1 = (_e102 - _e103);
let _e106 = d_1[0u];
let _e108 = (*q_1)[1u];
let _e110 = (*a)[1u];
let _e114 = d_1[1u];
let _e116 = (*q_1)[0u];
let _e118 = (*a)[0u];
let _e122 = d_1;
return (((_e106 * (_e108 - _e110)) - (_e114 * (_e116 - _e118))) / length(_e122));
}
fn triangleDist(q_2: ptr<function, vec2<f32>>, p0_: ptr<function, vec2<f32>>, p1_: ptr<function, vec2<f32>>, p2_: ptr<function, vec2<f32>>) -> f32 {
var param: vec2<f32>;
var param_1: vec2<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
var param_4: vec2<f32>;
var param_5: vec2<f32>;
var param_6: vec2<f32>;
var param_7: vec2<f32>;
var param_8: vec2<f32>;
let _e111 = (*q_2);
param = _e111;
let _e112 = (*p0_);
param_1 = _e112;
let _e113 = (*p1_);
param_2 = _e113;
let _e114 = side((&param), (&param_1), (&param_2));
let _e115 = (*q_2);
param_3 = _e115;
let _e116 = (*p1_);
param_4 = _e116;
let _e117 = (*p2_);
param_5 = _e117;
let _e118 = side((&param_3), (&param_4), (&param_5));
let _e120 = (*q_2);
param_6 = _e120;
let _e121 = (*p2_);
param_7 = _e121;
let _e122 = (*p0_);
param_8 = _e122;
let _e123 = side((&param_6), (&param_7), (&param_8));
return min(min(_e114, _e118), _e123);
}
fn rotate(v: ptr<function, vec3<f32>>, k: ptr<function, vec3<f32>>, c: ptr<function, f32>, s: ptr<function, f32>) -> vec3<f32> {
let _e102 = (*v);
let _e103 = (*c);
let _e105 = (*k);
let _e106 = (*v);
let _e108 = (*s);
let _e111 = (*k);
let _e112 = (*k);
let _e113 = (*v);
let _e116 = (*c);
return (((_e102 * _e103) + (cross(_e105, _e106) * _e108)) + ((_e111 * dot(_e112, _e113)) * (1f - _e116)));
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e100 = (*uv_1)[0u];
let _e102 = (*uv_1)[1u];
let _e105 = gl_from(vec2<f32>(_e100, (1f - _e102)));
return _e105;
}
fn releaseTime(mid: ptr<function, vec2<f32>>, dn: ptr<function, f32>, h: ptr<function, f32>, g: ptr<function, f32>, margin: ptr<function, f32>) -> f32 {
var latest: f32;
let _e105 = (*mid)[1u];
let _e106 = (*margin);
let _e109 = (*g);
latest = max((0.98f - sqrt(((2f * (_e105 + _e106)) / _e109))), 0.04f);
let _e114 = latest;
let _e116 = (*dn);
let _e119 = (*h);
return (0.04f + ((_e114 - 0.04f) * ((0.8f * pow(_e116, 0.8f)) + (0.2f * _e119))));
}
fn hash32(p: ptr<function, vec2<f32>>) -> vec3<f32> {
var p3_: vec3<f32>;
let _e100 = (*p);
p3_ = fract((_e100.xyx * vec3<f32>(0.1031f, 0.103f, 0.0973f)));
let _e104 = p3_;
let _e105 = p3_;
let _e110 = p3_;
p3_ = (_e110 + vec3(dot(_e104, (_e105.yxz + vec3(33.33f)))));
let _e113 = p3_;
let _e115 = p3_;
let _e118 = p3_;
return fract(((_e113.xxy + _e115.yzz) * _e118.zyx));
}
fn seedOffset_u0028_() -> vec2<f32> {
let _e99 = uniforms.seed;
return (vec2<f32>(37f, 17f) * floor(_e99));
}
fn diagonalUp(c_1: ptr<function, vec2<f32>>) -> bool {
var param_9: vec2<f32>;
let _e100 = (*c_1);
let _e101 = seedOffset_u0028_();
param_9 = ((_e100 + _e101) + vec2(0.5f));
let _e105 = hash32((&param_9));
return (_e105.z > 0.5f);
}
fn cellSize_u0028_() -> f32 {
let _e99 = uniforms.shards;
return (1f / clamp(_e99, 3f, 8f));
}
fn corner(p_1: ptr<function, vec2<f32>>) -> vec2<f32> {
var param_10: vec2<f32>;
let _e100 = (*p_1);
let _e101 = (*p_1);
let _e102 = seedOffset_u0028_();
param_10 = (_e101 + _e102);
let _e104 = hash32((&param_10));
let _e111 = cellSize_u0028_();
return ((_e100 + (((_e104.xy * 2f) - vec2(1f)) * 0.32f)) * _e111);
}
fn locate(q_3: ptr<function, vec2<f32>>) -> vec4<f32> {
var c_2: vec2<f32>;
var i: i32;
var a_1: vec2<f32>;
var param_11: vec2<f32>;
var b_1: vec2<f32>;
var param_12: vec2<f32>;
var cc: vec2<f32>;
var param_13: vec2<f32>;
var d_2: vec2<f32>;
var param_14: vec2<f32>;
var param_15: vec2<f32>;
var param_16: vec2<f32>;
var param_17: vec2<f32>;
var local: f32;
var param_18: vec2<f32>;
var param_19: vec2<f32>;
var param_20: vec2<f32>;
var param_21: vec2<f32>;
var param_22: vec2<f32>;
var param_23: vec2<f32>;
var param_24: vec2<f32>;
var param_25: vec2<f32>;
var param_26: vec2<f32>;
var param_27: vec2<f32>;
var local_1: f32;
var param_28: vec2<f32>;
var param_29: vec2<f32>;
var param_30: vec2<f32>;
var param_31: vec2<f32>;
var param_32: vec2<f32>;
var param_33: vec2<f32>;
var param_34: vec2<f32>;
var up: bool;
var param_35: vec2<f32>;
var d0_: f32;
var local_2: f32;
var param_36: vec2<f32>;
var param_37: vec2<f32>;
var param_38: vec2<f32>;
var param_39: vec2<f32>;
var param_40: vec2<f32>;
var param_41: vec2<f32>;
var param_42: vec2<f32>;
var param_43: vec2<f32>;
var d1_: f32;
var local_3: f32;
var param_44: vec2<f32>;
var param_45: vec2<f32>;
var param_46: vec2<f32>;
var param_47: vec2<f32>;
var param_48: vec2<f32>;
var param_49: vec2<f32>;
var param_50: vec2<f32>;
var param_51: vec2<f32>;
let _e153 = (*q_3);
let _e154 = cellSize_u0028_();
c_2 = floor((_e153 / vec2(_e154)));
i = 0i;
loop {
let _e158 = i;
if (_e158 < 2i) {
let _e160 = c_2;
param_11 = _e160;
let _e161 = corner((&param_11));
a_1 = _e161;
let _e162 = c_2;
param_12 = (_e162 + vec2<f32>(1f, 0f));
let _e164 = corner((&param_12));
b_1 = _e164;
let _e165 = c_2;
param_13 = (_e165 + vec2(1f));
let _e168 = corner((&param_13));
cc = _e168;
let _e169 = c_2;
param_14 = (_e169 + vec2<f32>(0f, 1f));
let _e171 = corner((&param_14));
d_2 = _e171;
let _e172 = (*q_3);
param_15 = _e172;
let _e173 = d_2;
param_16 = _e173;
let _e174 = a_1;
param_17 = _e174;
let _e175 = side((&param_15), (&param_16), (&param_17));
if (_e175 < 0f) {
local = -1f;
} else {
let _e177 = (*q_3);
param_18 = _e177;
let _e178 = b_1;
param_19 = _e178;
let _e179 = cc;
param_20 = _e179;
let _e180 = side((&param_18), (&param_19), (&param_20));
local = select(0f, 1f, (_e180 < 0f));
}
let _e183 = local;
let _e185 = c_2[0u];
c_2[0u] = (_e185 + _e183);
let _e188 = c_2;
param_21 = _e188;
let _e189 = corner((&param_21));
a_1 = _e189;
let _e190 = c_2;
param_22 = (_e190 + vec2<f32>(1f, 0f));
let _e192 = corner((&param_22));
b_1 = _e192;
let _e193 = c_2;
param_23 = (_e193 + vec2(1f));
let _e196 = corner((&param_23));
cc = _e196;
let _e197 = c_2;
param_24 = (_e197 + vec2<f32>(0f, 1f));
let _e199 = corner((&param_24));
d_2 = _e199;
let _e200 = (*q_3);
param_25 = _e200;
let _e201 = a_1;
param_26 = _e201;
let _e202 = b_1;
param_27 = _e202;
let _e203 = side((&param_25), (&param_26), (&param_27));
if (_e203 < 0f) {
local_1 = -1f;
} else {
let _e205 = (*q_3);
param_28 = _e205;
let _e206 = cc;
param_29 = _e206;
let _e207 = d_2;
param_30 = _e207;
let _e208 = side((&param_28), (&param_29), (&param_30));
local_1 = select(0f, 1f, (_e208 < 0f));
}
let _e211 = local_1;
let _e213 = c_2[1u];
c_2[1u] = (_e213 + _e211);
continue;
} else {
break;
}
continuing {
let _e216 = i;
i = (_e216 + 1i);
}
}
let _e218 = c_2;
param_31 = _e218;
let _e219 = corner((&param_31));
a_1 = _e219;
let _e220 = c_2;
param_32 = (_e220 + vec2<f32>(1f, 0f));
let _e222 = corner((&param_32));
b_1 = _e222;
let _e223 = c_2;
param_33 = (_e223 + vec2(1f));
let _e226 = corner((&param_33));
cc = _e226;
let _e227 = c_2;
param_34 = (_e227 + vec2<f32>(0f, 1f));
let _e229 = corner((&param_34));
d_2 = _e229;
let _e230 = c_2;
param_35 = _e230;
let _e231 = diagonalUp((&param_35));
up = _e231;
let _e232 = up;
if _e232 {
let _e233 = (*q_3);
param_36 = _e233;
let _e234 = a_1;
param_37 = _e234;
let _e235 = b_1;
param_38 = _e235;
let _e236 = cc;
param_39 = _e236;
let _e237 = triangleDist((&param_36), (&param_37), (&param_38), (&param_39));
local_2 = _e237;
} else {
let _e238 = (*q_3);
param_40 = _e238;
let _e239 = a_1;
param_41 = _e239;
let _e240 = b_1;
param_42 = _e240;
let _e241 = d_2;
param_43 = _e241;
let _e242 = triangleDist((&param_40), (&param_41), (&param_42), (&param_43));
local_2 = _e242;
}
let _e243 = local_2;
d0_ = _e243;
let _e244 = up;
if _e244 {
let _e245 = (*q_3);
param_44 = _e245;
let _e246 = a_1;
param_45 = _e246;
let _e247 = cc;
param_46 = _e247;
let _e248 = d_2;
param_47 = _e248;
let _e249 = triangleDist((&param_44), (&param_45), (&param_46), (&param_47));
local_3 = _e249;
} else {
let _e250 = (*q_3);
param_48 = _e250;
let _e251 = b_1;
param_49 = _e251;
let _e252 = cc;
param_50 = _e252;
let _e253 = d_2;
param_51 = _e253;
let _e254 = triangleDist((&param_48), (&param_49), (&param_50), (&param_51));
local_3 = _e254;
}
let _e255 = local_3;
d1_ = _e255;
let _e256 = c_2;
let _e257 = d1_;
let _e258 = d0_;
let _e261 = d0_;
let _e262 = d1_;
return vec4<f32>(_e256.x, _e256.y, select(0f, 1f, (_e257 > _e258)), abs(max(_e261, _e262)));
}
fn fallMargin_u0028_() -> f32 {
let _e98 = cellSize_u0028_();
return (0.1f + (1.5f * _e98));
}
fn reach_u0028_() -> f32 {
var c_3: vec2<f32>;
let _e99 = impact_u0028_();
c_3 = _e99;
let _e100 = c_3;
let _e102 = (nsh.size.x / nsh.size.y);
let _e104 = c_3;
return length(max(_e100, (vec2<f32>(_e102, 1f) - _e104)));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var s_1: f32;
var a_2: vec2<f32>;
var eye: vec3<f32>;
var ray: vec3<f32>;
var light: vec3<f32>;
var halfway: vec3<f32>;
var g_1: f32;
var imp: vec2<f32>;
var rch: f32;
var margin_1: f32;
var crackTime: f32;
var pane: vec4<f32>;
var paneDepth: f32;
var here: vec4<f32>;
var param_52: vec2<f32>;
var hc: vec2<f32>;
var ha: vec2<f32>;
var param_53: vec2<f32>;
var hb: vec2<f32>;
var param_54: vec2<f32>;
var hcc: vec2<f32>;
var param_55: vec2<f32>;
var hd: vec2<f32>;
var param_56: vec2<f32>;
var hup: bool;
var param_57: vec2<f32>;
var hcenter: vec2<f32>;
var local_4: vec2<f32>;
var local_5: vec2<f32>;
var local_6: vec2<f32>;
var hh: vec3<f32>;
var param_58: vec2<f32>;
var param_59: vec2<f32>;
var param_60: f32;
var param_61: f32;
var param_62: f32;
var param_63: f32;
var col: vec4<f32>;
var param_64: vec2<f32>;
var crack: f32;
var tilt: f32;
var n: vec3<f32>;
var param_65: vec3<f32>;
var param_66: vec3<f32>;
var param_67: f32;
var param_68: f32;
var line: f32;
var t1_: f32;
var t2_: f32;
var c1_: vec4<f32>;
var c2_: vec4<f32>;
var a1_: f32;
var a2_: f32;
var shadow: f32;
var look: vec2<f32>;
var g0_: vec2<f32>;
var rows: f32;
var j0_: f32;
var highest: f32;
var raySq: f32;
var ci: i32;
var cd: vec2<f32>;
var param_69: vec2<f32>;
var ccc: vec2<f32>;
var param_70: vec2<f32>;
var ri: i32;
var c_4: vec2<f32>;
var ca: vec2<f32>;
var cb: vec2<f32>;
var param_71: vec2<f32>;
var param_72: vec2<f32>;
var up_1: bool;
var param_73: vec2<f32>;
var k_1: i32;
var p0_1: vec2<f32>;
var p1_1: vec2<f32>;
var p2_1: vec2<f32>;
var mid_1: vec2<f32>;
var h1_: vec3<f32>;
var param_74: vec2<f32>;
var away: vec2<f32>;
var dist: f32;
var dn_1: f32;
var e: f32;
var param_75: vec2<f32>;
var param_76: f32;
var param_77: f32;
var param_78: f32;
var param_79: f32;
var d0_1: vec2<f32>;
var d1_1: vec2<f32>;
var d2_: vec2<f32>;
var size2_: f32;
var near: f32;
var vel: vec3<f32>;
var pos: vec3<f32>;
var missed: vec3<f32>;
var unlit: vec3<f32>;
var seen: bool;
var lit: bool;
var h2_: vec3<f32>;
var param_80: vec2<f32>;
var axis: vec3<f32>;
var angle: f32;
var cs: f32;
var sn: f32;
var n_1: vec3<f32>;
var param_81: vec3<f32>;
var param_82: vec3<f32>;
var param_83: f32;
var param_84: f32;
var rel: f32;
var den: f32;
var t: f32;
var q_4: vec2<f32>;
var param_85: vec3<f32>;
var param_86: vec3<f32>;
var param_87: f32;
var param_88: f32;
var border: f32;
var inside: f32;
var param_89: vec2<f32>;
var param_90: vec2<f32>;
var param_91: vec2<f32>;
var param_92: vec2<f32>;
var ed: f32;
var nf: vec3<f32>;
var local_7: vec3<f32>;
var col_1: vec4<f32>;
var param_93: vec2<f32>;
var glint: f32;
var line_1: f32;
var bevel: f32;
var cover: f32;
var lden: f32;
var ts: f32;
var qs: vec2<f32>;
var param_94: vec3<f32>;
var param_95: vec3<f32>;
var param_96: f32;
var param_97: f32;
var eds: f32;
var param_98: vec2<f32>;
var param_99: vec2<f32>;
var param_100: vec2<f32>;
var param_101: vec2<f32>;
var back: vec4<f32>;
var param_102: vec2<f32>;
var color: vec4<f32>;
var param_103: vec2<f32>;
var phi_989_: bool;
let _e249 = cellSize_u0028_();
s_1 = _e249;
let _e251 = (*uv_2)[0u];
let _e253 = (nsh.size.x / nsh.size.y);
let _e256 = (*uv_2)[1u];
a_2 = vec2<f32>((_e251 * _e253), _e256);
let _e259 = (nsh.size.x / nsh.size.y);
eye = vec3<f32>((0.5f * _e259), 0.5f, -2.5f);
let _e262 = a_2;
let _e266 = eye;
ray = (vec3<f32>(_e262.x, _e262.y, 0f) - _e266);
light = vec3<f32>(-0.29319772f, 0.46073928f, -0.8377078f);
let _e268 = light;
let _e269 = ray;
halfway = normalize((_e268 - normalize(_e269)));
let _e274 = uniforms.gravity;
g_1 = (12f * clamp(_e274, 0.5f, 3f));
let _e277 = impact_u0028_();
imp = _e277;
let _e278 = reach_u0028_();
rch = _e278;
let _e279 = fallMargin_u0028_();
margin_1 = _e279;
let _e280 = margin_1;
let _e283 = g_1;
crackTime = clamp((0.6f * (0.94f - sqrt(((2f * (1f + _e280)) / _e283)))), 0.05f, 0.22f);
pane = vec4<f32>(0f, 0f, 0f, 0f);
paneDepth = 1000000000f;
let _e289 = a_2;
param_52 = _e289;
let _e290 = locate((&param_52));
here = _e290;
let _e291 = here;
hc = _e291.xy;
let _e293 = hc;
param_53 = _e293;
let _e294 = corner((&param_53));
ha = _e294;
let _e295 = hc;
param_54 = (_e295 + vec2<f32>(1f, 0f));
let _e297 = corner((&param_54));
hb = _e297;
let _e298 = hc;
param_55 = (_e298 + vec2(1f));
let _e301 = corner((&param_55));
hcc = _e301;
let _e302 = hc;
param_56 = (_e302 + vec2<f32>(0f, 1f));
let _e304 = corner((&param_56));
hd = _e304;
let _e305 = hc;
param_57 = _e305;
let _e306 = diagonalUp((&param_57));
hup = _e306;
let _e308 = here[2u];
if (_e308 < 0.5f) {
let _e310 = hup;
if _e310 {
let _e311 = ha;
let _e312 = hb;
let _e314 = hcc;
local_5 = ((_e311 + _e312) + _e314);
} else {
let _e316 = ha;
let _e317 = hb;
let _e319 = hd;
local_5 = ((_e316 + _e317) + _e319);
}
let _e321 = local_5;
local_4 = _e321;
} else {
let _e322 = hup;
if _e322 {
let _e323 = ha;
let _e324 = hcc;
let _e326 = hd;
local_6 = ((_e323 + _e324) + _e326);
} else {
let _e328 = hb;
let _e329 = hcc;
let _e331 = hd;
local_6 = ((_e328 + _e329) + _e331);
}
let _e333 = local_6;
local_4 = _e333;
}
let _e334 = local_4;
hcenter = _e334;
let _e335 = hc;
let _e337 = here[2u];
let _e341 = seedOffset_u0028_();
param_58 = ((_e335 + (vec2<f32>(0.31f, 0.57f) * (_e337 + 1f))) + _e341);
let _e343 = hash32((&param_58));
hh = _e343;
let _e344 = hcenter;
hcenter = (_e344 / vec2(3f));
let _e348 = nsh.progress;
let _e349 = hcenter;
let _e350 = imp;
let _e353 = rch;
let _e356 = hcenter;
param_59 = _e356;
param_60 = clamp((length((_e349 - _e350)) / _e353), 0f, 1f);
let _e358 = hh[0u];
param_61 = _e358;
let _e359 = g_1;
param_62 = _e359;
let _e360 = margin_1;
param_63 = _e360;
let _e361 = releaseTime((&param_59), (&param_60), (&param_61), (&param_62), (&param_63));
if (_e348 < _e361) {
let _e363 = (*uv_2);
param_64 = _e363;
let _e364 = getFromColor((&param_64));
col = _e364;
let _e366 = nsh.progress;
let _e367 = crackTime;
let _e368 = a_2;
let _e369 = imp;
let _e373 = rch;
crack = clamp(((_e366 - ((_e367 * length((_e368 - _e369))) / _e373)) / 0.03f), 0f, 1f);
let _e378 = crack;
let _e381 = hh[0u];
tilt = ((0.06f * _e378) * (_e381 - 0.5f));
let _e384 = hh;
let _e387 = (_e384.yz - vec2(0.5f));
let _e394 = tilt;
let _e396 = tilt;
param_65 = vec3<f32>(0f, 0f, -1f);
param_66 = normalize((vec3<f32>(_e387.x, _e387.y, 0f) + vec3(0.0001f)));
param_67 = cos(_e394);
param_68 = sin(_e396);
let _e398 = rotate((&param_65), (&param_66), (&param_67), (&param_68));
n = _e398;
let _e399 = n;
let _e400 = light;
let _e403 = light[2u];
let _e407 = col;
let _e409 = (_e407.xyz * (1f + (1.2f * (dot(_e399, _e400) + _e403))));
col[0u] = _e409.x;
col[1u] = _e409.y;
col[2u] = _e409.z;
let _e416 = crack;
let _e418 = n;
let _e419 = halfway;
let _e425 = col[3u];
let _e427 = col;
let _e430 = (_e427.xyz + vec3((((_e416 * 0.35f) * pow(max(dot(_e418, _e419), 0f), 400f)) * _e425)));
col[0u] = _e430.x;
col[1u] = _e430.y;
col[2u] = _e430.z;
let _e437 = crack;
let _e439 = here[3u];
line = (_e437 * (1f - smoothstep(0f, 0.0025f, _e439)));
let _e443 = col;
let _e446 = col[3u];
let _e448 = line;
let _e451 = mix(_e443.xyz, (vec3<f32>(0.95f, 0.98f, 1f) * _e446), vec3((0.85f * _e448)));
col[0u] = _e451.x;
col[1u] = _e451.y;
col[2u] = _e451.z;
let _e458 = col;
pane = _e458;
paneDepth = 1f;
}
t1_ = 1000000000f;
t2_ = 1000000000f;
c1_ = vec4<f32>(0f, 0f, 0f, 0f);
c2_ = vec4<f32>(0f, 0f, 0f, 0f);
a1_ = 0f;
a2_ = 0f;
shadow = 0f;
let _e459 = a_2;
let _e461 = nsh.progress;
let _e463 = a_2;
let _e464 = imp;
let _e467 = rch;
let _e471 = a_2;
let _e472 = eye;
let _e477 = nsh.progress;
look = ((_e459 - (((_e463 - _e464) * (0.06f * _e461)) / vec2(_e467))) - (((_e471 - _e472.xy) * 0.06f) * _e477));
let _e480 = look;
let _e481 = s_1;
g0_ = (floor((_e480 / vec2(_e481))) - vec2(1f));
let _e487 = s_1;
rows = ceil((1f / _e487));
let _e491 = g0_[1u];
j0_ = max(_e491, -1f);
let _e494 = g0_[1u];
let _e495 = g_1;
let _e498 = nsh.progress;
let _e501 = nsh.progress;
let _e504 = nsh.progress;
let _e507 = s_1;
highest = (_e494 + min(10.5f, (4f + (((((0.5f * _e495) * _e498) * _e501) + (0.25f * _e504)) / _e507))));
let _e512 = ray;
let _e513 = ray;
raySq = dot(_e512, _e513);
ci = 0i;
loop {
let _e515 = ci;
if (_e515 < 3i) {
let _e518 = g0_[0u];
let _e519 = ci;
let _e522 = j0_;
param_69 = vec2<f32>((_e518 + f32(_e519)), _e522);
let _e524 = corner((&param_69));
cd = _e524;
let _e526 = g0_[0u];
let _e527 = ci;
let _e531 = j0_;
param_70 = vec2<f32>(((_e526 + f32(_e527)) + 1f), _e531);
let _e533 = corner((&param_70));
ccc = _e533;
ri = 0i;
loop {
let _e534 = ri;
if (_e534 < 11i) {
let _e537 = g0_[0u];
let _e538 = ci;
let _e541 = j0_;
let _e542 = ri;
c_4 = vec2<f32>((_e537 + f32(_e538)), (_e541 + f32(_e542)));
let _e547 = c_4[1u];
let _e548 = rows;
let _e549 = (_e547 > _e548);
phi_989_ = _e549;
if !(_e549) {
let _e552 = c_4[1u];
let _e553 = highest;
phi_989_ = (_e552 > _e553);
}
let _e556 = phi_989_;
if _e556 {
break;
}
let _e557 = cd;
ca = _e557;
let _e558 = ccc;
cb = _e558;
let _e559 = c_4;
param_71 = (_e559 + vec2<f32>(0f, 1f));
let _e561 = corner((&param_71));
cd = _e561;
let _e562 = c_4;
param_72 = (_e562 + vec2(1f));
let _e565 = corner((&param_72));
ccc = _e565;
let _e566 = c_4;
param_73 = _e566;
let _e567 = diagonalUp((&param_73));
up_1 = _e567;
k_1 = 0i;
loop {
let _e568 = k_1;
if (_e568 < 2i) {
let _e570 = k_1;
let _e572 = up_1;
let _e575 = cb;
let _e576 = ca;
p0_1 = select(_e576, _e575, vec2(((_e570 == 1i) && !(_e572))));
let _e579 = k_1;
let _e581 = cb;
let _e582 = ccc;
p1_1 = select(_e582, _e581, vec2((_e579 == 0i)));
let _e585 = k_1;
let _e587 = up_1;
let _e589 = ccc;
let _e590 = cd;
p2_1 = select(_e590, _e589, vec2(((_e585 == 0i) && _e587)));
let _e593 = p0_1;
let _e594 = p1_1;
let _e596 = p2_1;
mid_1 = (((_e593 + _e594) + _e596) / vec2(3f));
let _e600 = c_4;
let _e601 = k_1;
let _e606 = seedOffset_u0028_();
param_74 = ((_e600 + (vec2<f32>(0.31f, 0.57f) * f32((_e601 + 1i)))) + _e606);
let _e608 = hash32((&param_74));
h1_ = _e608;
let _e609 = mid_1;
let _e610 = imp;
away = (_e609 - _e610);
let _e612 = away;
dist = length(_e612);
let _e614 = dist;
let _e615 = rch;
dn_1 = clamp((_e614 / _e615), 0f, 1f);
let _e619 = nsh.progress;
let _e620 = mid_1;
param_75 = _e620;
let _e621 = dn_1;
param_76 = _e621;
let _e623 = h1_[0u];
param_77 = _e623;
let _e624 = g_1;
param_78 = _e624;
let _e625 = margin_1;
param_79 = _e625;
let _e626 = releaseTime((&param_75), (&param_76), (&param_77), (&param_78), (&param_79));
e = (_e619 - _e626);
let _e628 = e;
if (_e628 <= 0f) {
continue;
}
let _e630 = p0_1;
let _e631 = mid_1;
d0_1 = (_e630 - _e631);
let _e633 = p1_1;
let _e634 = mid_1;
d1_1 = (_e633 - _e634);
let _e636 = p2_1;
let _e637 = mid_1;
d2_ = (_e636 - _e637);
let _e639 = d0_1;
let _e640 = d0_1;
let _e642 = d1_1;
let _e643 = d1_1;
let _e645 = d2_;
let _e646 = d2_;
size2_ = max(dot(_e639, _e640), max(dot(_e642, _e643), dot(_e645, _e646)));
let _e651 = mid_1[1u];
let _e652 = g_1;
let _e654 = e;
let _e656 = e;
let _e660 = a_2[1u];
let _e663 = size2_;
let _e666 = e;
if (abs(((_e651 - (((0.5f * _e652) * _e654) * _e656)) - _e660)) > ((1.25f * sqrt(_e663)) + (0.36f * _e666))) {
continue;
}
let _e670 = dn_1;
near = (1f - _e670);
let _e672 = away;
let _e673 = dist;
let _e678 = h1_[1u];
let _e682 = near;
let _e684 = (((_e672 / vec2(max(_e673, 0.001f))) * (0.03f + (0.08f * _e678))) * (0.4f + _e682));
let _e685 = near;
let _e688 = h1_[2u];
vel = vec3<f32>(_e684.x, _e684.y, -((0.05f + ((0.2f * _e685) * _e688))));
let _e695 = mid_1;
let _e699 = vel;
let _e700 = e;
let _e703 = g_1;
let _e705 = e;
let _e707 = e;
pos = ((vec3<f32>(_e695.x, _e695.y, 0f) + (_e699 * _e700)) - vec3<f32>(0f, (((0.5f * _e703) * _e705) * _e707), 0f));
let _e712 = pos[1u];
let _e713 = s_1;
if ((_e712 + (1.5f * _e713)) < -0.05f) {
continue;
}
let _e717 = pos;
let _e718 = eye;
let _e720 = ray;
missed = cross((_e717 - _e718), _e720);
let _e722 = pos;
let _e723 = a_2;
let _e728 = light;
unlit = cross((_e722 - vec3<f32>(_e723.x, _e723.y, 0f)), _e728);
let _e730 = missed;
let _e731 = missed;
let _e733 = size2_;
let _e734 = raySq;
seen = (dot(_e730, _e731) < (_e733 * _e734));
let _e737 = unlit;
let _e738 = unlit;
let _e740 = size2_;
lit = (dot(_e737, _e738) < _e740);
let _e742 = seen;
let _e744 = lit;
if (!(_e742) && !(_e744)) {
continue;
}
let _e747 = c_4;
let _e748 = k_1;
let _e753 = seedOffset_u0028_();
param_80 = ((_e747 + (vec2<f32>(0.73f, 0.19f) * f32((_e748 + 1i)))) + _e753);
let _e755 = hash32((&param_80));
h2_ = _e755;
let _e757 = h2_[0u];
let _e760 = h2_[1u];
let _e763 = h2_[2u];
axis = normalize((vec3<f32>((_e757 - 0.5f), (_e760 - 0.5f), (0.3f * (_e763 - 0.5f))) + vec3(0.0001f)));
let _e771 = h2_[2u];
let _e775 = h2_[0u];
let _e779 = e;
angle = (((3f + (5f * _e771)) * select(1f, -1f, (_e775 < 0.5f))) * _e779);
let _e781 = angle;
cs = cos(_e781);
let _e783 = angle;
sn = sin(_e783);
param_81 = vec3<f32>(0f, 0f, -1f);
let _e785 = axis;
param_82 = _e785;
let _e786 = cs;
param_83 = _e786;
let _e787 = sn;
param_84 = _e787;
let _e788 = rotate((&param_81), (&param_82), (&param_83), (&param_84));
n_1 = _e788;
let _e789 = e;
rel = smoothstep(0f, 0.04f, _e789);
let _e791 = ray;
let _e792 = n_1;
den = dot(_e791, _e792);
let _e794 = pos;
let _e795 = eye;
let _e797 = n_1;
let _e799 = den;
let _e802 = den;
t = (dot((_e794 - _e795), _e797) / select(0.0001f, _e802, (abs(_e799) > 0.0001f)));
let _e805 = seen;
let _e806 = t;
let _e809 = t;
let _e810 = t2_;
let _e813 = t;
let _e814 = paneDepth;
if (((_e805 && (_e806 > 0f)) && (_e809 < _e810)) && (_e813 < _e814)) {
let _e817 = mid_1;
let _e818 = eye;
let _e819 = t;
let _e820 = ray;
let _e823 = pos;
let _e825 = sn;
param_85 = ((_e818 + (_e820 * _e819)) - _e823);
let _e827 = axis;
param_86 = _e827;
let _e828 = cs;
param_87 = _e828;
param_88 = -(_e825);
let _e829 = rotate((&param_85), (&param_86), (&param_87), (&param_88));
q_4 = (_e817 + _e829.xy);
let _e833 = q_4[0u];
let _e835 = (nsh.size.x / nsh.size.y);
let _e837 = q_4[0u];
let _e841 = q_4[1u];
let _e843 = q_4[1u];
border = min(min(_e833, (_e835 - _e837)), min(_e841, (1f - _e843)));
let _e847 = q_4;
param_89 = _e847;
let _e848 = p0_1;
param_90 = _e848;
let _e849 = p1_1;
param_91 = _e849;
let _e850 = p2_1;
param_92 = _e850;
let _e851 = triangleDist((&param_89), (&param_90), (&param_91), (&param_92));
inside = _e851;
let _e852 = inside;
let _e853 = border;
ed = min(_e852, _e853);
let _e855 = ed;
if (_e855 > 0f) {
let _e857 = den;
if (_e857 > 0f) {
let _e859 = n_1;
local_7 = -(_e859);
} else {
let _e861 = n_1;
local_7 = _e861;
}
let _e862 = local_7;
nf = _e862;
let _e864 = q_4[0u];
let _e866 = (nsh.size.x / nsh.size.y);
let _e869 = q_4[1u];
param_93 = vec2<f32>((_e864 / _e866), _e869);
let _e871 = getFromColor((&param_93));
col_1 = _e871;
let _e872 = nf;
let _e873 = light;
let _e876 = light[2u];
let _e880 = rel;
let _e882 = col_1;
let _e884 = (_e882.xyz * mix(1f, clamp((dot(_e872, _e873) / -(_e876)), 0.45f, 1.1f), _e880));
col_1[0u] = _e884.x;
col_1[1u] = _e884.y;
col_1[2u] = _e884.z;
let _e891 = nf;
let _e892 = halfway;
glint = max(dot(_e891, _e892), 0f);
let _e895 = rel;
let _e897 = glint;
let _e901 = col_1[3u];
let _e903 = col_1;
let _e906 = (_e903.xyz + vec3((((_e895 * 0.3f) * pow(_e897, 60f)) * _e901)));
col_1[0u] = _e906.x;
col_1[1u] = _e906.y;
col_1[2u] = _e906.z;
let _e913 = inside;
let _e917 = rel;
line_1 = ((0.85f * (1f - smoothstep(0f, 0.0025f, _e913))) * (1f - _e917));
let _e920 = rel;
let _e922 = ed;
let _e926 = glint;
bevel = (((0.8f * _e920) * (1f - smoothstep(0f, 0.006f, _e922))) * (0.3f + (0.7f * pow(_e926, 6f))));
let _e931 = col_1;
let _e934 = col_1[3u];
let _e936 = line_1;
let _e937 = bevel;
let _e940 = mix(_e931.xyz, (vec3<f32>(0.92f, 0.97f, 0.97f) * _e934), vec3(max(_e936, _e937)));
col_1[0u] = _e940.x;
col_1[1u] = _e940.y;
col_1[2u] = _e940.z;
let _e947 = ed;
let _e949 = rel;
cover = mix(1f, smoothstep(0f, 0.0024f, _e947), _e949);
let _e951 = t;
let _e952 = t1_;
if (_e951 < _e952) {
let _e954 = t1_;
t2_ = _e954;
let _e955 = c1_;
c2_ = _e955;
let _e956 = a1_;
a2_ = _e956;
let _e957 = t;
t1_ = _e957;
let _e958 = col_1;
c1_ = _e958;
let _e959 = cover;
a1_ = _e959;
} else {
let _e960 = t;
t2_ = _e960;
let _e961 = col_1;
c2_ = _e961;
let _e962 = cover;
a2_ = _e962;
}
}
}
let _e963 = light;
let _e964 = n_1;
lden = dot(_e963, _e964);
let _e966 = pos;
let _e967 = a_2;
let _e972 = n_1;
let _e974 = lden;
let _e977 = lden;
ts = (dot((_e966 - vec3<f32>(_e967.x, _e967.y, 0f)), _e972) / select(0.0001f, _e977, (abs(_e974) > 0.0001f)));
let _e980 = lit;
let _e981 = ts;
if (_e980 && (_e981 > 0f)) {
let _e984 = mid_1;
let _e985 = a_2;
let _e989 = ts;
let _e990 = light;
let _e993 = pos;
let _e995 = sn;
param_94 = ((vec3<f32>(_e985.x, _e985.y, 0f) + (_e990 * _e989)) - _e993);
let _e997 = axis;
param_95 = _e997;
let _e998 = cs;
param_96 = _e998;
param_97 = -(_e995);
let _e999 = rotate((&param_94), (&param_95), (&param_96), (&param_97));
qs = (_e984 + _e999.xy);
let _e1002 = qs;
param_98 = _e1002;
let _e1003 = p0_1;
param_99 = _e1003;
let _e1004 = p1_1;
param_100 = _e1004;
let _e1005 = p2_1;
param_101 = _e1005;
let _e1006 = triangleDist((&param_98), (&param_99), (&param_100), (&param_101));
let _e1008 = qs[0u];
let _e1010 = (nsh.size.x / nsh.size.y);
let _e1012 = qs[0u];
let _e1016 = qs[1u];
let _e1018 = qs[1u];
eds = min(_e1006, min(min(_e1008, (_e1010 - _e1012)), min(_e1016, (1f - _e1018))));
let _e1023 = eds;
if (_e1023 > 0f) {
let _e1025 = shadow;
let _e1026 = rel;
let _e1027 = ts;
let _e1030 = eds;
let _e1034 = ts;
shadow = max(_e1025, (((_e1026 * smoothstep(0f, (0.004f + (0.08f * _e1027)), _e1030)) * 0.45f) * (1f - smoothstep(0.1f, 0.9f, _e1034))));
}
}
continue;
} else {
break;
}
continuing {
let _e1039 = k_1;
k_1 = (_e1039 + 1i);
}
}
continue;
} else {
break;
}
continuing {
let _e1041 = ri;
ri = (_e1041 + 1i);
}
}
continue;
} else {
break;
}
continuing {
let _e1043 = ci;
ci = (_e1043 + 1i);
}
}
let _e1045 = (*uv_2);
param_102 = _e1045;
let _e1046 = getToColor((&param_102));
back = _e1046;
let _e1047 = shadow;
let _e1049 = back;
let _e1051 = (_e1049.xyz * (1f - _e1047));
back[0u] = _e1051.x;
back[1u] = _e1051.y;
back[2u] = _e1051.z;
let _e1058 = shadow;
let _e1060 = pane;
let _e1062 = (_e1060.xyz * (1f - _e1058));
pane[0u] = _e1062.x;
pane[1u] = _e1062.y;
pane[2u] = _e1062.z;
let _e1069 = paneDepth;
if (_e1069 == 1f) {
let _e1071 = pane;
back = _e1071;
}
let _e1072 = c1_;
let _e1073 = a1_;
let _e1075 = c2_;
let _e1076 = a2_;
let _e1077 = a1_;
let _e1082 = back;
let _e1083 = a1_;
let _e1085 = a2_;
color = (((_e1072 * _e1073) + (_e1075 * min(_e1076, (1f - _e1077)))) + (_e1082 * max(((1f - _e1083) - _e1085), 0f)));
let _e1090 = a_2;
param_103 = _e1090;
let _e1091 = flash((&param_103));
let _e1093 = color[3u];
let _e1095 = color;
let _e1098 = (_e1095.xyz + vec3((_e1091 * _e1093)));
color[0u] = _e1098.x;
color[1u] = _e1098.y;
color[2u] = _e1098.z;
let _e1105 = color;
return _e1105;
}
`,
  },
  SketchDissolve: {
    author: "gre",
    licence: "MIT",
    params: {
      lineWidth: { kind: "number", value: 1.5, min: 0.5, max: 4 },
      edges: { kind: "number", value: 1, min: 0, max: 2 },
      hatching: { kind: "number", value: 0.6, min: 0, max: 1 },
      paper: { kind: "color", value: [0.96, 0.94, 0.89, 1] },
      ink: { kind: "color", value: [0.16, 0.16, 0.2, 1] },
    },
    source: `// SketchDissolve — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/SketchDissolve.glsl
// Author: gre
// License: MIT
// Description: The outgoing image fades back to blank paper while the incoming one is drawn on it in pencil, outlines first and then hatching in the shadows, before its shading and colors fill in until the picture is complete
struct Uniforms {
lineWidth: f32,
edges: f32,
hatching: f32,
paper: vec4<f32>,
ink: vec4<f32>,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e71 = (*uv)[0u];
let _e73 = (*uv)[1u];
let _e76 = gl_from(vec2<f32>(_e71, (1f - _e73)));
return _e76;
}
fn sdHash(p: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e71 = (*p);
p3_ = fract((_e71.xyx * 0.1031f));
let _e75 = p3_;
let _e76 = p3_;
let _e81 = p3_;
p3_ = (_e81 + vec3(dot(_e75, (_e76.yzx + vec3(33.33f)))));
let _e85 = p3_[0u];
let _e87 = p3_[1u];
let _e90 = p3_[2u];
return fract(((_e85 + _e87) * _e90));
}
fn sdNoise(p_1: ptr<function, vec2<f32>>) -> f32 {
var i: vec2<f32>;
var f: vec2<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
let _e76 = (*p_1);
i = floor(_e76);
let _e78 = (*p_1);
f = fract(_e78);
let _e80 = f;
let _e81 = f;
let _e83 = f;
f = ((_e80 * _e81) * (vec2(3f) - (_e83 * 2f)));
let _e88 = i;
param = _e88;
let _e89 = sdHash((&param));
let _e90 = i;
param_1 = (_e90 + vec2<f32>(1f, 0f));
let _e92 = sdHash((&param_1));
let _e94 = f[0u];
let _e96 = i;
param_2 = (_e96 + vec2<f32>(0f, 1f));
let _e98 = sdHash((&param_2));
let _e99 = i;
param_3 = (_e99 + vec2<f32>(1f, 1f));
let _e101 = sdHash((&param_3));
let _e103 = f[0u];
let _e106 = f[1u];
return mix(mix(_e89, _e92, _e94), mix(_e98, _e101, _e103), _e106);
}
fn sdHatch(q: ptr<function, vec2<f32>>, d: ptr<function, vec2<f32>>, dark: ptr<function, f32>) -> f32 {
var s: f32;
var param_4: vec2<f32>;
var row: f32;
var along: f32;
var param_5: vec2<f32>;
var cell: f32;
var k: f32;
var param_6: vec2<f32>;
var gap: f32;
var w: f32;
let _e82 = (*q);
let _e83 = (*d);
let _e86 = (*q);
let _e88 = (*d);
param_4 = ((_e86 * 9f) + (_e88 * 13f));
let _e91 = sdNoise((&param_4));
s = ((dot(_e82, _e83) * 60f) + (0.5f * _e91));
let _e94 = s;
row = floor(_e94);
let _e96 = (*q);
let _e98 = (*d)[1u];
let _e101 = (*d)[0u];
let _e105 = row;
let _e107 = (*d)[1u];
param_5 = vec2<f32>(_e105, (_e107 * 7f));
let _e110 = sdHash((&param_5));
along = ((dot(_e96, vec2<f32>(-(_e98), _e101)) * 8f) + (_e110 * 5f));
let _e113 = along;
cell = floor(_e113);
let _e115 = row;
let _e116 = cell;
let _e118 = (*d);
param_6 = (vec2<f32>(_e115, _e116) + (_e118 * 31f));
let _e121 = sdHash((&param_6));
k = _e121;
let _e122 = along;
let _e125 = k;
let _e128 = along;
gap = (smoothstep(0f, 0.12f, fract(_e122)) * (1f - smoothstep((0.75f - (0.2f * _e125)), 1f, fract(_e128))));
let _e133 = (*dark);
let _e136 = k;
w = ((0.5f * clamp(_e133, 0f, 1f)) * (0.7f + (0.3f * _e136)));
let _e140 = w;
let _e142 = w;
let _e143 = s;
let _e149 = gap;
let _e151 = k;
return (((1f - smoothstep((_e140 - 0.24f), _e142, abs((fract(_e143) - 0.5f)))) * _e149) * (0.6f + (0.4f * _e151)));
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e71 = (*uv_1)[0u];
let _e73 = (*uv_1)[1u];
let _e76 = gl_to(vec2<f32>(_e71, (1f - _e73)));
return _e76;
}
fn sdTone(uv_2: ptr<function, vec2<f32>>) -> vec2<f32> {
var c: vec4<f32>;
var param_7: vec2<f32>;
let _e72 = (*uv_2);
param_7 = _e72;
let _e73 = getToColor((&param_7));
c = _e73;
let _e74 = c;
let _e78 = c[3u];
return vec2<f32>(dot(_e74.xyz, vec3<f32>(0.299f, 0.587f, 0.114f)), _e78);
}
fn transition(uv_3: ptr<function, vec2<f32>>) -> vec4<f32> {
var q_1: vec2<f32>;
var wob: vec2<f32>;
var param_8: vec2<f32>;
var param_9: vec2<f32>;
var su: vec2<f32>;
var dx: vec2<f32>;
var dy: vec2<f32>;
var tl: vec2<f32>;
var param_10: vec2<f32>;
var tm: vec2<f32>;
var param_11: vec2<f32>;
var tr: vec2<f32>;
var param_12: vec2<f32>;
var ml: vec2<f32>;
var param_13: vec2<f32>;
var mr: vec2<f32>;
var param_14: vec2<f32>;
var bl: vec2<f32>;
var param_15: vec2<f32>;
var bm: vec2<f32>;
var param_16: vec2<f32>;
var br: vec2<f32>;
var param_17: vec2<f32>;
var gx: vec2<f32>;
var gy: vec2<f32>;
var g: f32;
var outline: f32;
var toC: vec4<f32>;
var param_18: vec2<f32>;
var l: f32;
var grain: f32;
var param_19: vec2<f32>;
var order: f32;
var param_20: vec2<f32>;
var fine: f32;
var param_21: vec2<f32>;
var drawOutline: f32;
var drawHatch: f32;
var fill: f32;
var dark_1: f32;
var h1_: f32;
var param_22: vec2<f32>;
var param_23: vec2<f32>;
var param_24: f32;
var h2_: f32;
var param_25: vec2<f32>;
var param_26: vec2<f32>;
var param_27: f32;
var hatch: f32;
var pencil: f32;
var base: vec4<f32>;
var param_28: vec2<f32>;
var sat: f32;
var tone: vec4<f32>;
var col: vec4<f32>;
let _e126 = (*uv_3)[0u];
let _e128 = (nsh.size.x / nsh.size.y);
let _e131 = (*uv_3)[1u];
q_1 = vec2<f32>((_e126 * _e128), _e131);
let _e133 = q_1;
param_8 = (_e133 * 6f);
let _e135 = sdNoise((&param_8));
let _e136 = q_1;
param_9 = ((_e136 * 6f) + vec2(17f));
let _e140 = sdNoise((&param_9));
wob = ((vec2<f32>(_e135, _e140) - vec2(0.5f)) * 0.004f);
let _e145 = (*uv_3);
let _e146 = wob;
let _e148 = nsh.progress;
su = (_e145 + (_e146 * (1f - _e148)));
let _e153 = uniforms.lineWidth;
let _e156 = (nsh.size.x / nsh.size.y);
dx = vec2<f32>(((0.001f * _e153) / _e156), 0f);
let _e160 = uniforms.lineWidth;
dy = vec2<f32>(0f, (0.001f * _e160));
let _e163 = su;
let _e164 = dx;
let _e166 = dy;
param_10 = ((_e163 - _e164) + _e166);
let _e168 = sdTone((&param_10));
tl = _e168;
let _e169 = su;
let _e170 = dy;
param_11 = (_e169 + _e170);
let _e172 = sdTone((&param_11));
tm = _e172;
let _e173 = su;
let _e174 = dx;
let _e176 = dy;
param_12 = ((_e173 + _e174) + _e176);
let _e178 = sdTone((&param_12));
tr = _e178;
let _e179 = su;
let _e180 = dx;
param_13 = (_e179 - _e180);
let _e182 = sdTone((&param_13));
ml = _e182;
let _e183 = su;
let _e184 = dx;
param_14 = (_e183 + _e184);
let _e186 = sdTone((&param_14));
mr = _e186;
let _e187 = su;
let _e188 = dx;
let _e190 = dy;
param_15 = ((_e187 - _e188) - _e190);
let _e192 = sdTone((&param_15));
bl = _e192;
let _e193 = su;
let _e194 = dy;
param_16 = (_e193 - _e194);
let _e196 = sdTone((&param_16));
bm = _e196;
let _e197 = su;
let _e198 = dx;
let _e200 = dy;
param_17 = ((_e197 + _e198) - _e200);
let _e202 = sdTone((&param_17));
br = _e202;
let _e203 = tr;
let _e204 = mr;
let _e207 = br;
let _e209 = tl;
let _e210 = ml;
let _e213 = bl;
gx = (((_e203 + (_e204 * 2f)) + _e207) - ((_e209 + (_e210 * 2f)) + _e213));
let _e216 = tl;
let _e217 = tm;
let _e220 = tr;
let _e222 = bl;
let _e223 = bm;
let _e226 = br;
gy = (((_e216 + (_e217 * 2f)) + _e220) - ((_e222 + (_e223 * 2f)) + _e226));
let _e230 = gx[0u];
let _e232 = gy[0u];
let _e236 = gx[1u];
let _e238 = gy[1u];
let _e243 = uniforms.edges;
g = (max(length(vec2<f32>(_e230, _e232)), length(vec2<f32>(_e236, _e238))) * max(_e243, 0f));
let _e246 = g;
outline = smoothstep(0.12f, 0.5f, _e246);
let _e248 = (*uv_3);
param_18 = _e248;
let _e249 = getToColor((&param_18));
toC = _e249;
let _e251 = tm[0u];
let _e253 = bm[0u];
let _e256 = ml[0u];
let _e259 = mr[0u];
l = clamp(((((_e251 + _e253) + _e256) + _e259) * 0.25f), 0f, 1f);
let _e263 = q_1;
param_19 = (_e263 * vec2<f32>(180f, 60f));
let _e265 = sdNoise((&param_19));
grain = (0.65f + (0.35f * _e265));
let _e268 = q_1;
param_20 = ((_e268 * 3f) + vec2(4f));
let _e272 = sdNoise((&param_20));
order = _e272;
let _e273 = q_1;
param_21 = (_e273 * 24f);
let _e275 = sdNoise((&param_21));
fine = _e275;
let _e277 = nsh.progress;
let _e278 = order;
let _e280 = fine;
drawOutline = smoothstep(0f, 0.1f, (_e277 - ((0.22f * _e278) + (0.05f * _e280))));
let _e286 = nsh.progress;
let _e287 = order;
let _e290 = fine;
drawHatch = smoothstep(0f, 0.12f, (_e286 - ((0.2f + (0.2f * _e287)) + (0.05f * _e290))));
let _e296 = nsh.progress;
let _e297 = l;
let _e300 = order;
fill = smoothstep(0f, 0.22f, (_e296 - ((0.4f + (0.25f * _e297)) + (0.1f * _e300))));
let _e305 = l;
dark_1 = (1f - _e305);
let _e307 = dark_1;
let _e309 = q_1;
param_22 = _e309;
param_23 = vec2<f32>(0.7071f, 0.7071f);
param_24 = smoothstep(0.35f, 0.9f, _e307);
let _e310 = sdHatch((&param_22), (&param_23), (&param_24));
h1_ = _e310;
let _e311 = dark_1;
let _e313 = q_1;
param_25 = _e313;
param_26 = vec2<f32>(0.7071f, -0.7071f);
param_27 = smoothstep(0.65f, 1f, _e311);
let _e314 = sdHatch((&param_25), (&param_26), (&param_27));
h2_ = _e314;
let _e316 = uniforms.hatching;
let _e318 = h1_;
let _e319 = h2_;
let _e324 = toC[3u];
hatch = (((_e316 * 0.8f) * max(_e318, (0.8f * _e319))) * _e324);
let _e326 = drawHatch;
let _e327 = fill;
let _e331 = hatch;
hatch = (_e331 * (_e326 * (1f - (0.6f * _e327))));
let _e333 = outline;
let _e334 = drawOutline;
let _e336 = hatch;
let _e338 = grain;
pencil = (max((_e333 * _e334), _e336) * _e338);
let _e341 = nsh.progress;
let _e344 = pencil;
pencil = (_e344 * (1f - smoothstep(0.7f, 1f, _e341)));
let _e346 = (*uv_3);
param_28 = _e346;
let _e347 = getFromColor((&param_28));
let _e349 = uniforms.paper;
let _e351 = nsh.progress;
base = mix(_e347, _e349, vec4(smoothstep(0.02f, 0.38f, _e351)));
let _e356 = nsh.progress;
sat = smoothstep(0.55f, 1f, _e356);
let _e359 = uniforms.paper;
let _e361 = l;
let _e363 = (_e359.xyz * mix(0.3f, 1f, _e361));
let _e366 = uniforms.paper[3u];
let _e368 = toC[3u];
tone = vec4<f32>(_e363.x, _e363.y, _e363.z, (_e366 * _e368));
let _e374 = tone;
let _e375 = toC;
let _e376 = sat;
col = mix(_e374, _e375, vec4(_e376));
let _e379 = base;
let _e380 = col;
let _e381 = fill;
base = mix(_e379, _e380, vec4(_e381));
let _e384 = base;
let _e386 = uniforms.ink;
let _e387 = pencil;
return mix(_e384, _e386, vec4(_e387));
}
`,
  },
  SplitFlap: {
    author: "gre",
    licence: "MIT",
    params: {
      size: { kind: "integers", value: [8, 6] },
      stagger: { kind: "number", value: 0.6, min: 0, max: 0.9 },
      randomness: { kind: "number", value: 0.3, min: 0, max: 1 },
      flaps: { kind: "integer", value: 1, min: 1, max: 4 },
      gap: { kind: "number", value: 0.004, min: 0, max: 0.05 },
      perspective: { kind: "number", value: 0.35, min: 0, max: 1 },
      shading: { kind: "number", value: 0.4, min: 0, max: 1 },
      background: { kind: "color", value: [0, 0, 0, 1] },
    },
    source: `// SplitFlap — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/SplitFlap.glsl
// Author: gre
// License: MIT
// Description: The frame becomes a split-flap board: in each cell the top half of the outgoing image flips down on a hinge across the middle, cell after cell, its back bringing the bottom half of the incoming image
struct Uniforms {
size: vec2<f32>,
stagger: f32,
randomness: f32,
flaps: i32,
gap: f32,
perspective: f32,
shading: f32,
background: vec4<f32>,
}
fn cardMask(x: ptr<function, f32>, f: ptr<function, f32>, cellSize: ptr<function, vec2<f32>>, g: ptr<function, f32>) -> f32 {
var e: f32;
var d: f32;
let _e51 = (*g);
if (_e51 <= 0f) {
return 1f;
}
let _e53 = (*g);
let _e55 = uniforms.gap;
e = (0.001f * min(1f, (_e53 / max(_e55, 0.0001f))));
let _e60 = (*x);
let _e61 = (*x);
let _e65 = (*cellSize)[0u];
let _e67 = (*f);
let _e69 = (*f);
let _e73 = (*cellSize)[1u];
d = min((min(_e60, (1f - _e61)) * _e65), (min((2f * _e67), (0.5f - _e69)) * _e73));
let _e76 = (*g);
let _e78 = e;
let _e80 = (*g);
let _e82 = e;
let _e84 = d;
return smoothstep(((0.5f * _e76) - _e78), ((0.5f * _e80) + _e82), _e84);
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e47 = (*uv)[0u];
let _e49 = (*uv)[1u];
let _e52 = gl_to(vec2<f32>(_e47, (1f - _e49)));
return _e52;
}
fn hash12(v: ptr<function, vec2<f32>>) -> f32 {
var v3_: vec3<f32>;
let _e47 = (*v);
v3_ = fract((_e47.xyx * 0.1031f));
let _e51 = v3_;
let _e52 = v3_;
let _e57 = v3_;
v3_ = (_e57 + vec3(dot(_e51, (_e52.yzx + vec3(33.33f)))));
let _e61 = v3_[0u];
let _e63 = v3_[1u];
let _e66 = v3_[2u];
return fract(((_e61 + _e63) * _e66));
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e47 = (*uv_1)[0u];
let _e49 = (*uv_1)[1u];
let _e52 = gl_from(vec2<f32>(_e47, (1f - _e49)));
return _e52;
}
fn card(i: ptr<function, f32>, n: ptr<function, f32>, cell: ptr<function, vec2<f32>>, grid: ptr<function, vec2<f32>>, lc: ptr<function, vec2<f32>>) -> vec4<f32> {
var param: vec2<f32>;
var src: vec2<f32>;
var param_1: vec2<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
let _e55 = (*i);
if (_e55 < 0.5f) {
let _e57 = (*cell);
let _e58 = (*lc);
let _e60 = (*grid);
param = ((_e57 + _e58) / _e60);
let _e62 = getFromColor((&param));
return _e62;
}
let _e63 = (*cell);
src = _e63;
let _e64 = (*i);
let _e65 = (*n);
if (_e64 < (_e65 - 0.5f)) {
let _e68 = (*cell);
let _e70 = (*i);
param_1 = ((_e68 * 3.7f) + vec2((_e70 * 11.3f)));
let _e74 = hash12((&param_1));
let _e75 = (*cell);
let _e77 = (*i);
param_2 = (((_e75 * 5.3f) + vec2((_e77 * 7.9f))) + vec2(1.7f));
let _e83 = hash12((&param_2));
let _e85 = (*grid);
src = floor((vec2<f32>(_e74, _e83) * _e85));
}
let _e88 = src;
let _e89 = (*lc);
let _e91 = (*grid);
param_3 = ((_e88 + _e89) / _e91);
let _e93 = getToColor((&param_3));
return _e93;
}
fn flapIndex(t: ptr<function, f32>, n_1: ptr<function, f32>) -> f32 {
let _e47 = (*t);
let _e48 = (*n_1);
let _e51 = (*n_1);
return min(floor((_e47 * _e48)), (_e51 - 1f));
}
fn flapAngle(t_1: ptr<function, f32>, n_2: ptr<function, f32>) -> f32 {
var u: f32;
var param_4: f32;
var param_5: f32;
let _e50 = (*t_1);
let _e51 = (*n_2);
let _e53 = (*t_1);
param_4 = _e53;
let _e54 = (*n_2);
param_5 = _e54;
let _e55 = flapIndex((&param_4), (&param_5));
u = ((_e50 * _e51) - _e55);
let _e57 = u;
let _e59 = u;
return ((3.1415927f * _e57) * (0.3f + (0.7f * _e59)));
}
fn cellTime(cell_1: ptr<function, vec2<f32>>, grid_1: ptr<function, vec2<f32>>) -> f32 {
var wave: f32;
var order: f32;
var param_6: vec2<f32>;
var delay: f32;
let _e52 = (*cell_1)[0u];
let _e54 = (*grid_1)[1u];
let _e57 = (*cell_1)[1u];
let _e62 = (*grid_1)[0u];
let _e65 = (*grid_1)[1u];
wave = ((_e52 + (0.5f * ((_e54 - 1f) - _e57))) / max(((_e62 - 1f) + (0.5f * (_e65 - 1f))), 1f));
let _e71 = wave;
let _e72 = (*cell_1);
param_6 = (_e72 + vec2(17f));
let _e75 = hash12((&param_6));
let _e77 = uniforms.randomness;
order = mix(_e71, _e75, _e77);
let _e80 = uniforms.stagger;
delay = clamp(_e80, 0f, 0.99f);
let _e83 = nsh.progress;
let _e84 = order;
let _e85 = delay;
let _e88 = delay;
return clamp(((_e83 - (_e84 * _e85)) / (1f - _e88)), 0f, 1f);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var grid_2: vec2<f32>;
var n_3: f32;
var cellSize_1: vec2<f32>;
var cell_2: vec2<f32>;
var l: vec2<f32>;
var g_1: f32;
var w: f32;
var upper: bool;
var t_2: f32;
var param_7: vec2<f32>;
var param_8: vec2<f32>;
var k: f32;
var param_9: f32;
var param_10: f32;
var a: f32;
var param_11: f32;
var param_12: f32;
var started: bool;
var landed: bool;
var color: vec4<f32>;
var local: f32;
var param_13: f32;
var param_14: f32;
var param_15: vec2<f32>;
var param_16: vec2<f32>;
var param_17: vec2<f32>;
var local_1: f32;
var param_18: f32;
var param_19: f32;
var param_20: vec2<f32>;
var param_21: f32;
var nearest: f32;
var d_1: i32;
var nc: vec2<f32>;
var nt: f32;
var local_2: f32;
var param_22: vec2<f32>;
var param_23: vec2<f32>;
var na: f32;
var local_3: f32;
var param_24: f32;
var param_25: f32;
var fc: f32;
var fs: f32;
var f_1: f32;
var z: f32;
var lx: f32;
var front: bool;
var lc_1: vec2<f32>;
var local_4: f32;
var m: f32;
var param_26: f32;
var param_27: f32;
var param_28: vec2<f32>;
var param_29: f32;
var img: vec4<f32>;
var param_30: f32;
var param_31: f32;
var param_32: f32;
var param_33: f32;
var param_34: vec2<f32>;
var param_35: vec2<f32>;
var param_36: vec2<f32>;
var lambert: f32;
var local_5: f32;
var phi_506_: bool;
var phi_556_: bool;
let _e112 = vec2<i32>(uniforms.size);
grid_2 = max(vec2<f32>(_e112), vec2(1f));
let _e117 = uniforms.flaps;
n_3 = max(f32(_e117), 1f);
let _e121 = (nsh.size.x / nsh.size.y);
let _e123 = grid_2;
let _e126 = (nsh.size.x / nsh.size.y);
cellSize_1 = ((vec2<f32>(_e121, 1f) / _e123) / vec2(min(_e126, 1f)));
let _e130 = (*uv_2);
let _e131 = grid_2;
cell_2 = floor((_e130 * _e131));
let _e134 = (*uv_2);
let _e135 = grid_2;
let _e137 = cell_2;
l = ((_e134 * _e135) - _e137);
let _e140 = uniforms.gap;
let _e142 = nsh.progress;
let _e146 = nsh.progress;
g_1 = ((_e140 * smoothstep(0f, 0.12f, _e142)) * (1f - smoothstep(0.88f, 1f, _e146)));
let _e151 = l[1u];
w = (_e151 - 0.5f);
let _e153 = w;
upper = (_e153 >= 0f);
let _e155 = cell_2;
param_7 = _e155;
let _e156 = grid_2;
param_8 = _e156;
let _e157 = cellTime((&param_7), (&param_8));
t_2 = _e157;
let _e158 = t_2;
param_9 = _e158;
let _e159 = n_3;
param_10 = _e159;
let _e160 = flapIndex((&param_9), (&param_10));
k = _e160;
let _e161 = t_2;
param_11 = _e161;
let _e162 = n_3;
param_12 = _e162;
let _e163 = flapAngle((&param_11), (&param_12));
a = _e163;
let _e164 = t_2;
let _e165 = n_3;
let _e167 = k;
started = ((_e164 * _e165) > _e167);
let _e169 = t_2;
landed = (_e169 >= 1f);
let _e171 = k;
let _e172 = upper;
if _e172 {
let _e173 = started;
local = select(0f, 1f, _e173);
} else {
let _e175 = landed;
local = select(0f, 1f, _e175);
}
let _e177 = local;
param_13 = (_e171 + _e177);
let _e179 = n_3;
param_14 = _e179;
let _e180 = cell_2;
param_15 = _e180;
let _e181 = grid_2;
param_16 = _e181;
let _e182 = l;
param_17 = _e182;
let _e183 = card((&param_13), (&param_14), (&param_15), (&param_16), (&param_17));
color = _e183;
let _e184 = started;
let _e185 = landed;
if (_e184 && !(_e185)) {
let _e189 = uniforms.shading;
let _e191 = upper;
if _e191 {
let _e192 = a;
local_1 = cos(_e192);
} else {
let _e194 = a;
local_1 = -(cos(_e194));
}
let _e197 = local_1;
let _e201 = color;
let _e203 = (_e201.xyz * (1f - ((0.45f * _e189) * max(_e197, 0f))));
color[0u] = _e203.x;
color[1u] = _e203.y;
color[2u] = _e203.z;
}
let _e211 = uniforms.background;
let _e212 = color;
let _e213 = w;
let _e216 = l[0u];
param_18 = _e216;
param_19 = abs(_e213);
let _e217 = cellSize_1;
param_20 = _e217;
let _e218 = g_1;
param_21 = _e218;
let _e219 = cardMask((&param_18), (&param_19), (&param_20), (&param_21));
color = mix(_e211, _e212, vec4(_e219));
nearest = -1f;
d_1 = -1i;
loop {
let _e222 = d_1;
if (_e222 <= 1i) {
let _e224 = cell_2;
let _e225 = d_1;
nc = (_e224 + vec2<f32>(f32(_e225), 0f));
let _e230 = nc[0u];
let _e231 = (_e230 < 0f);
phi_506_ = _e231;
if !(_e231) {
let _e234 = nc[0u];
let _e236 = grid_2[0u];
phi_506_ = (_e234 > (_e236 - 1f));
}
let _e240 = phi_506_;
if _e240 {
continue;
}
let _e241 = d_1;
if (_e241 == 0i) {
let _e243 = t_2;
local_2 = _e243;
} else {
let _e244 = nc;
param_22 = _e244;
let _e245 = grid_2;
param_23 = _e245;
let _e246 = cellTime((&param_22), (&param_23));
local_2 = _e246;
}
let _e247 = local_2;
nt = _e247;
let _e248 = d_1;
if (_e248 == 0i) {
let _e250 = a;
local_3 = _e250;
} else {
let _e251 = nt;
param_24 = _e251;
let _e252 = n_3;
param_25 = _e252;
let _e253 = flapAngle((&param_24), (&param_25));
local_3 = _e253;
}
let _e254 = local_3;
na = _e254;
let _e255 = na;
fc = cos(_e255);
let _e257 = na;
fs = sin(_e257);
let _e259 = fc;
let _e261 = (abs(_e259) < 0.00001f);
phi_556_ = _e261;
if !(_e261) {
let _e263 = w;
let _e265 = fc;
phi_556_ = ((_e263 >= 0f) != (_e265 > 0f));
}
let _e269 = phi_556_;
if _e269 {
continue;
}
let _e270 = w;
let _e271 = fc;
f_1 = (_e270 / _e271);
let _e273 = f_1;
if (_e273 > 0.5f) {
continue;
}
let _e275 = f_1;
let _e276 = fs;
z = (_e275 * _e276);
let _e278 = z;
let _e279 = nearest;
if (_e278 <= _e279) {
continue;
}
let _e282 = l[0u];
let _e283 = d_1;
let _e288 = uniforms.perspective;
let _e289 = z;
lx = (0.5f + (((_e282 - f32(_e283)) - 0.5f) * (1f - (_e288 * _e289))));
let _e294 = lx;
let _e296 = lx;
if ((_e294 < 0f) || (_e296 > 1f)) {
continue;
}
let _e299 = fc;
front = (_e299 > 0f);
let _e301 = lx;
let _e302 = front;
if _e302 {
let _e303 = f_1;
local_4 = (0.5f + _e303);
} else {
let _e305 = f_1;
local_4 = (0.5f - _e305);
}
let _e307 = local_4;
lc_1 = vec2<f32>(_e301, _e307);
let _e309 = lx;
param_26 = _e309;
let _e310 = f_1;
param_27 = _e310;
let _e311 = cellSize_1;
param_28 = _e311;
let _e312 = g_1;
param_29 = _e312;
let _e313 = cardMask((&param_26), (&param_27), (&param_28), (&param_29));
m = _e313;
let _e314 = m;
if (_e314 <= 0f) {
continue;
}
let _e316 = nt;
param_30 = _e316;
let _e317 = n_3;
param_31 = _e317;
let _e318 = flapIndex((&param_30), (&param_31));
let _e319 = front;
param_32 = (_e318 + select(1f, 0f, _e319));
let _e322 = n_3;
param_33 = _e322;
let _e323 = nc;
param_34 = _e323;
let _e324 = grid_2;
param_35 = _e324;
let _e325 = lc_1;
param_36 = _e325;
let _e326 = card((&param_32), (&param_33), (&param_34), (&param_35), (&param_36));
img = _e326;
let _e327 = front;
if _e327 {
let _e328 = fc;
let _e330 = fs;
local_5 = ((0.92f * _e328) - (0.4f * _e330));
} else {
let _e333 = fs;
let _e335 = fc;
local_5 = ((0.4f * _e333) - (0.92f * _e335));
}
let _e338 = local_5;
lambert = (_e338 / 0.92f);
let _e341 = uniforms.shading;
let _e343 = lambert;
let _e346 = img;
let _e348 = (_e346.xyz * mix((1f - _e341), 1f, clamp(_e343, 0f, 1f)));
img[0u] = _e348.x;
img[1u] = _e348.y;
img[2u] = _e348.z;
let _e355 = color;
let _e356 = img;
let _e357 = m;
color = mix(_e355, _e356, vec4(_e357));
let _e360 = z;
nearest = _e360;
continue;
} else {
break;
}
continuing {
let _e361 = d_1;
d_1 = (_e361 + 1i);
}
}
let _e363 = color;
return _e363;
}
`,
  },
  StarWipe: {
    author: "Ben Lucas",
    licence: "MIT",
    params: {
      border_thickness: { kind: "number", value: 0.01 },
      star_rotation: { kind: "number", value: 0.75 },
      border_color: { kind: "color", value: [1, 1, 1, 1] },
      star_center: { kind: "vector", value: [0.5, 0.5] },
    },
    source: `// StarWipe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/StarWipe.glsl
// Author: Ben Lucas
// License: MIT
// Description: A growing star reveals the incoming image
struct Uniforms {
border_thickness: f32,
star_rotation: f32,
border_color: vec4<f32>,
star_center: vec2<f32>,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e23 = (*uv)[0u];
let _e25 = (*uv)[1u];
let _e28 = gl_from(vec2<f32>(_e23, (1f - _e25)));
return _e28;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e23 = (*uv_1)[0u];
let _e25 = (*uv_1)[1u];
let _e28 = gl_to(vec2<f32>(_e23, (1f - _e25)));
return _e28;
}
fn rotate(v: ptr<function, vec2<f32>>, theta: ptr<function, f32>) -> vec2<f32> {
var cosTheta: f32;
var sinTheta: f32;
let _e25 = (*theta);
cosTheta = cos(_e25);
let _e27 = (*theta);
sinTheta = sin(_e27);
let _e29 = cosTheta;
let _e31 = (*v)[0u];
let _e33 = sinTheta;
let _e35 = (*v)[1u];
let _e38 = sinTheta;
let _e40 = (*v)[0u];
let _e42 = cosTheta;
let _e44 = (*v)[1u];
return vec2<f32>(((_e29 * _e31) - (_e33 * _e35)), ((_e38 * _e40) + (_e42 * _e44)));
}
fn inStar(uv_2: ptr<function, vec2<f32>>, center: ptr<function, vec2<f32>>, radius: ptr<function, f32>) -> bool {
var uv_centered: vec2<f32>;
var param: vec2<f32>;
var param_1: f32;
var theta_1: f32;
var uv_rotated: vec2<f32>;
var param_2: vec2<f32>;
var param_3: f32;
var slope: f32;
let _e32 = (*uv_2);
let _e33 = (*center);
uv_centered = (_e32 - _e33);
let _e36 = uniforms.star_rotation;
let _e38 = uv_centered;
param = _e38;
param_1 = (_e36 * 1.2566371f);
let _e39 = rotate((&param), (&param_1));
uv_centered = _e39;
let _e41 = uv_centered[1u];
let _e43 = uv_centered[0u];
theta_1 = (atan2(_e41, _e43) + 3.1415927f);
let _e46 = theta_1;
let _e51 = uv_centered;
param_2 = _e51;
param_3 = (-1.2566371f * (floor((_e46 / 1.2566371f)) + 0.5f));
let _e52 = rotate((&param_2), (&param_3));
uv_rotated = _e52;
slope = 0.3f;
let _e54 = uv_rotated[1u];
if (_e54 > 0f) {
let _e56 = (*radius);
let _e58 = uv_rotated[0u];
let _e59 = slope;
let _e63 = uv_rotated[1u];
return ((_e56 + (_e58 * _e59)) > _e63);
} else {
let _e65 = (*radius);
let _e68 = uv_rotated[0u];
let _e69 = slope;
let _e73 = uv_rotated[1u];
return ((-(_e65) - (_e68 * _e69)) < _e73);
}
}
fn transition(uv_3: ptr<function, vec2<f32>>) -> vec4<f32> {
var progressScaled: f32;
var param_4: vec2<f32>;
var param_5: vec2<f32>;
var param_6: f32;
var param_7: vec2<f32>;
var param_8: vec2<f32>;
var param_9: vec2<f32>;
var param_10: f32;
var param_11: vec2<f32>;
let _e32 = uniforms.border_thickness;
let _e36 = nsh.progress;
let _e39 = uniforms.border_thickness;
progressScaled = ((((2f * _e32) + 1f) * _e36) - _e39);
let _e41 = (*uv_3);
param_4 = _e41;
let _e43 = uniforms.star_center;
param_5 = _e43;
let _e44 = progressScaled;
param_6 = _e44;
let _e45 = inStar((&param_4), (&param_5), (&param_6));
if _e45 {
let _e46 = (*uv_3);
param_7 = _e46;
let _e47 = getToColor((&param_7));
return _e47;
} else {
let _e48 = progressScaled;
let _e50 = uniforms.border_thickness;
let _e52 = (*uv_3);
param_8 = _e52;
let _e54 = uniforms.star_center;
param_9 = _e54;
param_10 = (_e48 + _e50);
let _e55 = inStar((&param_8), (&param_9), (&param_10));
if _e55 {
let _e57 = uniforms.border_color;
return _e57;
} else {
let _e58 = (*uv_3);
param_11 = _e58;
let _e59 = getFromColor((&param_11));
return _e59;
}
}
}
`,
  },
  TvTurnOff: {
    author: "gre",
    licence: "MIT",
    params: {
      color: { kind: "color", value: [0, 0, 0, 1] },
      glow: { kind: "number", value: 1, min: 0, max: 2 },
    },
    source: `// TvTurnOff — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/TvTurnOff.glsl
// Author: gre
// License: MIT
// Description: The outgoing image collapses into a glowing line and a dot, like an old TV turned off, then the incoming image powers on from the dot
struct Uniforms {
color: vec4<f32>,
glow: f32,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e36 = (*uv)[0u];
let _e38 = (*uv)[1u];
let _e41 = gl_to(vec2<f32>(_e36, (1f - _e38)));
return _e41;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e36 = (*uv_1)[0u];
let _e38 = (*uv_1)[1u];
let _e41 = gl_from(vec2<f32>(_e36, (1f - _e38)));
return _e41;
}
fn getColor(uv_2: ptr<function, vec2<f32>>, isFrom: ptr<function, bool>) -> vec4<f32> {
var local: vec4<f32>;
var param: vec2<f32>;
var param_1: vec2<f32>;
let _e39 = (*isFrom);
if _e39 {
let _e40 = (*uv_2);
param = _e40;
let _e41 = getFromColor((&param));
local = _e41;
} else {
let _e42 = (*uv_2);
param_1 = _e42;
let _e43 = getToColor((&param_1));
local = _e43;
}
let _e44 = local;
return _e44;
}
fn screen(uv_3: ptr<function, vec2<f32>>, t: ptr<function, f32>, isFrom_1: ptr<function, bool>) -> vec4<f32> {
var collapse: f32;
var shrink: f32;
var fade: f32;
var radius: f32;
var size: vec2<f32>;
var p: vec2<f32>;
var q: vec2<f32>;
var c: vec4<f32>;
var param_2: vec2<f32>;
var param_3: bool;
var white: f32;
var light: vec4<f32>;
var d: vec2<f32>;
var dist: f32;
var inside: f32;
var mid: vec4<f32>;
var param_4: vec2<f32>;
var param_5: bool;
var halo: vec4<f32>;
var h: f32;
var col: vec4<f32>;
let _e58 = (*t);
collapse = smoothstep(0f, 0.4f, _e58);
let _e60 = (*t);
shrink = smoothstep(0.3f, 0.65f, _e60);
let _e62 = (*t);
fade = (0.4f * smoothstep(0.75f, 1f, _e62));
let _e65 = fade;
radius = (0.01f * (1f - _e65));
let _e69 = (nsh.size.x / nsh.size.y);
let _e71 = radius;
let _e72 = shrink;
let _e74 = radius;
let _e75 = collapse;
size = vec2<f32>(mix((0.5f * _e69), _e71, _e72), mix(0.5f, _e74, _e75));
let _e78 = (*uv_3);
let _e82 = (nsh.size.x / nsh.size.y);
p = ((_e78 - vec2(0.5f)) * vec2<f32>(_e82, 1f));
let _e85 = p;
let _e87 = size;
q = clamp((vec2(0.5f) + ((_e85 * 0.5f) / _e87)), vec2(0f), vec2(1f));
let _e94 = q;
param_2 = _e94;
let _e95 = (*isFrom_1);
param_3 = _e95;
let _e96 = getColor((&param_2), (&param_3));
c = _e96;
let _e97 = collapse;
white = smoothstep(0.4f, 1f, _e97);
let _e99 = c;
let _e101 = collapse;
let _e107 = white;
let _e109 = mix(min((_e99.xyz * (1f + (2f * _e101))), vec3(1f)), vec3<f32>(1f, 1f, 1f), vec3(_e107));
let _e111 = c[3u];
light = vec4<f32>(_e109.x, _e109.y, _e109.z, _e111);
let _e116 = p;
let _e118 = size;
d = (abs(_e116) - _e118);
let _e120 = d;
let _e125 = d[0u];
let _e127 = d[1u];
dist = (length(max(_e120, vec2(0f))) + min(max(_e125, _e127), 0f));
let _e131 = dist;
inside = clamp((1f - (_e131 / 0.004f)), 0f, 1f);
param_4 = vec2<f32>(0.5f, 0.5f);
let _e135 = (*isFrom_1);
param_5 = _e135;
let _e136 = getColor((&param_4), (&param_5));
mid = _e136;
let _e137 = mid;
let _e141 = shrink;
let _e143 = mix(mix(_e137.xyz, vec3<f32>(1f, 1f, 1f), vec3(0.7f)), vec3<f32>(1f, 0.92f, 0.8f), vec3(_e141));
let _e145 = mid[3u];
halo = vec4<f32>(_e143.x, _e143.y, _e143.z, _e145);
let _e151 = uniforms.glow;
let _e153 = white;
let _e155 = dist;
let _e158 = shrink;
h = (1f - exp((((-2f * _e151) * _e153) * exp((-(max(_e155, 0f)) / (0.02f + (0.04f * _e158)))))));
let _e167 = uniforms.color;
let _e168 = halo;
let _e169 = h;
let _e170 = fade;
col = mix(_e167, _e168, vec4((_e169 * (1f - _e170))));
let _e175 = col;
let _e176 = light;
let _e177 = inside;
let _e178 = fade;
return mix(_e175, _e176, vec4((_e177 * (1f - _e178))));
}
fn transition(uv_4: ptr<function, vec2<f32>>) -> vec4<f32> {
var param_6: vec2<f32>;
var param_7: f32;
var param_8: bool;
var param_9: vec2<f32>;
var param_10: f32;
var param_11: bool;
let _e42 = nsh.progress;
if (_e42 < 0.5f) {
let _e45 = nsh.progress;
let _e47 = (*uv_4);
param_6 = _e47;
param_7 = (2f * _e45);
param_8 = true;
let _e48 = screen((&param_6), (&param_7), (&param_8));
return _e48;
}
let _e50 = nsh.progress;
let _e53 = (*uv_4);
param_9 = _e53;
param_10 = (2f - (2f * _e50));
param_11 = false;
let _e54 = screen((&param_9), (&param_10), (&param_11));
return _e54;
}
`,
  },
  Umbrella: {
    author: "gre",
    licence: "MIT",
    params: {
      ribs: { kind: "integer", value: 8, min: 5, max: 12 },
      shading: { kind: "number", value: 0.7, min: 0, max: 1 },
      spin: { kind: "number", value: 1.6, min: 0, max: 3 },
      metal: { kind: "color", value: [0.8, 0.78, 0.74, 1] },
    },
    source: `// Umbrella — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/Umbrella.glsl
// Author: gre
// License: MIT
// Description: Seen from above, an umbrella made of the incoming picture pops open over the outgoing one: a furled star of pleats spins as its ribs spread and stretch the fabric into taut shaded panels with a scalloped hem and a soft shadow, then the canopy rises toward the camera and flattens out to fill the frame
struct Uniforms {
ribs: i32,
shading: f32,
spin: f32,
metal: vec4<f32>,
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e85 = (*uv)[0u];
let _e87 = (*uv)[1u];
let _e90 = gl_from(vec2<f32>(_e85, (1f - _e87)));
return _e90;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e85 = (*uv_1)[0u];
let _e87 = (*uv_1)[1u];
let _e90 = gl_to(vec2<f32>(_e85, (1f - _e87)));
return _e90;
}
fn hemGap(l: ptr<function, vec2<f32>>, u: ptr<function, f32>, R: ptr<function, f32>, sag: ptr<function, f32>, n: ptr<function, f32>) -> f32 {
var chord: f32;
var tilt: f32;
let _e90 = (*R);
let _e91 = (*n);
chord = (_e90 * cos((3.1415927f / _e91)));
let _e95 = chord;
let _e97 = (*sag);
let _e99 = (*u);
let _e102 = (*l)[0u];
let _e103 = (*n);
let _e107 = chord;
let _e109 = (*n);
tilt = ((((2f * _e95) * _e97) * _e99) / max((_e102 * tan((3.1415927f / _e103))), (((0.3f * _e107) * tan((3.1415927f / _e109))) + 0.0001f)));
let _e116 = chord;
let _e117 = (*sag);
let _e118 = (*u);
let _e119 = (*u);
let _e126 = (*l)[0u];
let _e128 = tilt;
let _e129 = tilt;
return (((_e116 * (1f - (_e117 * (1f - (_e118 * _e119))))) - _e126) / sqrt((1f + (_e128 * _e129))));
}
fn across(l_1: ptr<function, vec2<f32>>, n_1: ptr<function, f32>) -> f32 {
let _e86 = (*l_1)[1u];
let _e88 = (*l_1)[0u];
let _e90 = (*n_1);
return clamp((_e86 / (max(_e88, 0.0001f) * tan((3.1415927f / _e90)))), -1f, 1f);
}
fn rot(v: ptr<function, vec2<f32>>, a: ptr<function, f32>) -> vec2<f32> {
var c: f32;
var s: f32;
let _e87 = (*a);
c = cos(_e87);
let _e89 = (*a);
s = sin(_e89);
let _e91 = c;
let _e93 = (*v)[0u];
let _e95 = s;
let _e97 = (*v)[1u];
let _e100 = s;
let _e102 = (*v)[0u];
let _e104 = c;
let _e106 = (*v)[1u];
return vec2<f32>(((_e91 * _e93) - (_e95 * _e97)), ((_e100 * _e102) + (_e104 * _e106)));
}
fn panelAt(q: ptr<function, vec2<f32>>, n_2: ptr<function, f32>) -> vec3<f32> {
var th: f32;
var local: f32;
var a_1: f32;
var param: vec2<f32>;
var param_1: f32;
let _e91 = (*q)[0u];
let _e94 = (*q)[1u];
if ((abs(_e91) + abs(_e94)) < 0.00001f) {
local = 0f;
} else {
let _e99 = (*q)[1u];
let _e101 = (*q)[0u];
local = atan2(_e99, _e101);
}
let _e103 = local;
th = _e103;
let _e104 = th;
let _e105 = (*n_2);
let _e112 = (*n_2);
a_1 = (((floor((((_e104 * _e105) / 6.2831855f) + 0.5f)) * 2f) * 3.1415927f) / _e112);
let _e114 = a_1;
let _e116 = (*q);
param = _e116;
param_1 = -(_e114);
let _e117 = rot((&param), (&param_1));
let _e118 = a_1;
return vec3<f32>(_e117.x, _e117.y, _e118);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var asp: vec2<f32>;
var q_1: vec2<f32>;
var n_3: f32;
var o: f32;
var pop: f32;
var v_1: f32;
var rise: f32;
var g: f32;
var dome: f32;
var size: f32;
var k: f32;
var rEnd: f32;
var R_1: f32;
var sag_1: f32;
var turn: f32;
var qc: vec2<f32>;
var param_2: vec2<f32>;
var param_3: f32;
var panel: vec3<f32>;
var param_4: vec2<f32>;
var param_5: f32;
var l_2: vec2<f32>;
var u_1: f32;
var param_6: vec2<f32>;
var param_7: f32;
var X: f32;
var e: f32;
var param_8: vec2<f32>;
var param_9: f32;
var param_10: f32;
var param_11: f32;
var param_12: f32;
var cov: f32;
var height: f32;
var sp: vec3<f32>;
var param_13: vec2<f32>;
var param_14: f32;
var param_15: vec2<f32>;
var param_16: f32;
var se: f32;
var param_17: vec2<f32>;
var param_18: f32;
var param_19: vec2<f32>;
var param_20: f32;
var param_21: f32;
var param_22: f32;
var param_23: f32;
var soft: f32;
var shadow: f32;
var rho: f32;
var bulge: f32;
var over: f32;
var tuv: vec2<f32>;
var fabric: vec4<f32>;
var param_24: vec2<f32>;
var w: f32;
var crease: f32;
var grad: vec2<f32>;
var nrm: vec3<f32>;
var param_25: vec2<f32>;
var param_26: f32;
var L: vec3<f32>;
var lit: f32;
var H: vec3<f32>;
var sheen: f32;
var px: f32;
var rib: f32;
var seam: f32;
var ridge: f32;
var stitch: f32;
var col: vec3<f32>;
var from_: vec4<f32>;
var param_27: vec2<f32>;
var c_1: vec4<f32>;
var tip: vec2<f32>;
var tipR: f32;
var ball: f32;
var shine: f32;
var param_28: vec2<f32>;
var param_29: f32;
var r: f32;
var cone: f32;
var cap: f32;
var local_1: vec4<f32>;
let _e169 = (nsh.size.x / nsh.size.y);
asp = vec2<f32>(_e169, 1f);
let _e171 = (*uv_2);
let _e174 = asp;
q_1 = ((_e171 - vec2(0.5f)) * _e174);
let _e177 = uniforms.ribs;
n_3 = max(f32(_e177), 5f);
let _e181 = nsh.progress;
o = clamp((_e181 / 0.46f), 0f, 1f);
let _e184 = o;
let _e186 = o;
o = (_e186 * sqrt(_e184));
let _e188 = o;
let _e190 = o;
let _e193 = o;
pop = (1f + (((_e188 - 1f) * (_e190 - 1f)) * ((2.4f * (_e193 - 1f)) + 1.4f)));
let _e200 = nsh.progress;
v_1 = clamp(((_e200 - 0.34f) / 0.66f), 0f, 1f);
let _e204 = v_1;
let _e205 = v_1;
let _e207 = v_1;
rise = ((_e204 * _e205) * (3f - (2f * _e207)));
let _e211 = v_1;
g = smoothstep(0.3f, 1f, _e211);
let _e213 = g;
dome = (1f - _e213);
let _e216 = (nsh.size.x / nsh.size.y);
size = min(_e216, 1f);
let _e218 = size;
k = (0.42f * _e218);
let _e220 = asp;
let _e223 = n_3;
rEnd = ((0.54f * length(_e220)) / cos((3.1415927f / _e223)));
let _e227 = k;
let _e228 = pop;
let _e230 = rEnd;
let _e231 = rise;
let _e232 = rise;
R_1 = mix((_e227 * _e228), _e230, (_e231 * _e232));
let _e235 = pop;
let _e238 = g;
sag_1 = mix(mix(0.75f, 0.09f, smoothstep(0.15f, 0.9f, _e235)), 0f, _e238);
let _e241 = uniforms.spin;
let _e242 = o;
let _e244 = o;
let _e247 = v_1;
let _e249 = v_1;
let _e253 = dome;
turn = (_e241 * (((1f - _e242) * (1f - _e244)) - (((0.12f * _e247) * sin((6.2831855f * _e249))) * _e253)));
let _e257 = q_1;
param_2 = _e257;
let _e258 = turn;
param_3 = _e258;
let _e259 = rot((&param_2), (&param_3));
qc = _e259;
let _e260 = qc;
param_4 = _e260;
let _e261 = n_3;
param_5 = _e261;
let _e262 = panelAt((&param_4), (&param_5));
panel = _e262;
let _e263 = panel;
l_2 = _e263.xy;
let _e265 = l_2;
param_6 = _e265;
let _e266 = n_3;
param_7 = _e266;
let _e267 = across((&param_6), (&param_7));
u_1 = _e267;
let _e268 = R_1;
let _e269 = n_3;
let _e273 = sag_1;
let _e274 = u_1;
let _e275 = u_1;
X = ((_e268 * cos((3.1415927f / _e269))) * (1f - (_e273 * (1f - (_e274 * _e275)))));
let _e281 = l_2;
param_8 = _e281;
let _e282 = u_1;
param_9 = _e282;
let _e283 = R_1;
param_10 = _e283;
let _e284 = sag_1;
param_11 = _e284;
let _e285 = n_3;
param_12 = _e285;
let _e286 = hemGap((&param_8), (&param_9), (&param_10), (&param_11), (&param_12));
e = _e286;
let _e287 = e;
let _e289 = R_1;
cov = (smoothstep(-0.002f, 0.002f, _e287) * smoothstep(0f, 0.01f, _e289));
let _e292 = rise;
let _e294 = dome;
height = ((0.4f + _e292) * _e294);
let _e296 = q_1;
let _e297 = height;
let _e299 = size;
param_13 = (_e296 - ((vec2<f32>(0.04f, -0.06f) * _e297) * _e299));
let _e302 = turn;
param_14 = _e302;
let _e303 = rot((&param_13), (&param_14));
param_15 = _e303;
let _e304 = n_3;
param_16 = _e304;
let _e305 = panelAt((&param_15), (&param_16));
sp = _e305;
let _e306 = sp;
param_17 = _e306.xy;
let _e308 = n_3;
param_18 = _e308;
let _e309 = across((&param_17), (&param_18));
let _e310 = sp;
param_19 = _e310.xy;
param_20 = _e309;
let _e312 = R_1;
param_21 = _e312;
let _e313 = sag_1;
param_22 = _e313;
let _e314 = n_3;
param_23 = _e314;
let _e315 = hemGap((&param_19), (&param_20), (&param_21), (&param_22), (&param_23));
se = _e315;
let _e316 = height;
let _e319 = size;
soft = ((0.015f + (0.05f * _e316)) * _e319);
let _e322 = uniforms.shading;
let _e324 = dome;
let _e326 = size;
let _e328 = R_1;
let _e331 = soft;
let _e333 = soft;
let _e334 = se;
shadow = ((((0.55f * _e322) * _e324) * smoothstep(0f, (0.15f * _e326), _e328)) * smoothstep(-(_e331), _e333, _e334));
let _e338 = l_2[0u];
let _e339 = X;
rho = clamp((_e338 / max(_e339, 0.001f)), 0f, 1f);
let _e343 = rho;
let _e344 = rho;
bulge = (1f - (0.16f * (1f - (_e343 * _e344))));
let _e349 = k;
let _e351 = R_1;
over = (((1.1f * _e349) / max(_e351, 0.001f)) - 1f);
let _e355 = over;
let _e356 = over;
let _e357 = over;
over = (0.5f * (_e355 + sqrt(((_e356 * _e357) + 0.01f))));
let _e363 = qc;
let _e364 = over;
let _e366 = bulge;
let _e368 = g;
let _e371 = asp;
tuv = (vec2(0.5f) + ((_e363 * mix(((1f + _e364) * _e366), 1f, _e368)) / _e371));
let _e375 = tuv;
let _e376 = vec2(2f);
tuv = (vec2(1f) - abs((vec2(1f) - (_e375 - (floor((_e375 / _e376)) * _e376)))));
let _e386 = tuv;
param_24 = _e386;
let _e387 = getToColor((&param_24));
fabric = _e387;
let _e388 = size;
let _e390 = R_1;
let _e392 = dome;
w = (smoothstep(0f, (0.05f * _e388), _e390) * _e392);
let _e394 = u_1;
let _e397 = rho;
let _e400 = rho;
let _e404 = u_1;
let _e407 = rho;
let _e409 = rho;
crease = ((((cos((17f * _e394)) * (1f - _e397)) * (1f - _e400)) * 0.3f) + (((cos((9f * _e404)) * _e407) * _e409) * 0.06f));
let _e413 = w;
let _e414 = rho;
let _e416 = rho;
let _e419 = sag_1;
let _e422 = u_1;
let _e424 = rho;
let _e428 = crease;
grad = (vec2<f32>((-0.15f - ((0.75f * _e414) * _e416)), ((((0.35f + (1.6f * _e419)) * _e422) * (0.3f + (0.7f * _e424))) + _e428)) * _e413);
let _e433 = panel[2u];
let _e434 = turn;
let _e436 = grad;
param_25 = _e436;
param_26 = (_e433 - _e434);
let _e437 = rot((&param_25), (&param_26));
let _e438 = -(_e437);
nrm = normalize(vec3<f32>(_e438.x, _e438.y, 1f));
L = vec3<f32>(-0.42426407f, 0.56568545f, 0.70710677f);
let _e443 = nrm;
let _e444 = L;
let _e448 = L[2u];
let _e451 = uniforms.shading;
lit = mix(1f, (max(dot(_e443, _e444), 0f) / _e448), (0.8f * _e451));
let _e454 = L;
H = normalize((_e454 + vec3<f32>(0f, 0f, 1f)));
let _e457 = nrm;
let _e458 = H;
let _e463 = H[2u];
sheen = (pow(max(dot(_e457, _e458), 0f), 40f) - pow(_e463, 40f));
let _e467 = l_2[0u];
let _e468 = n_3;
px = (_e467 * sin((3.1415927f / _e468)));
let _e472 = u_1;
let _e475 = px;
rib = ((1f - abs(_e472)) * _e475);
let _e477 = rib;
let _e480 = px;
seam = ((1f - smoothstep(0.001f, 0.004f, _e477)) * smoothstep(0f, 0.03f, _e480));
let _e483 = rib;
let _e486 = rib;
let _e489 = px;
ridge = (((1f - smoothstep(0.004f, 0.02f, _e483)) * smoothstep(0.002f, 0.006f, _e486)) * smoothstep(0f, 0.06f, _e489));
let _e492 = e;
stitch = (1f - smoothstep(0.001f, 0.0025f, abs((_e492 - 0.012f))));
let _e497 = fabric;
let _e499 = lit;
let _e502 = uniforms.shading;
let _e503 = w;
let _e505 = seam;
let _e507 = stitch;
col = ((_e497.xyz * _e499) * (1f - ((_e502 * _e503) * ((0.45f * _e505) + (0.18f * _e507)))));
let _e514 = uniforms.shading;
let _e515 = w;
let _e517 = sheen;
let _e520 = ridge;
let _e523 = e;
let _e529 = col;
col = (_e529 + vec3(((_e514 * _e515) * (((0.18f * max(_e517, 0f)) + (0.07f * _e520)) + (0.07f * (1f - smoothstep(0f, 0.012f, _e523)))))));
let _e532 = (*uv_2);
param_27 = _e532;
let _e533 = getFromColor((&param_27));
from_ = _e533;
let _e534 = from_;
let _e537 = from_[3u];
let _e539 = shadow;
let _e541 = ((_e534.xyz * _e537) * (1f - _e539));
let _e543 = from_[3u];
c_1 = vec4<f32>(_e541.x, _e541.y, _e541.z, _e543);
let _e548 = l_2;
let _e549 = R_1;
let _e550 = n_3;
let _e554 = l_2[1u];
let _e557 = n_3;
tip = (_e548 - (vec2<f32>(cos((3.1415927f / _e550)), (select(1f, -1f, (_e554 < 0f)) * sin((3.1415927f / _e557)))) * _e549));
let _e564 = size;
let _e566 = w;
tipR = ((0.009f * _e564) * _e566);
let _e568 = tipR;
let _e570 = tipR;
let _e571 = tip;
let _e575 = w;
ball = ((1f - smoothstep((_e568 - 0.002f), _e570, length(_e571))) * smoothstep(0.2f, 0.6f, _e575));
let _e579 = panel[2u];
let _e580 = turn;
let _e582 = tip;
param_28 = _e582;
param_29 = (_e579 - _e580);
let _e583 = rot((&param_28), (&param_29));
let _e584 = tipR;
let _e588 = L;
shine = (0.7f + (0.5f * max(dot((_e583 / vec2(max(_e584, 0.001f))), _e588.xy), 0f)));
let _e594 = c_1;
let _e596 = uniforms.metal;
let _e598 = shine;
let _e599 = (_e596.xyz * _e598);
let _e604 = ball;
let _e607 = uniforms.metal[3u];
c_1 = mix(_e594, vec4<f32>(_e599.x, _e599.y, _e599.z, 1f), vec4((_e604 * _e607)));
let _e611 = c_1;
let _e612 = col;
let _e614 = fabric[3u];
let _e615 = (_e612 * _e614);
let _e617 = fabric[3u];
let _e622 = cov;
c_1 = mix(_e611, vec4<f32>(_e615.x, _e615.y, _e615.z, _e617), vec4(_e622));
let _e625 = q_1;
let _e627 = size;
let _e629 = w;
r = (length(_e625) / (((0.022f * _e627) * _e629) + 0.0001f));
let _e633 = q_1;
let _e634 = q_1;
let _e639 = L;
let _e643 = r;
let _e647 = r;
cone = ((0.75f + ((0.45f * dot((_e633 / vec2(max(length(_e634), 0.0001f))), _e639.xy)) * min(_e643, 1f))) + (0.35f * (1f - smoothstep(0.25f, 0.4f, _e647))));
let _e652 = r;
let _e655 = w;
cap = ((1f - smoothstep(0.88f, 1f, _e652)) * smoothstep(0f, 0.2f, _e655));
let _e658 = c_1;
let _e660 = uniforms.metal;
let _e662 = cone;
let _e663 = (_e660.xyz * _e662);
let _e668 = cap;
let _e671 = uniforms.metal[3u];
let _e673 = cov;
c_1 = mix(_e658, vec4<f32>(_e663.x, _e663.y, _e663.z, 1f), vec4(((_e668 * _e671) * _e673)));
let _e678 = c_1[3u];
if (_e678 > 0f) {
let _e680 = c_1;
let _e683 = c_1[3u];
let _e685 = (_e680.xyz / vec3(_e683));
let _e687 = c_1[3u];
local_1 = vec4<f32>(_e685.x, _e685.y, _e685.z, _e687);
} else {
local_1 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e692 = local_1;
return _e692;
}
`,
  },
  WarpSpeed: {
    author: "gre",
    licence: "MIT",
    params: {
      center: { kind: "vector", value: [0.5, 0.5] },
      streaks: { kind: "number", value: 160, min: 20, max: 400 },
      streakColor: { kind: "color", value: [0.78, 0.88, 1, 1] },
      strength: { kind: "number", value: 0.6, min: 0, max: 1 },
      flash: { kind: "number", value: 0.5, min: 0, max: 1 },
    },
    source: `// WarpSpeed — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/WarpSpeed.glsl
// Author: gre
// License: MIT
// Description: The camera jumps to light speed: star streaks shoot out from the center and stretch longer and longer while the outgoing image is pulled into a radial smear, then after a flash the incoming image emerges from the center as the streaks shrink back
struct Uniforms {
center: vec2<f32>,
streaks: f32,
streakColor: vec4<f32>,
strength: f32,
flash: f32,
}
fn hash(p: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e65 = (*p);
p3_ = fract((_e65.xyx * 0.1031f));
let _e69 = p3_;
let _e70 = p3_;
let _e75 = p3_;
p3_ = (_e75 + vec3(dot(_e69, (_e70.yzx + vec3(33.33f)))));
let _e79 = p3_[0u];
let _e81 = p3_[1u];
let _e84 = p3_[2u];
return fract(((_e79 + _e81) * _e84));
}
fn stars(a: ptr<function, f32>, r: ptr<function, f32>, n: ptr<function, f32>, layer: ptr<function, f32>, travel: ptr<function, f32>, speed: ptr<function, f32>, reach: ptr<function, f32>) -> f32 {
var cell: f32;
var h1_: f32;
var param: vec2<f32>;
var h2_: f32;
var param_1: vec2<f32>;
var h3_: f32;
var param_2: vec2<f32>;
var life: f32;
var head: f32;
var tail: f32;
var along: f32;
var inside: f32;
var profile: f32;
var f: f32;
var cellWidth: f32;
var offset: f32;
var across: f32;
var width: f32;
var x: f32;
var line: f32;
var fade: f32;
var param_3: vec2<f32>;
let _e92 = (*a);
let _e93 = (*n);
cell = floor((_e92 * _e93));
let _e96 = cell;
let _e97 = (*layer);
param = vec2<f32>(_e96, _e97);
let _e99 = hash((&param));
h1_ = _e99;
let _e100 = cell;
let _e101 = (*layer);
param_1 = vec2<f32>(_e100, (_e101 + 17f));
let _e104 = hash((&param_1));
h2_ = _e104;
let _e105 = cell;
let _e106 = (*layer);
param_2 = vec2<f32>(_e105, (_e106 + 31f));
let _e109 = hash((&param_2));
h3_ = _e109;
let _e110 = h1_;
let _e111 = (*travel);
let _e112 = h2_;
life = fract((_e110 + (_e111 * (0.6f + (0.8f * _e112)))));
let _e118 = (*reach);
let _e119 = life;
head = (_e118 * (0.05f + (1.05f * pow(_e119, 1.4f))));
let _e124 = head;
let _e125 = (*speed);
let _e126 = h3_;
tail = (_e124 * (1f - min(0.9f, (_e125 * (0.15f + (0.5f * _e126))))));
let _e133 = (*r);
let _e134 = tail;
let _e136 = head;
let _e137 = tail;
along = clamp(((_e133 - _e134) / max((_e136 - _e137), 0.0001f)), 0f, 1f);
let _e142 = tail;
let _e143 = (*r);
let _e145 = head;
let _e147 = head;
let _e148 = (*r);
inside = (step(_e142, _e143) * (1f - smoothstep((_e145 - 0.006f), _e147, _e148)));
let _e152 = inside;
let _e153 = along;
let _e155 = along;
profile = ((_e152 * _e153) * _e155);
let _e157 = (*a);
let _e158 = (*n);
f = fract((_e157 * _e158));
let _e161 = (*r);
let _e163 = (*n);
cellWidth = ((6.2831855f * _e161) / _e163);
let _e165 = h3_;
offset = (0.3f + (0.4f * _e165));
let _e168 = f;
let _e169 = offset;
let _e171 = cellWidth;
across = ((_e168 - _e169) * _e171);
let _e173 = (*r);
let _e175 = (*reach);
let _e178 = cellWidth;
width = min((0.0014f + ((0.002f * _e173) / _e175)), (0.15f * _e178));
let _e181 = across;
let _e182 = across;
let _e184 = width;
let _e185 = width;
x = ((_e181 * _e182) / (_e184 * _e185));
let _e188 = x;
let _e191 = x;
let _e197 = f;
let _e198 = f;
line = ((exp(-(_e188)) + (0.25f * exp((-(_e191) / 9f)))) * smoothstep(0f, 0.2f, min(_e197, (1f - _e198))));
let _e203 = life;
let _e205 = life;
fade = (smoothstep(0f, 0.2f, _e203) * (1f - smoothstep(0.9f, 1f, _e205)));
let _e209 = profile;
let _e210 = line;
let _e212 = fade;
let _e214 = h2_;
let _e218 = cell;
let _e219 = (*layer);
param_3 = vec2<f32>(_e218, (_e219 + 43f));
let _e222 = hash((&param_3));
return ((((_e209 * _e210) * _e212) * (0.4f + (0.6f * _e214))) * step(0.25f, _e222));
}
fn getFromColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e65 = (*uv)[0u];
let _e67 = (*uv)[1u];
let _e70 = gl_from(vec2<f32>(_e65, (1f - _e67)));
return _e70;
}
fn getToColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e65 = (*uv_1)[0u];
let _e67 = (*uv_1)[1u];
let _e70 = gl_to(vec2<f32>(_e65, (1f - _e67)));
return _e70;
}
fn smear(uv_2: ptr<function, vec2<f32>>, k: ptr<function, f32>, b: ptr<function, f32>, jitter: ptr<function, f32>, incoming: ptr<function, bool>) -> vec4<f32> {
var c: vec4<f32>;
var local: vec4<f32>;
var param_4: vec2<f32>;
var param_5: vec2<f32>;
var sum: vec4<f32>;
var i: i32;
var s: f32;
var q: vec2<f32>;
var c_1: vec4<f32>;
var local_1: vec4<f32>;
var param_6: vec2<f32>;
var param_7: vec2<f32>;
let _e80 = (*b);
let _e82 = (*k);
if ((_e80 <= 0f) && (_e82 >= 1f)) {
let _e85 = (*incoming);
if _e85 {
let _e86 = (*uv_2);
param_4 = _e86;
let _e87 = getToColor((&param_4));
local = _e87;
} else {
let _e88 = (*uv_2);
param_5 = _e88;
let _e89 = getFromColor((&param_5));
local = _e89;
}
let _e90 = local;
c = _e90;
let _e91 = c;
let _e94 = c[3u];
let _e95 = (_e91.xyz * _e94);
let _e97 = c[3u];
return vec4<f32>(_e95.x, _e95.y, _e95.z, _e97);
}
sum = vec4<f32>(0f, 0f, 0f, 0f);
i = 0i;
loop {
let _e102 = i;
if (_e102 < 12i) {
let _e104 = (*k);
let _e105 = (*b);
let _e106 = i;
let _e108 = (*jitter);
s = (_e104 * (1f - ((_e105 * (f32(_e106) + _e108)) / 12f)));
let _e115 = uniforms.center;
let _e116 = (*uv_2);
let _e118 = uniforms.center;
let _e120 = s;
q = (_e115 + ((_e116 - _e118) * _e120));
let _e123 = (*incoming);
if _e123 {
let _e124 = q;
param_6 = _e124;
let _e125 = getToColor((&param_6));
local_1 = _e125;
} else {
let _e126 = q;
param_7 = _e126;
let _e127 = getFromColor((&param_7));
local_1 = _e127;
}
let _e128 = local_1;
c_1 = _e128;
let _e129 = c_1;
let _e132 = c_1[3u];
let _e133 = (_e129.xyz * _e132);
let _e135 = c_1[3u];
let _e140 = sum;
sum = (_e140 + vec4<f32>(_e133.x, _e133.y, _e133.z, _e135));
continue;
} else {
break;
}
continuing {
let _e142 = i;
i = (_e142 + 1i);
}
}
let _e144 = sum;
return (_e144 / vec4(12f));
}
fn transition(uv_3: ptr<function, vec2<f32>>) -> vec4<f32> {
var p_1: f32;
var aspect: vec2<f32>;
var d: vec2<f32>;
var r_1: f32;
var a_1: f32;
var far: vec2<f32>;
var reach_1: f32;
var speed_1: f32;
var travel_1: f32;
var jitter_1: f32;
var param_8: vec2<f32>;
var goOut: f32;
var goIn: f32;
var soft: f32;
var edge: f32;
var m: f32;
var before: vec4<f32>;
var after: vec4<f32>;
var param_9: vec2<f32>;
var param_10: f32;
var param_11: f32;
var param_12: f32;
var param_13: bool;
var param_14: vec2<f32>;
var param_15: f32;
var param_16: f32;
var param_17: f32;
var param_18: bool;
var c_2: vec4<f32>;
var dark: f32;
var local_2: f32;
var n_1: f32;
var len: f32;
var s_1: f32;
var param_19: f32;
var param_20: f32;
var param_21: f32;
var param_22: f32;
var param_23: f32;
var param_24: f32;
var param_25: f32;
var param_26: f32;
var param_27: f32;
var param_28: f32;
var param_29: f32;
var param_30: f32;
var param_31: f32;
var param_32: f32;
var core: f32;
var peak: f32;
var glow: f32;
var light: vec3<f32>;
var local_3: vec4<f32>;
let _e118 = nsh.progress;
p_1 = _e118;
let _e120 = (nsh.size.x / nsh.size.y);
aspect = vec2<f32>(_e120, 1f);
let _e122 = (*uv_3);
let _e124 = uniforms.center;
let _e126 = aspect;
d = ((_e122 - _e124) * _e126);
let _e128 = d;
r_1 = length(_e128);
let _e131 = d[1u];
let _e133 = d[0u];
a_1 = ((atan2(_e131, (_e133 + 0.000001f)) / 6.2831855f) + 0.5f);
let _e139 = uniforms.center;
let _e141 = uniforms.center;
let _e145 = aspect;
far = (max(_e139, (vec2(1f) - _e141)) * _e145);
let _e147 = far;
reach_1 = length(_e147);
let _e149 = p_1;
speed_1 = sin((3.1415927f * _e149));
let _e152 = speed_1;
let _e153 = speed_1;
speed_1 = (_e153 * _e152);
let _e155 = p_1;
let _e156 = p_1;
travel_1 = (3f * (_e155 - (sin((6.2831855f * _e156)) / 6.2831855f)));
let _e162 = (*uv_3);
let _e163 = aspect;
param_8 = floor(((_e162 * _e163) * 997f));
let _e167 = hash((&param_8));
jitter_1 = _e167;
let _e168 = p_1;
goOut = smoothstep(0f, 0.55f, _e168);
let _e170 = p_1;
goIn = (1f - smoothstep(0.45f, 1f, _e170));
let _e173 = reach_1;
soft = (0.35f * _e173);
let _e175 = soft;
let _e177 = reach_1;
let _e178 = soft;
let _e180 = p_1;
edge = mix(-(_e175), (_e177 + _e178), smoothstep(0.42f, 0.78f, _e180));
let _e183 = edge;
let _e184 = soft;
let _e186 = edge;
let _e187 = r_1;
m = (1f - smoothstep((_e183 - _e184), _e186, _e187));
before = vec4<f32>(0f, 0f, 0f, 0f);
after = vec4<f32>(0f, 0f, 0f, 0f);
let _e190 = m;
if (_e190 < 1f) {
let _e193 = uniforms.strength;
let _e195 = goOut;
let _e197 = goOut;
let _e201 = uniforms.strength;
let _e203 = goOut;
let _e205 = (*uv_3);
param_9 = _e205;
param_10 = (1f - (((0.3f * _e193) * _e195) * _e197));
param_11 = ((0.6f * _e201) * _e203);
let _e206 = jitter_1;
param_12 = _e206;
param_13 = false;
let _e207 = smear((&param_9), (&param_10), (&param_11), (&param_12), (&param_13));
before = _e207;
}
let _e208 = m;
if (_e208 > 0f) {
let _e211 = uniforms.strength;
let _e213 = goIn;
let _e215 = goIn;
let _e219 = uniforms.strength;
let _e221 = goIn;
let _e223 = (*uv_3);
param_14 = _e223;
param_15 = (1f - (((0.3f * _e211) * _e213) * _e215));
param_16 = ((0.6f * _e219) * _e221);
let _e224 = jitter_1;
param_17 = _e224;
param_18 = true;
let _e225 = smear((&param_14), (&param_15), (&param_16), (&param_17), (&param_18));
after = _e225;
}
let _e226 = before;
let _e227 = after;
let _e228 = m;
c_2 = mix(_e226, _e227, vec4(_e228));
let _e231 = p_1;
if (_e231 < 0.5f) {
let _e233 = speed_1;
local_2 = _e233;
} else {
let _e234 = speed_1;
let _e235 = speed_1;
let _e237 = speed_1;
local_2 = ((_e234 * _e235) * _e237);
}
let _e239 = local_2;
dark = _e239;
let _e241 = uniforms.strength;
let _e245 = dark;
let _e248 = c_2;
let _e250 = (_e248.xyz * (1f - ((0.65f * (0.5f + (0.5f * _e241))) * _e245)));
c_2[0u] = _e250.x;
c_2[1u] = _e250.y;
c_2[2u] = _e250.z;
let _e258 = uniforms.streaks;
n_1 = max(floor(_e258), 1f);
let _e261 = speed_1;
let _e263 = uniforms.strength;
len = (_e261 * (0.5f + (1.5f * _e263)));
let _e267 = a_1;
param_19 = _e267;
let _e268 = r_1;
param_20 = _e268;
let _e269 = n_1;
param_21 = _e269;
param_22 = 1f;
let _e270 = travel_1;
param_23 = _e270;
let _e271 = len;
param_24 = _e271;
let _e272 = reach_1;
param_25 = _e272;
let _e273 = stars((&param_19), (&param_20), (&param_21), (&param_22), (&param_23), (&param_24), (&param_25));
s_1 = _e273;
let _e274 = a_1;
let _e277 = n_1;
let _e281 = travel_1;
param_26 = fract((_e274 + 0.37f));
let _e283 = r_1;
param_27 = _e283;
param_28 = max(floor((_e277 * 0.71f)), 1f);
param_29 = 2f;
param_30 = (_e281 * 1.3f);
let _e284 = len;
param_31 = _e284;
let _e285 = reach_1;
param_32 = _e285;
let _e286 = stars((&param_26), (&param_27), (&param_28), (&param_29), (&param_30), (&param_31), (&param_32));
let _e287 = s_1;
s_1 = (_e287 + _e286);
let _e289 = r_1;
let _e290 = reach_1;
core = (_e289 / (0.35f * _e290));
let _e293 = p_1;
peak = ((_e293 - 0.5f) * 9f);
let _e297 = uniforms.flash;
let _e298 = peak;
let _e300 = peak;
let _e304 = speed_1;
let _e306 = core;
let _e308 = core;
glow = (((_e297 * exp((-(_e298) * _e300))) * _e304) * (0.35f + (0.9f * exp((-(_e306) * _e308)))));
let _e315 = uniforms.streakColor;
let _e319 = uniforms.streakColor[3u];
let _e321 = s_1;
let _e323 = speed_1;
let _e325 = glow;
light = ((_e315.xyz * _e319) * (((2.2f * _e321) * _e323) + _e325));
let _e329 = c_2[3u];
if (_e329 > 0f) {
let _e331 = c_2;
let _e334 = c_2[3u];
let _e337 = light;
let _e341 = clamp(((_e331.xyz / vec3(_e334)) + _e337), vec3(0f), vec3(1f));
let _e343 = c_2[3u];
local_3 = vec4<f32>(_e341.x, _e341.y, _e341.z, _e343);
} else {
local_3 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e348 = local_3;
return _e348;
}
`,
  },
  WaterDrop: {
    author: "Paweł Płóciennik",
    licence: "MIT",
    params: {
      amplitude: { kind: "number", value: 30, min: 10, max: 80 },
      speed: { kind: "number", value: 30, min: 0, max: 80 },
      center: { kind: "vector", value: [0.5, 0.5] },
      refraction: { kind: "number", value: 0.015, min: 0, max: 0.08 },
      highlight: { kind: "number", value: 0.5, min: 0, max: 1 },
    },
    source: `// WaterDrop — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/WaterDrop.glsl
// Author: Paweł Płóciennik
// License: MIT
// Description: A drop falls into the image like into still water: round ripples spread out from where it hits, bending the image with glints on their slopes, the incoming image shows up inside the leading ripple, and the water calms down
struct Uniforms {
amplitude: f32,
speed: f32,
center: vec2<f32>,
refraction: f32,
highlight: f32,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e40 = (*uv)[0u];
let _e42 = (*uv)[1u];
let _e45 = gl_to(vec2<f32>(_e40, (1f - _e42)));
return _e45;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e40 = (*uv_1)[0u];
let _e42 = (*uv_1)[1u];
let _e45 = gl_from(vec2<f32>(_e40, (1f - _e42)));
return _e45;
}
fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e39 = (*v);
let _e40 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e39 - (floor((_e39 / _e40)) * _e40)))));
}
fn wave(s: ptr<function, f32>, k: ptr<function, f32>, lambda: ptr<function, f32>, t: ptr<function, f32>) -> f32 {
var env: f32;
let _e43 = (*lambda);
let _e45 = (*lambda);
let _e47 = (*s);
let _e49 = (*s);
let _e51 = (*lambda);
env = (smoothstep((-0.3f * _e43), (0.6f * _e45), _e47) * exp((-(_e49) / (3.5f * _e51))));
let _e56 = env;
let _e57 = (*k);
let _e58 = (*s);
let _e61 = uniforms.speed;
let _e62 = (*t);
return (_e56 * sin(((_e57 * _e58) + (_e61 * _e62))));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var k_1: f32;
var lambda_1: f32;
var q: vec2<f32>;
var r: f32;
var dir: vec2<f32>;
var local: vec2<f32>;
var far: vec2<f32>;
var R: f32;
var edge: f32;
var soft: f32;
var t_1: f32;
var e: f32;
var front: f32;
var s_1: f32;
var calm: f32;
var d: f32;
var r0_: f32;
var slope: f32;
var param: f32;
var param_1: f32;
var param_2: f32;
var param_3: f32;
var param_4: f32;
var param_5: f32;
var param_6: f32;
var param_7: f32;
var offset: vec2<f32>;
var ca: vec4<f32>;
var param_8: vec2<f32>;
var param_9: vec2<f32>;
var cb: vec4<f32>;
var param_10: vec2<f32>;
var param_11: vec2<f32>;
var m: f32;
var c: vec4<f32>;
var h: f32;
var param_12: f32;
var param_13: f32;
var param_14: f32;
var param_15: f32;
var lit: f32;
var glint: f32;
var local_1: vec4<f32>;
let _e83 = uniforms.amplitude;
k_1 = (2f * max(_e83, 1f));
let _e86 = k_1;
lambda_1 = (6.2831855f / _e86);
let _e88 = (*uv_2);
let _e90 = uniforms.center;
let _e93 = (nsh.size.x / nsh.size.y);
q = ((_e88 - _e90) * vec2<f32>(_e93, 1f));
let _e96 = q;
r = length(_e96);
let _e98 = r;
if (_e98 > 0f) {
let _e100 = q;
let _e101 = r;
local = (_e100 / vec2(_e101));
} else {
local = vec2<f32>(0f, 0f);
}
let _e104 = local;
dir = _e104;
let _e106 = uniforms.center;
let _e108 = uniforms.center;
let _e113 = (nsh.size.x / nsh.size.y);
far = (max(_e106, (vec2(1f) - _e108)) * vec2<f32>(_e113, 1f));
let _e116 = far;
R = length(_e116);
let _e118 = lambda_1;
edge = (0.35f * _e118);
let _e120 = lambda_1;
soft = (0.1f * _e120);
let _e123 = nsh.progress;
t_1 = _e123;
let _e124 = t_1;
let _e125 = t_1;
let _e127 = t_1;
e = mix(_e124, (1f - ((1f - _e125) * (1f - _e127))), 0.4f);
let _e132 = lambda_1;
let _e134 = R;
let _e135 = edge;
let _e137 = soft;
let _e140 = e;
front = mix((-0.3f * _e132), (((_e134 + _e135) + _e137) + 0.01f), _e140);
let _e142 = front;
let _e143 = r;
s_1 = (_e142 - _e143);
let _e145 = t_1;
calm = (1f - smoothstep(0.55f, 1f, _e145));
let _e148 = calm;
let _e149 = calm;
calm = (_e149 * _e148);
let _e151 = lambda_1;
d = (0.02f * _e151);
let _e153 = r;
let _e154 = d;
r0_ = max((_e153 - _e154), 0f);
let _e157 = calm;
let _e158 = front;
let _e159 = r;
let _e161 = d;
param = ((_e158 - _e159) - _e161);
let _e163 = k_1;
param_1 = _e163;
let _e164 = lambda_1;
param_2 = _e164;
let _e165 = t_1;
param_3 = _e165;
let _e166 = wave((&param), (&param_1), (&param_2), (&param_3));
let _e167 = front;
let _e168 = r0_;
param_4 = (_e167 - _e168);
let _e170 = k_1;
param_5 = _e170;
let _e171 = lambda_1;
param_6 = _e171;
let _e172 = t_1;
param_7 = _e172;
let _e173 = wave((&param_4), (&param_5), (&param_6), (&param_7));
let _e176 = r;
let _e177 = d;
let _e179 = r0_;
let _e181 = k_1;
slope = ((_e157 * (_e166 - _e173)) / (((_e176 + _e177) - _e179) * _e181));
let _e184 = dir;
let _e185 = slope;
let _e188 = uniforms.refraction;
let _e191 = (nsh.size.x / nsh.size.y);
offset = (((_e184 * _e185) * _e188) / vec2<f32>(_e191, 1f));
let _e194 = (*uv_2);
let _e195 = offset;
param_8 = (_e194 - _e195);
let _e197 = mirror((&param_8));
param_9 = _e197;
let _e198 = getFromColor((&param_9));
ca = _e198;
let _e199 = (*uv_2);
let _e200 = offset;
param_10 = (_e199 - _e200);
let _e202 = mirror((&param_10));
param_11 = _e202;
let _e203 = getToColor((&param_11));
cb = _e203;
let _e204 = edge;
let _e205 = soft;
let _e207 = edge;
let _e208 = soft;
let _e210 = s_1;
m = smoothstep((_e204 - _e205), (_e207 + _e208), _e210);
let _e212 = ca;
let _e215 = ca[3u];
let _e216 = (_e212.xyz * _e215);
let _e218 = ca[3u];
let _e223 = cb;
let _e226 = cb[3u];
let _e227 = (_e223.xyz * _e226);
let _e229 = cb[3u];
let _e234 = m;
c = mix(vec4<f32>(_e216.x, _e216.y, _e216.z, _e218), vec4<f32>(_e227.x, _e227.y, _e227.z, _e229), vec4(_e234));
let _e237 = calm;
let _e238 = s_1;
param_12 = _e238;
let _e239 = k_1;
param_13 = _e239;
let _e240 = lambda_1;
param_14 = _e240;
let _e241 = t_1;
param_15 = _e241;
let _e242 = wave((&param_12), (&param_13), (&param_14), (&param_15));
h = (_e237 * _e242);
let _e244 = dir;
let _e247 = slope;
lit = (-(dot(_e244, vec2<f32>(-0.6f, 0.8f))) * _e247);
let _e250 = uniforms.highlight;
let _e251 = h;
let _e253 = lit;
let _e257 = lit;
glint = (_e250 * (((0.2f * _e251) + (0.6f * smoothstep(0.2f, 0.9f, _e253))) - (0.3f * smoothstep(0.2f, 0.9f, -(_e257)))));
let _e263 = c;
let _e265 = glint;
let _e267 = c[3u];
let _e272 = c[3u];
let _e275 = clamp((_e263.xyz + vec3((_e265 * _e267))), vec3(0f), vec3(_e272));
c[0u] = _e275.x;
c[1u] = _e275.y;
c[2u] = _e275.z;
let _e283 = c[3u];
if (_e283 > 0f) {
let _e285 = c;
let _e288 = c[3u];
let _e290 = (_e285.xyz / vec3(_e288));
let _e292 = c[3u];
local_1 = vec4<f32>(_e290.x, _e290.y, _e290.z, _e292);
} else {
local_1 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e297 = local_1;
return _e297;
}
`,
  },
  WaveWipe: {
    author: "gre",
    licence: "MIT",
    params: {
      direction: { kind: "vector", value: [1, 0] },
      curl: { kind: "number", value: 0.3, min: 0.1, max: 0.45 },
      foam: { kind: "number", value: 0.6, min: 0, max: 1 },
      refraction: { kind: "number", value: 0.04, min: 0, max: 0.1 },
      water: { kind: "color", value: [0.05, 0.36, 0.46, 0.75] },
      foamColor: { kind: "color", value: [1, 1, 1, 1] },
    },
    source: `// WaveWipe — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/WaveWipe.glsl
// Author: gre
// License: MIT
// Description: A breaking wave crashes across the frame, its lip curling over in front of its face and throwing foam and spray ahead, its shadow darkening the outgoing image; the incoming image is left behind it, tinted and bent by the water, clearing as the wave passes
struct Uniforms {
direction: vec2<f32>,
curl: f32,
foam: f32,
refraction: f32,
water: vec4<f32>,
foamColor: vec4<f32>,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e89 = (*uv)[0u];
let _e91 = (*uv)[1u];
let _e94 = gl_to(vec2<f32>(_e89, (1f - _e91)));
return _e94;
}
fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
let _e88 = (*v);
let _e89 = vec2(2f);
return (vec2(1f) - abs((vec2(1f) - (_e88 - (floor((_e88 / _e89)) * _e89)))));
}
fn hash12(v_1: ptr<function, vec2<f32>>) -> f32 {
var v3_: vec3<f32>;
let _e89 = (*v_1);
v3_ = fract((_e89.xyx * 0.1031f));
let _e93 = v3_;
let _e94 = v3_;
let _e99 = v3_;
v3_ = (_e99 + vec3(dot(_e93, (_e94.yzx + vec3(33.33f)))));
let _e103 = v3_[0u];
let _e105 = v3_[1u];
let _e108 = v3_[2u];
return fract(((_e103 + _e105) * _e108));
}
fn droplets(q: ptr<function, vec2<f32>>, cell: ptr<function, f32>, density: ptr<function, f32>, seed: ptr<function, f32>) -> f32 {
var g: vec2<f32>;
var id: vec2<f32>;
var param: vec2<f32>;
var r: f32;
var param_1: vec2<f32>;
var c: vec2<f32>;
var param_2: vec2<f32>;
var param_3: vec2<f32>;
var px: f32;
let _e100 = (*q);
let _e101 = (*cell);
g = (_e100 / vec2(_e101));
let _e104 = g;
id = floor(_e104);
let _e106 = id;
let _e107 = (*seed);
param = (_e106 + vec2(_e107));
let _e110 = hash12((&param));
let _e111 = (*density);
if (_e110 >= _e111) {
return 0f;
}
let _e113 = id;
let _e114 = (*seed);
param_1 = ((_e113 + vec2(_e114)) + vec2(4.7f));
let _e119 = hash12((&param_1));
r = (0.1f + (0.2f * _e119));
let _e122 = id;
let _e125 = r;
let _e127 = id;
let _e128 = (*seed);
param_2 = ((_e127 + vec2(_e128)) + vec2(1.3f));
let _e133 = hash12((&param_2));
let _e134 = id;
let _e135 = (*seed);
param_3 = ((_e134 + vec2(_e135)) + vec2(8.1f));
let _e140 = hash12((&param_3));
c = ((_e122 + vec2(0.5f)) + (((vec2<f32>(_e133, _e140) * 2f) - vec2(1f)) * (0.45f - _e125)));
let _e147 = (*cell);
px = (0.002f / _e147);
let _e149 = r;
let _e150 = px;
let _e152 = r;
let _e153 = px;
let _e155 = g;
let _e156 = c;
return (1f - smoothstep((_e149 - _e150), (_e152 + _e153), length((_e155 - _e156))));
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e89 = (*uv_1)[0u];
let _e91 = (*uv_1)[1u];
let _e94 = gl_from(vec2<f32>(_e89, (1f - _e91)));
return _e94;
}
fn vnoise(v_2: ptr<function, vec2<f32>>) -> f32 {
var i: vec2<f32>;
var f: vec2<f32>;
var param_4: vec2<f32>;
var param_5: vec2<f32>;
var param_6: vec2<f32>;
var param_7: vec2<f32>;
let _e94 = (*v_2);
i = floor(_e94);
let _e96 = (*v_2);
f = fract(_e96);
let _e98 = f;
let _e99 = f;
let _e101 = f;
f = ((_e98 * _e99) * (vec2(3f) - (_e101 * 2f)));
let _e106 = i;
param_4 = _e106;
let _e107 = hash12((&param_4));
let _e108 = i;
param_5 = (_e108 + vec2<f32>(1f, 0f));
let _e110 = hash12((&param_5));
let _e112 = f[0u];
let _e114 = i;
param_6 = (_e114 + vec2<f32>(0f, 1f));
let _e116 = hash12((&param_6));
let _e117 = i;
param_7 = (_e117 + vec2<f32>(1f, 1f));
let _e119 = hash12((&param_7));
let _e121 = f[0u];
let _e124 = f[1u];
return mix(mix(_e107, _e110, _e112), mix(_e116, _e119, _e121), _e124);
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var t: f32;
var dir: vec2<f32>;
var local: vec2<f32>;
var up: vec2<f32>;
var e: f32;
var w: f32;
var p: vec2<f32>;
var q_1: vec2<f32>;
var E: f32;
var R: f32;
var Rb: f32;
var tipAngle: f32;
var travel: f32;
var C: vec2<f32>;
var d: vec2<f32>;
var r_1: f32;
var ang: f32;
var k: f32;
var rIn: f32;
var curled: bool;
var s: f32;
var face: f32;
var behind: f32;
var wet: f32;
var local_1: f32;
var lip: f32;
var local_2: f32;
var n: f32;
var param_8: vec2<f32>;
var a: vec4<f32>;
var param_9: vec2<f32>;
var gap: f32;
var shade: f32;
var fwd: f32;
var zone: f32;
var sq: vec2<f32>;
var thin: f32;
var spray: f32;
var param_10: vec2<f32>;
var param_11: f32;
var param_12: f32;
var param_13: f32;
var param_14: vec2<f32>;
var param_15: f32;
var param_16: f32;
var param_17: f32;
var mist: f32;
var band: f32;
var bend: f32;
var off: vec2<f32>;
var b: vec4<f32>;
var param_18: vec2<f32>;
var param_19: vec2<f32>;
var luma: f32;
var tinted: vec3<f32>;
var local_3: f32;
var crest: f32;
var local_4: f32;
var churn: f32;
var c_1: vec4<f32>;
var local_5: vec4<f32>;
var phi_290_: bool;
var phi_291_: bool;
let _e150 = nsh.progress;
t = _e150;
let _e152 = uniforms.direction;
if (length(_e152) > 0f) {
let _e156 = uniforms.direction;
local = normalize(_e156);
} else {
local = vec2<f32>(1f, 0f);
}
let _e158 = local;
dir = _e158;
let _e160 = dir[1u];
let _e163 = dir[0u];
up = vec2<f32>(-(_e160), _e163);
let _e166 = up[1u];
let _e167 = (_e166 < 0f);
phi_291_ = _e167;
if !(_e167) {
let _e170 = up[1u];
let _e171 = (_e170 == 0f);
phi_290_ = _e171;
if _e171 {
let _e173 = up[0u];
phi_290_ = (_e173 > 0f);
}
let _e176 = phi_290_;
phi_291_ = _e176;
}
let _e178 = phi_291_;
if _e178 {
let _e179 = up;
up = -(_e179);
}
let _e182 = dir[0u];
let _e185 = (nsh.size.x / nsh.size.y);
let _e188 = dir[1u];
e = (0.5f * ((abs(_e182) * _e185) + abs(_e188)));
let _e193 = up[0u];
let _e196 = (nsh.size.x / nsh.size.y);
let _e199 = up[1u];
w = (0.5f * ((abs(_e193) * _e196) + abs(_e199)));
let _e203 = (*uv_2);
let _e207 = (nsh.size.x / nsh.size.y);
let _e210 = w;
p = (((_e203 - vec2(0.5f)) * vec2<f32>(_e207, 1f)) / vec2((2f * _e210)));
let _e214 = p;
let _e215 = dir;
let _e217 = p;
let _e218 = up;
q_1 = vec2<f32>(dot(_e214, _e215), (dot(_e217, _e218) + 0.5f));
let _e222 = e;
let _e223 = w;
E = (_e222 / (2f * _e223));
let _e227 = uniforms.curl;
R = max(_e227, 0.01f);
let _e229 = R;
Rb = (0.5f * _e229);
let _e231 = t;
tipAngle = (3.1415927f * (0.08f - (0.5f * smoothstep(0f, 0.85f, _e231))));
let _e236 = t;
let _e237 = t;
let _e238 = t;
let _e240 = t;
travel = mix(_e236, ((_e237 * _e238) * (3f - (2f * _e240))), 0.25f);
let _e245 = E;
let _e247 = R;
let _e250 = E;
let _e251 = Rb;
let _e255 = travel;
let _e257 = R;
C = vec2<f32>(mix(((-(_e245) - _e247) - 0.25f), (((_e250 + _e251) + 0.35f) + 0.4f), _e255), (1.02f - _e257));
let _e260 = q_1;
let _e261 = C;
d = (_e260 - _e261);
let _e264 = d[0u];
if (_e264 == 0f) {
d[0u] = 0.000001f;
}
let _e267 = d;
r_1 = length(_e267);
let _e270 = d[1u];
let _e272 = d[0u];
ang = atan2(_e270, _e272);
let _e274 = ang;
let _e275 = tipAngle;
let _e277 = tipAngle;
k = clamp(((_e274 - _e275) / (3.1415927f - _e277)), 0f, 1f);
let _e281 = R;
let _e282 = R;
let _e283 = Rb;
let _e285 = k;
let _e287 = k;
rIn = (_e281 - ((_e282 - _e283) * (1f - ((1f - _e285) * (1f - _e287)))));
let _e293 = ang;
let _e294 = tipAngle;
curled = (_e293 >= _e294);
let _e297 = q_1[1u];
let _e299 = C[1u];
s = (1f - clamp((_e297 / _e299), 0f, 1f));
let _e304 = C[0u];
let _e305 = Rb;
let _e307 = s;
let _e309 = s;
face = ((_e304 - _e305) - ((0.35f * _e307) * _e309));
let _e312 = face;
let _e314 = q_1[0u];
behind = (_e312 - _e314);
let _e316 = curled;
if _e316 {
let _e317 = r_1;
let _e318 = rIn;
let _e321 = ang;
if (_e321 > 1.5707964f) {
local_1 = 1f;
} else {
let _e323 = r_1;
let _e324 = R;
local_1 = (1f - smoothstep(-0.002f, 0.002f, (_e323 - _e324)));
}
let _e328 = local_1;
wet = (smoothstep(-0.002f, 0.002f, (_e317 - _e318)) * _e328);
} else {
let _e330 = behind;
wet = smoothstep(-0.002f, 0.002f, _e330);
}
let _e332 = curled;
if _e332 {
let _e333 = ang;
local_2 = (1f - smoothstep(1.2707963f, 2.0707963f, _e333));
} else {
local_2 = 0f;
}
let _e336 = local_2;
lip = _e336;
let _e337 = q_1;
let _e339 = t;
let _e341 = t;
param_8 = ((_e337 * vec2<f32>(14f, 10f)) + vec2<f32>((-9f * _e339), (3f * _e341)));
let _e345 = vnoise((&param_8));
n = _e345;
let _e346 = (*uv_2);
param_9 = _e346;
let _e347 = getFromColor((&param_9));
a = _e347;
let _e348 = r_1;
let _e349 = R;
let _e351 = behind;
gap = max(min((_e348 - _e349), -(_e351)), 0f);
let _e355 = gap;
let _e360 = gap;
let _e365 = q_1[1u];
let _e369 = C[1u];
let _e370 = R;
let _e374 = C[1u];
let _e375 = R;
let _e379 = q_1[1u];
shade = ((((0.55f * exp((-(_e355) / 0.1f))) * (1f - smoothstep(0f, 0.25f, _e360))) * smoothstep(0f, 0.6f, _e365)) * (1f - smoothstep((_e369 + (0.2f * _e370)), (_e374 + (1.1f * _e375)), _e379)));
let _e383 = R;
let _e384 = r_1;
let _e388 = shade;
shade = (_e388 + (0.25f * (1f - smoothstep(0f, _e383, _e384))));
let _e390 = shade;
let _e392 = a;
let _e394 = (_e392.xyz * (1f - _e390));
a[0u] = _e394.x;
a[1u] = _e394.y;
a[2u] = _e394.z;
let _e401 = r_1;
let _e402 = R;
fwd = max((_e401 - _e402), 0f);
let _e405 = tipAngle;
let _e407 = tipAngle;
let _e409 = ang;
let _e411 = fwd;
let _e415 = r_1;
let _e416 = R;
zone = ((smoothstep((_e405 - 0.4f), (_e407 + 0.2f), _e409) * (1f - smoothstep(0f, 0.25f, _e411))) * step(0f, (_e415 - _e416)));
let _e420 = d;
let _e421 = t;
sq = ((_e420 - (vec2<f32>(0.5f, -0.25f) * _e421)) * vec2<f32>(0.55f, 1f));
let _e425 = fwd;
thin = exp((-(_e425) / 0.12f));
let _e430 = uniforms.foam;
let _e431 = thin;
let _e433 = sq;
param_10 = _e433;
param_11 = 0.02f;
param_12 = (_e430 * _e431);
param_13 = 1f;
let _e434 = droplets((&param_10), (&param_11), (&param_12), (&param_13));
let _e435 = sq;
let _e440 = uniforms.foam;
let _e441 = thin;
param_14 = ((_e435 * 1.6f) + vec2(3.1f));
param_15 = 0.02f;
param_16 = (_e440 * _e441);
param_17 = 7f;
let _e443 = droplets((&param_14), (&param_15), (&param_16), (&param_17));
spray = (_e434 + (0.6f * _e443));
let _e447 = uniforms.foam;
let _e448 = n;
let _e450 = n;
let _e452 = fwd;
let _e457 = fwd;
let _e461 = r_1;
let _e462 = R;
let _e466 = tipAngle;
let _e467 = tipAngle;
let _e469 = ang;
mist = ((((((_e447 * _e448) * _e450) * exp((-(_e452) / 0.06f))) * (1f - smoothstep(0f, 0.25f, _e457))) * smoothstep(-0.002f, 0.002f, (_e461 - _e462))) * smoothstep(_e466, (_e467 + 0.3f), _e469));
let _e472 = a;
let _e475 = uniforms.foamColor;
let _e479 = uniforms.foamColor[3u];
let _e480 = spray;
let _e481 = zone;
let _e483 = mist;
let _e488 = mix(_e472.xyz, _e475.xyz, vec3((_e479 * clamp(((_e480 * _e481) + _e483), 0f, 1f))));
a[0u] = _e488.x;
a[1u] = _e488.y;
a[2u] = _e488.z;
let _e495 = behind;
let _e498 = lip;
band = max((1f - smoothstep(0.05f, 0.4f, _e495)), _e498);
let _e501 = uniforms.refraction;
let _e502 = band;
let _e504 = band;
bend = ((_e501 * _e502) * _e504);
let _e506 = bend;
let _e507 = dir;
let _e509 = q_1[1u];
let _e512 = q_1[0u];
let _e517 = t;
let _e522 = up;
let _e524 = q_1[0u];
let _e526 = t;
off = (((_e507 * sin((((17f * _e509) + (2f * sin((9f * _e512)))) - (6f * _e517)))) + (_e522 * cos(((13f * _e524) - (5f * _e526))))) * _e506);
let _e533 = (*uv_2);
let _e534 = off;
let _e536 = w;
let _e539 = (nsh.size.x / nsh.size.y);
param_18 = (_e533 + (((_e534 * 2f) * _e536) / vec2<f32>(_e539, 1f)));
let _e543 = mirror((&param_18));
param_19 = _e543;
let _e544 = getToColor((&param_19));
b = _e544;
let _e545 = b;
luma = dot(_e545.xyz, vec3<f32>(0.299f, 0.587f, 0.114f));
let _e549 = uniforms.water;
let _e551 = luma;
let _e556 = q_1[1u];
tinted = ((_e549.xyz * (0.4f + (0.9f * _e551))) * (1f + (0.6f * _e556)));
let _e560 = lip;
let _e562 = k;
let _e566 = tinted;
tinted = (_e566 + (vec3<f32>(0.5f, 1f, 0.9f) * ((0.18f * _e560) * (1f - _e562))));
let _e568 = lip;
let _e570 = r_1;
let _e571 = rIn;
let _e577 = tinted;
tinted = (_e577 * (1f - ((0.35f * _e568) * (1f - smoothstep(0f, 0.06f, (_e570 - _e571))))));
let _e579 = curled;
if _e579 {
let _e580 = k;
let _e581 = r_1;
let _e582 = rIn;
local_3 = (_e580 * (1f - smoothstep(0f, 0.015f, (_e581 - _e582))));
} else {
let _e587 = behind;
local_3 = (1f - smoothstep(0f, 0.015f, _e587));
}
let _e590 = local_3;
let _e593 = tinted;
tinted = (_e593 + (vec3<f32>(0.7f, 0.95f, 1f) * (0.35f * _e590)));
let _e595 = b;
let _e597 = tinted;
let _e600 = uniforms.water[3u];
let _e601 = band;
let _e604 = mix(_e595.xyz, _e597, vec3((_e600 * _e601)));
b[0u] = _e604.x;
b[1u] = _e604.y;
b[2u] = _e604.z;
let _e611 = curled;
if _e611 {
let _e612 = n;
let _e615 = R;
let _e616 = r_1;
let _e621 = tipAngle;
let _e622 = tipAngle;
let _e624 = ang;
let _e627 = ang;
local_4 = (((1f - smoothstep(0.01f, (0.02f + (0.12f * _e612)), abs((_e615 - _e616)))) * smoothstep(_e621, (_e622 + 0.4f), _e624)) * (1f - smoothstep(1.7707963f, 2.3707964f, _e627)));
} else {
local_4 = 0f;
}
let _e631 = local_4;
crest = _e631;
let _e632 = n;
let _e636 = q_1[1u];
let _e639 = behind;
let _e644 = n;
churn = (((1f - smoothstep(0f, (0.15f + (0.1f * _e632)), _e636)) * (1f - smoothstep(0f, 0.3f, abs(_e639)))) * smoothstep(0.3f, 0.7f, _e644));
let _e647 = b;
let _e650 = uniforms.foamColor;
let _e654 = uniforms.foamColor[3u];
let _e656 = uniforms.foam;
let _e658 = crest;
let _e659 = churn;
let _e665 = mix(_e647.xyz, _e650.xyz, vec3((_e654 * clamp(((_e656 * 1.5f) * (_e658 + _e659)), 0f, 1f))));
b[0u] = _e665.x;
b[1u] = _e665.y;
b[2u] = _e665.z;
let _e672 = a;
let _e675 = a[3u];
let _e676 = (_e672.xyz * _e675);
let _e678 = a[3u];
let _e683 = b;
let _e686 = b[3u];
let _e687 = (_e683.xyz * _e686);
let _e689 = b[3u];
let _e694 = wet;
c_1 = mix(vec4<f32>(_e676.x, _e676.y, _e676.z, _e678), vec4<f32>(_e687.x, _e687.y, _e687.z, _e689), vec4(_e694));
let _e698 = c_1[3u];
if (_e698 > 0f) {
let _e700 = c_1;
let _e703 = c_1[3u];
let _e705 = (_e700.xyz / vec3(_e703));
let _e707 = c_1[3u];
local_5 = vec4<f32>(_e705.x, _e705.y, _e705.z, _e707);
} else {
local_5 = vec4<f32>(0f, 0f, 0f, 0f);
}
let _e712 = local_5;
return _e712;
}
`,
  },
  WhipSpin: {
    author: "gre",
    licence: "MIT",
    params: {
      turns: { kind: "number", value: 1, min: -3, max: 3 },
      blur: { kind: "number", value: 0.5, min: 0, max: 1 },
      chroma: { kind: "number", value: 0.6, min: 0, max: 1 },
      zoom: { kind: "number", value: 0.25, min: 0, max: 1 },
      center: { kind: "vector", value: [0.5, 0.5] },
    },
    source: `// WhipSpin — WGSL, generated from https://github.com/gl-transitions/gl-transitions/blob/master/transitions/WhipSpin.glsl
// Author: gre
// License: MIT
// Description: The camera rolls faster and faster around the center of the frame, streaking the outgoing image in a spin blur, then the incoming one takes over mid-spin and slows to a stop
struct Uniforms {
turns: f32,
blur: f32,
chroma: f32,
zoom: f32,
center: vec2<f32>,
}
fn getToColor(uv: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e37 = (*uv)[0u];
let _e39 = (*uv)[1u];
let _e42 = gl_to(vec2<f32>(_e37, (1f - _e39)));
return _e42;
}
fn getFromColor(uv_1: ptr<function, vec2<f32>>) -> vec4<f32> {
let _e37 = (*uv_1)[0u];
let _e39 = (*uv_1)[1u];
let _e42 = gl_from(vec2<f32>(_e37, (1f - _e39)));
return _e42;
}
fn mirror(v: ptr<function, vec2<f32>>) -> vec2<f32> {
var m: vec2<f32>;
let _e37 = (*v);
let _e38 = vec2(2f);
m = (_e37 - (floor((_e37 / _e38)) * _e38));
let _e43 = m;
let _e44 = m;
let _e47 = m;
return mix(_e43, (vec2(2f) - _e44), step(vec2(1f), _e47));
}
fn rollAngle(t: ptr<function, f32>) -> f32 {
var halfTurn: f32;
var x: f32;
var x_1: f32;
let _e40 = uniforms.turns;
halfTurn = (3.1415927f * _e40);
let _e42 = (*t);
if (_e42 < 0.5f) {
let _e44 = (*t);
x = (2f * _e44);
let _e46 = halfTurn;
let _e47 = x;
let _e49 = x;
let _e51 = x;
return (((_e46 * _e47) * _e49) * _e51);
}
let _e53 = (*t);
x_1 = (2f - (2f * _e53));
let _e56 = halfTurn;
let _e58 = x_1;
let _e60 = x_1;
let _e62 = x_1;
return (((-(_e56) * _e58) * _e60) * _e62);
}
fn hash(p: ptr<function, vec2<f32>>) -> f32 {
var p3_: vec3<f32>;
let _e37 = (*p);
p3_ = fract((_e37.xyx * vec3<f32>(0.1031f, 0.103f, 0.0973f)));
let _e41 = p3_;
let _e42 = p3_;
let _e47 = p3_;
p3_ = (_e47 + vec3(dot(_e41, (_e42.yzx + vec3(33.33f)))));
let _e51 = p3_[0u];
let _e53 = p3_[1u];
let _e56 = p3_[2u];
return fract(((_e51 + _e53) * _e56));
}
fn transition(uv_2: ptr<function, vec2<f32>>) -> vec4<f32> {
var p_1: f32;
var h: f32;
var shutter: f32;
var scale: f32;
var q: vec2<f32>;
var jitter: f32;
var param: vec2<f32>;
var color: vec3<f32>;
var weight: vec3<f32>;
var alpha: f32;
var i: i32;
var s: f32;
var t_1: f32;
var a: f32;
var param_1: f32;
var c: f32;
var sn: f32;
var r: vec2<f32>;
var suv: vec2<f32>;
var param_2: vec2<f32>;
var col: vec4<f32>;
var local: vec4<f32>;
var param_3: vec2<f32>;
var param_4: vec2<f32>;
var w: vec3<f32>;
let _e62 = nsh.progress;
p_1 = _e62;
let _e63 = p_1;
h = (1f - abs(((2f * _e63) - 1f)));
let _e69 = uniforms.blur;
let _e71 = h;
shutter = ((_e69 * 0.1f) * _e71);
let _e74 = uniforms.zoom;
let _e75 = h;
let _e77 = h;
let _e79 = h;
scale = (1f + (((_e74 * _e75) * _e77) * _e79));
let _e82 = (*uv_2);
let _e84 = uniforms.center;
let _e87 = (nsh.size.x / nsh.size.y);
q = ((_e82 - _e84) * vec2<f32>(_e87, 1f));
let _e90 = (*uv_2);
let _e92 = (nsh.size.x / nsh.size.y);
param = ((_e90 * vec2<f32>(_e92, 1f)) * 731f);
let _e96 = hash((&param));
jitter = _e96;
color = vec3<f32>(0f, 0f, 0f);
weight = vec3<f32>(0f, 0f, 0f);
alpha = 0f;
i = 0i;
loop {
let _e97 = i;
if (_e97 < 24i) {
let _e99 = i;
let _e101 = jitter;
s = (((f32(_e99) + _e101) / 24f) - 0.5f);
let _e105 = p_1;
let _e106 = s;
let _e107 = shutter;
t_1 = clamp((_e105 + (_e106 * _e107)), 0f, 1f);
let _e111 = t_1;
param_1 = _e111;
let _e112 = rollAngle((&param_1));
a = _e112;
let _e113 = a;
c = cos(_e113);
let _e115 = a;
sn = sin(_e115);
let _e117 = c;
let _e119 = q[0u];
let _e121 = sn;
let _e123 = q[1u];
let _e126 = sn;
let _e129 = q[0u];
let _e131 = c;
let _e133 = q[1u];
let _e137 = scale;
r = (vec2<f32>(((_e117 * _e119) + (_e121 * _e123)), ((-(_e126) * _e129) + (_e131 * _e133))) / vec2(_e137));
let _e140 = r;
let _e142 = (nsh.size.x / nsh.size.y);
let _e146 = uniforms.center;
param_2 = ((_e140 / vec2<f32>(_e142, 1f)) + _e146);
let _e148 = mirror((&param_2));
suv = _e148;
let _e149 = t_1;
if (_e149 < 0.5f) {
let _e151 = suv;
param_3 = _e151;
let _e152 = getFromColor((&param_3));
local = _e152;
} else {
let _e153 = suv;
param_4 = _e153;
let _e154 = getToColor((&param_4));
local = _e154;
}
let _e155 = local;
col = _e155;
let _e157 = uniforms.chroma;
let _e159 = s;
let _e163 = uniforms.chroma;
let _e165 = s;
w = max(vec3<f32>((1f - ((4f * _e157) * _e159)), 1f, (1f + ((4f * _e163) * _e165))), vec3(0f));
let _e171 = col;
let _e174 = col[3u];
let _e176 = w;
let _e178 = color;
color = (_e178 + ((_e171.xyz * _e174) * _e176));
let _e181 = col[3u];
let _e182 = w;
let _e184 = weight;
weight = (_e184 + (_e182 * _e181));
let _e187 = col[3u];
let _e188 = alpha;
alpha = (_e188 + _e187);
continue;
} else {
break;
}
continuing {
let _e190 = i;
i = (_e190 + 1i);
}
}
let _e192 = color;
let _e193 = weight;
let _e195 = (_e192 / max(_e193, vec3<f32>(0.00001f, 0.00001f, 0.00001f)));
let _e196 = alpha;
return vec4<f32>(_e195.x, _e195.y, _e195.z, (_e196 / 24f));
}
`,
  },
} as const;
