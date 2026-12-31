use std::io::Cursor;
use std::mem::MaybeUninit;
use std::sync::{Arc, OnceLock};

use glam::{Mat4, Vec2, Vec3, Vec4};
use image::{DynamicImage, ImageDecoder, ImageReader, metadata::Orientation};

use crate::env_map::EnvMap;
use crate::error::{Error, Result};
use crate::icc::to_srgb;
use crate::lut::Lut3D;
use crate::surface_maps::{SurfaceMap, SurfaceMaps};
use crate::volume::Volume;

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Camera {
    pub position: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub fov_y_degrees: f32,
    pub ortho_height: Option<f32>,
    pub ortho_width: Option<f32>,
    pub aspect_ratio: Option<f32>,
    pub near: f32,
    pub far: f32,
    pub equirect: bool,
    pub lens_shift: Vec2,
    pub projection_matrix: Option<Mat4>,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: Vec3::new(0.0, 0.0, 5.0),
            target: Vec3::ZERO,
            up: Vec3::Y,
            fov_y_degrees: 45.0,
            ortho_height: None,
            ortho_width: None,
            aspect_ratio: None,
            near: 0.1,
            far: 100.0,
            equirect: false,
            lens_shift: Vec2::ZERO,
            projection_matrix: None,
        }
    }
}

impl Camera {
    pub fn projection(&self, aspect: f32) -> Mat4 {
        if let Some(matrix) = self.projection_matrix {
            return matrix;
        }
        let mut matrix = if let Some(height) = self.ortho_height {
            let half_h = height * 0.5;
            let half_w = self.ortho_width.map_or(half_h * aspect, |width| width * 0.5);
            glam::camera::rh::proj::directx::orthographic(-half_w, half_w, -half_h, half_h, self.near, self.far)
        } else {
            let aspect = self.aspect_ratio.unwrap_or(aspect);
            glam::camera::rh::proj::directx::perspective(self.fov_y_degrees.to_radians(), aspect, self.near, self.far)
        };
        if self.lens_shift != Vec2::ZERO {
            if self.ortho_height.is_some() {
                matrix.w_axis.x += self.lens_shift.x * 2.0;
                matrix.w_axis.y += self.lens_shift.y * 2.0;
            } else {
                matrix.z_axis.x += self.lens_shift.x * 2.0;
                matrix.z_axis.y += self.lens_shift.y * 2.0;
            }
        }
        matrix
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Environment {
    #[default]
    Studio,
    Sunset,
    Night,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Directional,
    Point,
    Spot { cone_degrees: f32 },
    Ambient,
    Hemisphere { ground_color: Vec3 },
    RectArea { width: f32, height: f32 },
}

pub(crate) fn rect_area_basis(light: &Light) -> Result<(Vec3, Vec3, Vec3, f32, f32)> {
    let LightKind::RectArea { width, height } = light.kind else {
        return Err(Error::new("Light: expected rectArea"));
    };
    if !(width.is_finite() && width > 0.0) {
        return Err(Error::new(format!("Light: rectArea width must be a finite number above 0, not {width}")));
    }
    if !(height.is_finite() && height > 0.0) {
        return Err(Error::new(format!("Light: rectArea height must be a finite number above 0, not {height}")));
    }
    if !(light.position.is_finite() && light.target.is_finite()) {
        return Err(Error::new("Light: rectArea position and target must be finite"));
    }
    let delta = light.target - light.position;
    let length_squared = delta.length_squared();
    if !length_squared.is_finite() || length_squared <= 1e-12 {
        return Err(Error::new("Light: rectArea position and target must not coincide"));
    }
    let forward = delta / length_squared.sqrt();
    let ref_up = if forward.cross(Vec3::Y).length_squared() > 1e-12 {
        Vec3::Y
    } else if forward.z.abs() < 0.9 {
        Vec3::Z
    } else {
        Vec3::X
    };
    let right = forward.cross(ref_up).normalize();
    let up = right.cross(forward).normalize();
    Ok((right, up, forward, width * 0.5, height * 0.5))
}

pub(crate) const MAX_LIGHTS: usize = 128;
pub(crate) const MAX_GOBOS: usize = 4;

pub(crate) fn check_lights(lights: &[Light]) -> Result<()> {
    let count = lights.iter().filter(|light| light.kind != LightKind::Ambient).count();
    if count > MAX_LIGHTS {
        return Err(Error::new(format!(
            "Scene3D: a scene takes up to {MAX_LIGHTS} lights besides ambient ones, this one has {count}; remove some or merge them (the light of a Volume3D counts)"
        )));
    }
    for light in lights {
        if !(light.shadow_radius.is_finite() && light.shadow_radius >= 0.0) {
            return Err(Error::new(format!(
                "Light: shadowRadius must be a finite number 0 or above, not {}",
                light.shadow_radius
            )));
        }
        if let Some(bias) = light.shadow_bias
            && !(bias.is_finite() && bias >= 0.0)
        {
            return Err(Error::new(format!("Light: shadowBias must be a finite number 0 or above, not {bias}")));
        }
        if let Some(penumbra) = light.penumbra
            && !(0.0..=1.0).contains(&penumbra)
        {
            return Err(Error::new(format!("Light: penumbra must be a finite number from 0 to 1, not {penumbra}")));
        }
        if let Some(distance) = light.distance
            && !(distance.is_finite() && distance > 0.0)
        {
            return Err(Error::new(format!("Light: distance must be a finite number above 0, not {distance}")));
        }
        if light.shadow_samples > 16 {
            return Err(Error::new(format!("Light: shadowSamples must be 0 to 16, not {}", light.shadow_samples)));
        }
        if !(light.shadow_normal_bias.is_finite() && light.shadow_normal_bias >= 0.0) {
            return Err(Error::new(format!(
                "Light: shadowNormalBias must be a finite number 0 or above, not {}",
                light.shadow_normal_bias
            )));
        }
        if light.shadow_cascades != 1 {
            return Err(Error::new("Light: shadowCascades is not drawn yet; use shadowBounds and shadowMapSize"));
        }
        if matches!(light.kind, LightKind::RectArea { .. }) {
            rect_area_basis(light)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Light {
    pub kind: LightKind,
    pub color: Vec3,
    pub intensity: f32,
    pub position: Vec3,
    pub target: Vec3,
    pub shadow_map_size: Option<u32>,
    pub shadow_softness: f32,
    pub shadow_strength: f32,
    pub shadow_radius: f32,
    pub shadow_bias: Option<f32>,
    pub shadow_normal_bias: f32,
    pub shadow_bounds: Option<f32>,
    pub shadow_samples: u32,
    pub shadow_blur_samples: u32,
    pub shadow_cascades: u32,
    pub penumbra: Option<f32>,
    pub distance: Option<f32>,
    pub cast_shadow: bool,
    pub gobo: Option<u32>,
}

impl Default for Light {
    fn default() -> Self {
        Self {
            kind: LightKind::Directional,
            color: Vec3::ONE,
            intensity: 1.0,
            position: Vec3::new(3.0, 5.0, 4.0),
            target: Vec3::ZERO,
            shadow_map_size: None,
            shadow_softness: 1.0,
            shadow_strength: 1.0,
            shadow_radius: 0.0,
            shadow_bias: None,
            shadow_normal_bias: 0.0,
            shadow_bounds: None,
            shadow_samples: 0,
            shadow_blur_samples: 0,
            shadow_cascades: 1,
            penumbra: None,
            distance: None,
            cast_shadow: true,
            gobo: None,
        }
    }
}

const DEFAULT_PENUMBRA: f32 = 0.2;
const MIN_CONE_EDGE: f32 = 1e-5;

impl Light {
    pub(crate) fn cone_cosines(&self, cone_degrees: f32) -> (f32, f32) {
        let cone = cone_degrees.to_radians();
        let outer = cone.cos();
        let inner = (cone * (1.0 - self.penumbra.unwrap_or(DEFAULT_PENUMBRA))).cos();
        (outer, inner.max(outer + MIN_CONE_EDGE))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Mesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub uvs: Vec<Vec2>,
    pub uvs1: Vec<Vec2>,
    pub colors: Vec<Vec4>,
    pub indices: Vec<u32>,
    pub(crate) laid_on: Vec<Vec3>,
}

impl Mesh {
    pub fn check(&self) -> Result<()> {
        let count = self.positions.len();
        if self.normals.len() != count {
            return Err(Error::new(format!("a mesh has {count} positions and {} normals", self.normals.len())));
        }
        if !self.uvs.is_empty() && self.uvs.len() != count {
            return Err(Error::new(format!("a mesh has {count} positions and {} uvs", self.uvs.len())));
        }
        if !self.uvs1.is_empty() && self.uvs1.len() != count {
            return Err(Error::new(format!("a mesh has {count} positions and {} second uvs", self.uvs1.len())));
        }
        if !self.colors.is_empty() && self.colors.len() != count {
            return Err(Error::new(format!("a mesh has {count} positions and {} colors", self.colors.len())));
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(Error::new("a mesh has an index count that is not a multiple of three"));
        }
        if let Some(index) = self.indices.iter().find(|index| **index as usize >= count) {
            return Err(Error::new(format!("a mesh index {index} is past its {count} vertices")));
        }
        if self.positions.iter().any(|v| !v.is_finite()) {
            return Err(Error::new("a mesh has non-finite positions"));
        }
        if self.normals.iter().any(|v| !v.is_finite()) {
            return Err(Error::new("a mesh has non-finite normals"));
        }
        if self.uvs.iter().any(|v| !v.is_finite()) || self.uvs1.iter().any(|v| !v.is_finite()) {
            return Err(Error::new("a mesh has non-finite uvs"));
        }
        if self.colors.iter().any(|v| !v.is_finite()) {
            return Err(Error::new("a mesh has non-finite colors"));
        }
        Ok(())
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextureWrap {
    #[default]
    Repeat,
    ClampToEdge,
    MirroredRepeat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextureFilter {
    #[default]
    Linear,
    Nearest,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AlphaMode {
    #[default]
    Auto,
    Opaque,
    Mask {
        cutoff: f32,
    },
    Blend,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Blending {
    #[default]
    Normal,
    Additive,
    Multiply,
}

pub const MAX_CLIP_PLANES: usize = 4;
pub const DEFAULT_IOR: f32 = 1.5;
pub(crate) const MIN_IOR: f32 = 1.0;
pub(crate) const MAX_IOR: f32 = 2.5;
pub const MAX_SHADER_BYTES: usize = 32 * 1024;
pub const MAX_SHADER_UNIFORMS: usize = 16;
pub const MAX_SHADER_MAPS: usize = 4;
pub const MAX_POINT_ATTRIBUTES: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OutputColorSpace {
    #[default]
    Srgb,
    DisplayP3,
    Rec2020,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShadowMapType {
    Basic,
    #[default]
    Pcf,
    PcfSoft,
    Vsm,
    Pcss,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StencilFunc {
    #[default]
    Always,
    Never,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StencilOp {
    #[default]
    Keep,
    Zero,
    Replace,
    IncrementClamp,
    DecrementClamp,
    Invert,
    IncrementWrap,
    DecrementWrap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StencilState {
    pub func: StencilFunc,
    pub ref_value: u32,
    pub read_mask: u32,
    pub write_mask: u32,
    pub fail_op: StencilOp,
    pub z_fail_op: StencilOp,
    pub pass_op: StencilOp,
}

impl Default for StencilState {
    fn default() -> Self {
        Self {
            func: StencilFunc::Always,
            ref_value: 0,
            read_mask: 0xff,
            write_mask: 0xff,
            fail_op: StencilOp::Keep,
            z_fail_op: StencilOp::Keep,
            pass_op: StencilOp::Keep,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShaderUniformKind {
    Float,
    Vec2,
    Vec3,
    Vec4,
}

#[derive(Clone, Debug)]
pub struct ShaderMaterial {
    pub wgsl: Arc<str>,
    pub vertex_wgsl: Option<Arc<str>>,
    pub time: f32,
    pub uniforms: [Vec4; MAX_SHADER_UNIFORMS],
    pub uniform_layout: Vec<(String, ShaderUniformKind)>,
    pub maps: Vec<(String, Arc<Texture>)>,
    pub transparent: bool,
    pub surface: bool,
    pub(crate) point_attrs: Option<Arc<[String]>>,
    pub(crate) side_targets: u8,
}

impl PartialEq for ShaderMaterial {
    fn eq(&self, other: &Self) -> bool {
        self.wgsl.as_ref() == other.wgsl.as_ref()
            && self.vertex_wgsl.as_deref() == other.vertex_wgsl.as_deref()
            && self.time.to_bits() == other.time.to_bits()
            && self.transparent == other.transparent
            && self.surface == other.surface
            && self.uniform_layout == other.uniform_layout
            && self.point_attrs == other.point_attrs
            && self.side_targets == other.side_targets
            && self
                .uniforms
                .iter()
                .zip(&other.uniforms)
                .all(|(a, b)| a.to_array().map(f32::to_bits) == b.to_array().map(f32::to_bits))
            && self.maps.len() == other.maps.len()
            && self.maps.iter().zip(&other.maps).all(|((na, ta), (nb, tb))| {
                na == nb
                    && ta.linear == tb.linear
                    && ta.wrap_u == tb.wrap_u
                    && ta.wrap_v == tb.wrap_v
                    && ta.filter == tb.filter
                    && ta.repeat == tb.repeat
                    && ta.offset == tb.offset
                    && ta.rotation.to_bits() == tb.rotation.to_bits()
                    && ta.flip_y == tb.flip_y
                    && ta.anisotropy == tb.anisotropy
                    && ta.mipmaps == tb.mipmaps
                    && (Arc::ptr_eq(ta, tb) || ta.pixel_digest() == tb.pixel_digest())
            })
    }
}

impl ShaderMaterial {
    pub fn new(wgsl: impl Into<Arc<str>>) -> Self {
        Self {
            wgsl: wgsl.into(),
            vertex_wgsl: None,
            time: 0.0,
            uniforms: [Vec4::ZERO; MAX_SHADER_UNIFORMS],
            uniform_layout: Vec::new(),
            maps: Vec::new(),
            transparent: false,
            surface: false,
            point_attrs: None,
            side_targets: 0,
        }
    }

    pub fn surface(wgsl: impl Into<Arc<str>>) -> Self {
        Self { surface: true, ..Self::new(wgsl) }
    }

    pub(crate) fn cpu_error(&self) -> Error {
        let what = if self.surface { "surfaceMaterial" } else { "custom WGSL shader material" };
        Error::new(format!("Material: {what} requires the GPU renderer (--renderer gpu)"))
    }

    pub fn check(&self) -> Result<()> {
        let (entry, signature) = if self.surface {
            ("surface", "fn surface(input: CustomInput, s: Surface) -> Surface")
        } else {
            ("shade_custom", "fn shade_custom(input: CustomInput) -> vec4f")
        };
        let extra = if self.surface { &["Surface"][..] } else { &[][..] };
        self.check_entry(entry, signature, extra, true)
    }

    pub(crate) fn check_point(&self, attr_names: &[&str]) -> Result<()> {
        if self.surface {
            return Err(Error::new("Points3D: surfaceMaterial is not supported on Points3D"));
        }
        if self.vertex_wgsl.is_some() {
            return Err(Error::new("Points3D: vertexWgsl is not supported on Points3D"));
        }
        self.check_entry("shade_point", "fn shade_point(input: PointInput) -> vec4f", &["PointInput"], false)?;
        let _ = attr_names;
        Ok(())
    }

    fn check_entry(&self, entry: &str, signature: &str, extra_reserved: &[&str], allow_vertex: bool) -> Result<()> {
        if self.wgsl.trim().is_empty() {
            return Err(Error::new("material shader wgsl must not be empty"));
        }
        if self.wgsl.len() > MAX_SHADER_BYTES {
            return Err(Error::new(format!(
                "material shader wgsl is {} bytes; limit is {MAX_SHADER_BYTES} bytes",
                self.wgsl.len()
            )));
        }
        if allow_vertex && let Some(vertex_wgsl) = &self.vertex_wgsl {
            if vertex_wgsl.trim().is_empty() {
                return Err(Error::new("material shader vertexWgsl must not be empty"));
            }
            if vertex_wgsl.len() > MAX_SHADER_BYTES {
                return Err(Error::new(format!(
                    "material shader vertexWgsl is {} bytes; limit is {MAX_SHADER_BYTES} bytes",
                    vertex_wgsl.len()
                )));
            }
        }
        if !self.time.is_finite() {
            return Err(Error::new(format!("material shader time must be a finite number, not {}", self.time)));
        }
        for (index, slot) in self.uniforms.iter().enumerate() {
            if !slot.is_finite() {
                return Err(Error::new(format!("material shader uniform[{index}] must be finite numbers")));
            }
        }
        if self.uniform_layout.len() > MAX_SHADER_UNIFORMS {
            return Err(Error::new(format!(
                "material shader accepts at most {MAX_SHADER_UNIFORMS} uniforms, not {}",
                self.uniform_layout.len()
            )));
        }
        for (index, (name, _)) in self.uniform_layout.iter().enumerate() {
            check_shader_ident(name, "uniform")?;
            if self.uniform_layout[..index].iter().any(|(prev, _)| prev == name) {
                return Err(Error::new(format!("material shader duplicate uniform \"{name}\"")));
            }
        }
        if self.maps.len() > MAX_SHADER_MAPS {
            return Err(Error::new(format!(
                "material shader accepts at most {MAX_SHADER_MAPS} maps, not {}",
                self.maps.len()
            )));
        }
        for (index, (name, tex)) in self.maps.iter().enumerate() {
            check_shader_ident(name, "map")?;
            if matches!(name.as_str(), "map" | "content") {
                return Err(Error::new(format!("material shader map name \"{name}\" is reserved")));
            }
            if self.maps[..index].iter().any(|(prev, _)| prev == name) {
                return Err(Error::new(format!("material shader duplicate map \"{name}\"")));
            }
            tex.check(&format!("material shader map \"{name}\""))?;
        }
        let fragment = wgsl_module_names(&self.wgsl)?;
        if !fragment.contains(&(entry.to_owned(), true)) {
            return Err(Error::new(format!("material shader wgsl must define {signature}")));
        }
        let map_fns: Vec<String> =
            self.maps.iter().flat_map(|(name, _)| [format!("sample_{name}"), format!("load_{name}")]).collect();
        let mut reserved = vec!["CustomInput", "normalize_or", "params", "sample_map"];
        reserved.extend_from_slice(extra_reserved);
        for name in &map_fns {
            reserved.push(name.as_str());
        }
        if allow_vertex && let Some(vertex_wgsl) = &self.vertex_wgsl {
            reserved.extend(["VertexInput", "VertexOutput"]);
            check_vertex_no_sampling(vertex_wgsl, &self.maps)?;
            let vertex = wgsl_module_names(vertex_wgsl)?;
            if !vertex.contains(&("displace_vertex".to_owned(), true)) {
                return Err(Error::new(
                    "material shader vertexWgsl must define fn displace_vertex(input: VertexInput) -> VertexOutput",
                ));
            }
            check_wgsl_names(&vertex, "vertexWgsl", &reserved)?;
            if let Some((name, _)) = vertex.iter().find(|(name, _)| fragment.iter().any(|(other, _)| other == name)) {
                return Err(Error::new(format!(
                    "material shader wgsl and vertexWgsl both declare \"{name}\"; they compile as one module, so rename it in one of them"
                )));
            }
        }
        check_wgsl_names(&fragment, "wgsl", &reserved)
    }
}

fn check_vertex_no_sampling(source: &str, maps: &[(String, Arc<Texture>)]) -> Result<()> {
    let clean = strip_wgsl_comments(source);
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut i = 0;
    while i < clean.len() {
        if !is_word(clean[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < clean.len() && is_word(clean[i]) {
            i += 1;
        }
        let word = std::str::from_utf8(&clean[start..i]).unwrap_or("");
        let forbidden = word == "sample_map"
            || maps.iter().any(|(name, _)| {
                word.strip_prefix("sample_") == Some(name.as_str()) || word.strip_prefix("load_") == Some(name.as_str())
            });
        if forbidden {
            return Err(Error::new(format!("material shader vertexWgsl cannot sample textures (found \"{word}\")")));
        }
    }
    Ok(())
}

pub(crate) fn check_shader_ident(name: &str, kind: &str) -> Result<()> {
    let bytes = name.as_bytes();
    let valid_start = |b: u8| b.is_ascii_alphabetic() || b == b'_';
    let valid_cont = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    if bytes.is_empty() || bytes.len() > 64 || !valid_start(bytes[0]) || !bytes[1..].iter().all(|&b| valid_cont(b)) {
        return Err(Error::new(format!("material shader {kind} name \"{name}\" is not a valid WGSL identifier")));
    }
    if name.starts_with("nsh_") || name.starts_with("__") {
        return Err(Error::new(format!("material shader {kind} name \"{name}\" uses a reserved prefix")));
    }
    const RESERVED: &[&str] = &[
        "alias",
        "array",
        "bool",
        "break",
        "case",
        "const",
        "const_assert",
        "continue",
        "continuing",
        "default",
        "diagnostic",
        "discard",
        "else",
        "enable",
        "f16",
        "f32",
        "false",
        "filter",
        "fn",
        "for",
        "from",
        "i32",
        "if",
        "let",
        "loop",
        "mat2x2",
        "mat2x2f",
        "mat2x3",
        "mat2x3f",
        "mat2x4",
        "mat2x4f",
        "mat3x2",
        "mat3x2f",
        "mat3x3",
        "mat3x3f",
        "mat3x4",
        "mat3x4f",
        "mat4x2",
        "mat4x2f",
        "mat4x3",
        "mat4x3f",
        "mat4x4",
        "mat4x4f",
        "meta",
        "override",
        "ptr",
        "ref",
        "requires",
        "return",
        "sampler",
        "self",
        "struct",
        "switch",
        "target",
        "true",
        "type",
        "u32",
        "var",
        "vec2",
        "vec2f",
        "vec2h",
        "vec2i",
        "vec2u",
        "vec3",
        "vec3f",
        "vec3h",
        "vec3i",
        "vec3u",
        "vec4",
        "vec4f",
        "vec4h",
        "vec4i",
        "vec4u",
        "while",
    ];
    if RESERVED.contains(&name) {
        return Err(Error::new(format!("material shader {kind} name \"{name}\" is reserved in WGSL")));
    }
    Ok(())
}

fn strip_wgsl_comments(source: &str) -> Vec<u8> {
    let bytes = source.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut block_depth = 0u32;
    while i < bytes.len() {
        if block_depth > 0 {
            if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                block_depth += 1;
                out.extend_from_slice(b"  ");
                i += 2;
            } else if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                block_depth -= 1;
                out.extend_from_slice(b"  ");
                i += 2;
            } else {
                out.push(if bytes[i] == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
        } else if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                out.push(b' ');
                i += 1;
            }
        } else if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            block_depth = 1;
            out.extend_from_slice(b"  ");
            i += 2;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

fn wgsl_module_names(source: &str) -> Result<Vec<(String, bool)>> {
    let clean = strip_wgsl_comments(source);
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut names = Vec::new();
    let mut declaring: Option<bool> = None;
    let mut braces = 0i32;
    let mut angles = 0i32;
    let mut after_dot = false;
    let mut after_at = false;
    let mut i = 0;
    while i < clean.len() {
        let b = clean[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if !is_word(b) {
            match b {
                b'{' => braces += 1,
                b'}' => braces -= 1,
                b'<' if declaring.is_some() => angles += 1,
                b'>' if declaring.is_some() => angles -= 1,
                _ => {}
            }
            after_dot = b == b'.';
            after_at = b == b'@';
            i += 1;
            continue;
        }
        let start = i;
        while i < clean.len() && is_word(clean[i]) {
            i += 1;
        }
        let word = std::str::from_utf8(&clean[start..i]).unwrap_or("");
        let (member, attribute) = (std::mem::take(&mut after_dot), std::mem::take(&mut after_at));
        if attribute {
            if matches!(word, "group" | "binding" | "vertex" | "fragment" | "compute" | "workgroup_size") {
                return Err(Error::new(format!("material shader must not declare @{word}")));
            }
        } else if member || angles > 0 {
            continue;
        } else if matches!(word, "enable" | "diagnostic" | "requires") {
            return Err(Error::new(format!("material shader must not use directive \"{word}\"")));
        } else if let Some(is_fn) = declaring.take() {
            names.push((word.to_owned(), is_fn));
        } else if braces == 0 {
            declaring = match word {
                "fn" => Some(true),
                "struct" | "alias" | "const" | "override" | "var" => Some(false),
                _ => None,
            };
        }
    }
    Ok(names)
}

fn check_wgsl_names(names: &[(String, bool)], what: &str, reserved: &[&str]) -> Result<()> {
    match names.iter().find(|(name, _)| name.starts_with("nsh_") || reserved.contains(&name.as_str())) {
        Some((name, _)) => Err(Error::new(format!(
            "material shader {what} declares \"{name}\", a name the renderer defines; rename it"
        ))),
        None => Ok(()),
    }
}

#[derive(Debug)]
pub(crate) struct MipLevel {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba8: Arc<[u8]>,
    texels: OnceLock<Box<[Vec4]>>,
}

impl MipLevel {
    fn new(width: u32, height: u32, rgba8: Arc<[u8]>) -> Self {
        Self { width, height, rgba8, texels: OnceLock::new() }
    }

    pub(crate) fn texels(&self, linear: bool) -> &[Vec4] {
        self.texels.get_or_init(
            || {
                if linear { decode_linear_rgba8(&self.rgba8) } else { decode_srgb_rgba8(&self.rgba8) }
            },
        )
    }
}

type Ktx2Mips = Arc<[(u32, u32, Arc<[u8]>)]>;

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    pub has_alpha: bool,
    pub wrap_u: TextureWrap,
    pub wrap_v: TextureWrap,
    pub filter: TextureFilter,
    pub repeat: Vec2,
    pub offset: Vec2,
    pub rotation: f32,
    pub linear: bool,
    pub uv_set: u8,
    pub flip_y: bool,
    pub anisotropy: u16,
    pub mipmaps: Option<bool>,
    pub(crate) raw_rgba8: Option<Arc<[u8]>>,
    unconverted_rgba8: Option<Arc<[u8]>>,
    ktx2_mips: Option<Ktx2Mips>,
    texels: Arc<OnceLock<Box<[Vec4]>>>,
    color_mips: Arc<OnceLock<Arc<[MipLevel]>>>,
    normal_mips: Arc<OnceLock<Arc<[MipLevel]>>>,
    pixel_digest: Arc<OnceLock<[u8; 32]>>,
}

fn encode_rgba8(texels: &[Vec4], linear: bool) -> Arc<[u8]> {
    let encoded: Vec<u8> = texels
        .iter()
        .flat_map(|texel| {
            let encode = |channel: f32| {
                let v = if linear { channel.clamp(0.0, 1.0) } else { linear_to_srgb(channel.clamp(0.0, 1.0)) };
                (v * 255.0).round() as u8
            };
            [encode(texel.x), encode(texel.y), encode(texel.z), (texel.w.clamp(0.0, 1.0) * 255.0).round() as u8]
        })
        .collect();
    Arc::from(encoded)
}

const DIV_255_LUT: [f32; 256] = {
    let mut lut = [0.0f32; 256];
    let mut i = 0;
    while i < 256 {
        lut[i] = (i as f32) / 255.0;
        i += 1;
    }
    lut
};

const NORM_LUT: [f32; 256] = {
    let mut lut = [0.0f32; 256];
    let mut i = 0;
    while i < 256 {
        lut[i] = (i as f32) / 255.0 * 2.0 - 1.0;
        i += 1;
    }
    lut
};

struct LinearToSrgbU8Lut {
    thresholds: [f32; 256],
    bucket_base: [u8; Self::BUCKET_COUNT],
}

impl LinearToSrgbU8Lut {
    // why: 2^-13 is below the 0->1 sRGB rounding threshold (~1.52e-4), and 8 mantissa bits per exponent leave at most one threshold per bucket.
    const BASE_BITS: u32 = 0x3900_0000;
    const ONE_BITS: u32 = 0x3F80_0000;
    const SHIFT: u32 = 15;
    const BUCKET_COUNT: usize = ((Self::ONE_BITS - Self::BASE_BITS) >> Self::SHIFT) as usize + 1;

    fn get() -> &'static Self {
        static LUT: OnceLock<LinearToSrgbU8Lut> = OnceLock::new();
        LUT.get_or_init(Self::build)
    }

    fn build() -> Self {
        let exact = |v: f32| (linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
        let mut thresholds = [f32::NAN; 256];
        for (k, slot) in thresholds.iter_mut().take(255).enumerate() {
            let target = k as u8;
            let mut lo = 0u32;
            let mut hi = Self::ONE_BITS;
            while lo < hi {
                let mid = lo.midpoint(hi);
                if exact(f32::from_bits(mid)) > target {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            *slot = f32::from_bits(lo);
        }
        let mut bucket_base = [0u8; Self::BUCKET_COUNT];
        for (b, slot) in bucket_base.iter_mut().enumerate() {
            let bits = Self::BASE_BITS + ((b as u32) << Self::SHIFT);
            *slot = exact(f32::from_bits(bits));
        }
        Self { thresholds, bucket_base }
    }

    #[inline(always)]
    fn encode(&self, value: f32) -> u8 {
        let v = if value > 0.0 { value } else { 0.0 };
        let clamped = v.to_bits().clamp(Self::BASE_BITS, Self::ONE_BITS);
        let idx = ((clamped - Self::BASE_BITS) >> Self::SHIFT) as usize;
        let base = self.bucket_base[idx];
        base + u8::from(v >= self.thresholds[usize::from(base)])
    }
}

#[inline(always)]
fn write_rgba_uninit(out: &mut [MaybeUninit<u8>; 4], rgba: [u8; 4]) {
    out[0].write(rgba[0]);
    out[1].write(rgba[1]);
    out[2].write(rgba[2]);
    out[3].write(rgba[3]);
}

#[inline(always)]
fn downsample_srgb_quad(
    p0: [u8; 4],
    p1: [u8; 4],
    p2: [u8; 4],
    p3: [u8; 4],
    srgb_lut: &[f32; 256],
    enc: &LinearToSrgbU8Lut,
) -> [u8; 4] {
    let (a0, a1, a2, a3) = (p0[3], p1[3], p2[3], p3[3]);
    if (a0 & a1 & a2 & a3) == 255 {
        if p0 == p1 && p0 == p2 && p0 == p3 {
            return p0;
        }
        let r = (((srgb_lut[usize::from(p0[0])] + srgb_lut[usize::from(p1[0])]) + srgb_lut[usize::from(p2[0])])
            + srgb_lut[usize::from(p3[0])])
            * 0.25;
        let g = (((srgb_lut[usize::from(p0[1])] + srgb_lut[usize::from(p1[1])]) + srgb_lut[usize::from(p2[1])])
            + srgb_lut[usize::from(p3[1])])
            * 0.25;
        let b = (((srgb_lut[usize::from(p0[2])] + srgb_lut[usize::from(p1[2])]) + srgb_lut[usize::from(p2[2])])
            + srgb_lut[usize::from(p3[2])])
            * 0.25;
        return [enc.encode(r), enc.encode(g), enc.encode(b), 255];
    }
    if (a0 | a1 | a2 | a3) == 0 {
        return [0, 0, 0, 0];
    }
    let fa0 = DIV_255_LUT[usize::from(a0)];
    let fa1 = DIV_255_LUT[usize::from(a1)];
    let fa2 = DIV_255_LUT[usize::from(a2)];
    let fa3 = DIV_255_LUT[usize::from(a3)];
    let sum_a = ((fa0 + fa1) + fa2) + fa3;
    let a_out = ((sum_a * 0.25).clamp(0.0, 1.0) * 255.0).round() as u8;
    if sum_a > 1e-6 {
        let sum_r = ((srgb_lut[usize::from(p0[0])] * fa0 + srgb_lut[usize::from(p1[0])] * fa1)
            + srgb_lut[usize::from(p2[0])] * fa2)
            + srgb_lut[usize::from(p3[0])] * fa3;
        let sum_g = ((srgb_lut[usize::from(p0[1])] * fa0 + srgb_lut[usize::from(p1[1])] * fa1)
            + srgb_lut[usize::from(p2[1])] * fa2)
            + srgb_lut[usize::from(p3[1])] * fa3;
        let sum_b = ((srgb_lut[usize::from(p0[2])] * fa0 + srgb_lut[usize::from(p1[2])] * fa1)
            + srgb_lut[usize::from(p2[2])] * fa2)
            + srgb_lut[usize::from(p3[2])] * fa3;
        [enc.encode(sum_r / sum_a), enc.encode(sum_g / sum_a), enc.encode(sum_b / sum_a), a_out]
    } else {
        [0, 0, 0, a_out]
    }
}

#[inline(always)]
fn downsample_linear_quad(p0: [u8; 4], p1: [u8; 4], p2: [u8; 4], p3: [u8; 4]) -> [u8; 4] {
    let (a0, a1, a2, a3) = (p0[3], p1[3], p2[3], p3[3]);
    if (a0 & a1 & a2 & a3) == 255 {
        if p0 == p1 && p0 == p2 && p0 == p3 {
            return p0;
        }
        let r = (((DIV_255_LUT[usize::from(p0[0])] + DIV_255_LUT[usize::from(p1[0])])
            + DIV_255_LUT[usize::from(p2[0])])
            + DIV_255_LUT[usize::from(p3[0])])
            * 0.25;
        let g = (((DIV_255_LUT[usize::from(p0[1])] + DIV_255_LUT[usize::from(p1[1])])
            + DIV_255_LUT[usize::from(p2[1])])
            + DIV_255_LUT[usize::from(p3[1])])
            * 0.25;
        let b = (((DIV_255_LUT[usize::from(p0[2])] + DIV_255_LUT[usize::from(p1[2])])
            + DIV_255_LUT[usize::from(p2[2])])
            + DIV_255_LUT[usize::from(p3[2])])
            * 0.25;
        return [
            (r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (b.clamp(0.0, 1.0) * 255.0).round() as u8,
            255,
        ];
    }
    if (a0 | a1 | a2 | a3) == 0 {
        return [0, 0, 0, 0];
    }
    let fa0 = DIV_255_LUT[usize::from(a0)];
    let fa1 = DIV_255_LUT[usize::from(a1)];
    let fa2 = DIV_255_LUT[usize::from(a2)];
    let fa3 = DIV_255_LUT[usize::from(a3)];
    let sum_a = ((fa0 + fa1) + fa2) + fa3;
    let a_out = ((sum_a * 0.25).clamp(0.0, 1.0) * 255.0).round() as u8;
    if sum_a > 1e-6 {
        let sum_r = ((DIV_255_LUT[usize::from(p0[0])] * fa0 + DIV_255_LUT[usize::from(p1[0])] * fa1)
            + DIV_255_LUT[usize::from(p2[0])] * fa2)
            + DIV_255_LUT[usize::from(p3[0])] * fa3;
        let sum_g = ((DIV_255_LUT[usize::from(p0[1])] * fa0 + DIV_255_LUT[usize::from(p1[1])] * fa1)
            + DIV_255_LUT[usize::from(p2[1])] * fa2)
            + DIV_255_LUT[usize::from(p3[1])] * fa3;
        let sum_b = ((DIV_255_LUT[usize::from(p0[2])] * fa0 + DIV_255_LUT[usize::from(p1[2])] * fa1)
            + DIV_255_LUT[usize::from(p2[2])] * fa2)
            + DIV_255_LUT[usize::from(p3[2])] * fa3;
        [
            ((sum_r / sum_a).clamp(0.0, 1.0) * 255.0).round() as u8,
            ((sum_g / sum_a).clamp(0.0, 1.0) * 255.0).round() as u8,
            ((sum_b / sum_a).clamp(0.0, 1.0) * 255.0).round() as u8,
            a_out,
        ]
    } else {
        [0, 0, 0, a_out]
    }
}

#[inline(always)]
fn downsample_normal_quad(p0: [u8; 4], p1: [u8; 4], p2: [u8; 4], p3: [u8; 4]) -> [u8; 4] {
    let sum_x = ((NORM_LUT[usize::from(p0[0])] + NORM_LUT[usize::from(p1[0])]) + NORM_LUT[usize::from(p2[0])])
        + NORM_LUT[usize::from(p3[0])];
    let sum_y = ((NORM_LUT[usize::from(p0[1])] + NORM_LUT[usize::from(p1[1])]) + NORM_LUT[usize::from(p2[1])])
        + NORM_LUT[usize::from(p3[1])];
    let sum_z = ((NORM_LUT[usize::from(p0[2])] + NORM_LUT[usize::from(p1[2])]) + NORM_LUT[usize::from(p2[2])])
        + NORM_LUT[usize::from(p3[2])];
    let sum_a = ((DIV_255_LUT[usize::from(p0[3])] + DIV_255_LUT[usize::from(p1[3])]) + DIV_255_LUT[usize::from(p2[3])])
        + DIV_255_LUT[usize::from(p3[3])];
    let n = Vec3::new(sum_x, sum_y, sum_z).normalize_or(Vec3::Z);
    [
        ((n.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((n.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((n.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((sum_a * 0.25).clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn downsample_rows(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    dst_pixels: &mut [[MaybeUninit<u8>; 4]],
    mut quad: impl FnMut([u8; 4], [u8; 4], [u8; 4], [u8; 4]) -> [u8; 4],
) {
    if src_w >= 2 && src_h >= 2 {
        let dw = dst_w as usize;
        let dh = dst_h as usize;
        let src_row_bytes = src_w as usize * 4;
        let pair_bytes = dw * 8;
        for (oy, dst_row) in dst_pixels.chunks_exact_mut(dw).take(dh).enumerate() {
            let row0_start = oy * 2 * src_row_bytes;
            let row1_start = (oy * 2 + 1) * src_row_bytes;
            let row0 = src[row0_start..row0_start + pair_bytes].as_chunks::<8>().0;
            let row1 = src[row1_start..row1_start + pair_bytes].as_chunks::<8>().0;
            for (out, (top, bot)) in dst_row.iter_mut().zip(row0.iter().zip(row1)) {
                let p0 = [top[0], top[1], top[2], top[3]];
                let p1 = [top[4], top[5], top[6], top[7]];
                let p2 = [bot[0], bot[1], bot[2], bot[3]];
                let p3 = [bot[4], bot[5], bot[6], bot[7]];
                write_rgba_uninit(out, quad(p0, p1, p2, p3));
            }
        }
    } else {
        let pixel_at = |sx: u32, sy: u32| -> [u8; 4] {
            let i = ((sy * src_w + sx) * 4) as usize;
            [src[i], src[i + 1], src[i + 2], src[i + 3]]
        };
        for oy in 0..dst_h {
            let sy0 = oy * 2;
            let sy1 = (sy0 + 1).min(src_h - 1);
            for ox in 0..dst_w {
                let sx0 = ox * 2;
                let sx1 = (sx0 + 1).min(src_w - 1);
                let out = &mut dst_pixels[(oy * dst_w + ox) as usize];
                write_rgba_uninit(
                    out,
                    quad(pixel_at(sx0, sy0), pixel_at(sx1, sy0), pixel_at(sx0, sy1), pixel_at(sx1, sy1)),
                );
            }
        }
    }
}

fn downsample_mip_rgba8(src: &[u8], src_w: u32, src_h: u32, linear: bool, normal_map: bool) -> (u32, u32, Arc<[u8]>) {
    let dst_w = (src_w / 2).max(1);
    let dst_h = (src_h / 2).max(1);
    let mut dst = Arc::<[u8]>::new_uninit_slice(dst_w as usize * dst_h as usize * 4);
    {
        let uninit = Arc::get_mut(&mut dst).expect("fresh Arc is unique");
        let dst_pixels = uninit.as_chunks_mut::<4>().0;
        if normal_map {
            downsample_rows(src, src_w, src_h, dst_w, dst_h, dst_pixels, downsample_normal_quad);
        } else if linear {
            downsample_rows(src, src_w, src_h, dst_w, dst_h, dst_pixels, downsample_linear_quad);
        } else {
            let srgb_lut = srgb_u8_to_linear_lut();
            let enc = LinearToSrgbU8Lut::get();
            downsample_rows(src, src_w, src_h, dst_w, dst_h, dst_pixels, |p0, p1, p2, p3| {
                downsample_srgb_quad(p0, p1, p2, p3, srgb_lut, enc)
            });
        }
    }
    // SAFETY: downsample_rows writes every element of dst_pixels, covering all dst_w * dst_h * 4 bytes.
    let dst = unsafe { dst.assume_init() };
    (dst_w, dst_h, dst)
}

fn rgba_has_alpha(rgba: &[u8]) -> bool {
    let (chunks, rest) = rgba.as_chunks::<16>();
    for chunk in chunks {
        if (chunk[3] & chunk[7] & chunk[11] & chunk[15]) < 255 {
            return true;
        }
    }
    rest.as_chunks::<4>().0.iter().any(|texel| texel[3] < 255)
}

fn ktx2_mips_from_vec(mips: Vec<(u32, u32, Vec<u8>)>) -> Option<Ktx2Mips> {
    if mips.is_empty() {
        return None;
    }
    Some(Arc::from(mips.into_iter().map(|(w, h, bytes)| (w, h, Arc::from(bytes))).collect::<Vec<_>>()))
}

pub(crate) fn srgb_u8_to_linear_lut() -> &'static [f32; 256] {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| srgb_to_linear(i as f32 / 255.0)))
}

fn decode_srgb_rgba8(rgba: &[u8]) -> Box<[Vec4]> {
    let lut = srgb_u8_to_linear_lut();
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|texel| {
            Vec4::new(
                lut[usize::from(texel[0])],
                lut[usize::from(texel[1])],
                lut[usize::from(texel[2])],
                f32::from(texel[3]) / 255.0,
            )
        })
        .collect()
}

fn decode_linear_rgba8(rgba: &[u8]) -> Box<[Vec4]> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|texel| {
            Vec4::new(
                f32::from(texel[0]) / 255.0,
                f32::from(texel[1]) / 255.0,
                f32::from(texel[2]) / 255.0,
                f32::from(texel[3]) / 255.0,
            )
        })
        .collect()
}

impl Texture {
    pub fn use_mipmaps(&self) -> bool {
        self.mipmaps.unwrap_or(self.filter == TextureFilter::Linear)
    }

    pub fn effective_anisotropy(&self) -> u16 {
        if self.use_mipmaps() && self.filter == TextureFilter::Linear { self.anisotropy.clamp(1, 16) } else { 1 }
    }

    pub fn mips_ready(&self, normal_map: bool) -> bool {
        let cache = if normal_map { &self.normal_mips } else { &self.color_mips };
        cache.get().is_some()
    }

    pub(crate) fn mip_chain(&self, normal_map: bool) -> Arc<[MipLevel]> {
        let level0 = || self.raw_rgba8.as_ref().map_or_else(|| encode_rgba8(self.texels(), self.linear), Arc::clone);
        if !self.use_mipmaps() || (self.width <= 1 && self.height <= 1) {
            return Arc::from([MipLevel::new(self.width, self.height, level0())]);
        }
        let cache = if normal_map { &self.normal_mips } else { &self.color_mips };
        Arc::clone(cache.get_or_init(|| {
            let mut levels = vec![MipLevel::new(self.width, self.height, level0())];
            let (mut w, mut h) = (self.width, self.height);
            if let Some(authored) = &self.ktx2_mips {
                for (mw, mh, bytes) in authored.iter() {
                    let expected_w = (w / 2).max(1);
                    let expected_h = (h / 2).max(1);
                    if *mw != expected_w || *mh != expected_h {
                        break;
                    }
                    levels.push(MipLevel::new(*mw, *mh, Arc::clone(bytes)));
                    w = *mw;
                    h = *mh;
                }
            }
            while w > 1 || h > 1 {
                let (next_w, next_h, next_rgba) = {
                    let prev = levels.last().expect("mip chain starts with level 0");
                    downsample_mip_rgba8(&prev.rgba8, prev.width, prev.height, self.linear, normal_map)
                };
                levels.push(MipLevel::new(next_w, next_h, next_rgba));
                w = next_w;
                h = next_h;
            }
            Arc::from(levels)
        }))
    }

    pub fn texels(&self) -> &[Vec4] {
        self.texels.get_or_init(|| {
            let Some(raw) = &self.raw_rgba8 else {
                return Box::new([]);
            };
            if self.linear { decode_linear_rgba8(raw) } else { decode_srgb_rgba8(raw) }
        })
    }

    pub fn from_srgb_rgba8(width: u32, height: u32, rgba: &[u8]) -> Result<Self> {
        let count = width as usize * height as usize;
        if width == 0 || height == 0 || rgba.len() != count * 4 {
            return Err(Error::new(format!("a texture of {width}x{height} needs {} bytes of RGBA", count * 4)));
        }
        Self::from_srgb_rgba8_owned(width, height, rgba.to_vec())
    }

    pub fn from_srgb_rgba8_owned(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self> {
        let count = width as usize * height as usize;
        if width == 0 || height == 0 || rgba.len() != count * 4 {
            return Err(Error::new(format!("a texture of {width}x{height} needs {} bytes of RGBA", count * 4)));
        }
        Self::from_srgb_rgba8_arc(width, height, Arc::from(rgba))
    }

    pub fn from_srgb_rgba8_arc(width: u32, height: u32, rgba: Arc<[u8]>) -> Result<Self> {
        let count = width as usize * height as usize;
        if width == 0 || height == 0 || rgba.len() != count * 4 {
            return Err(Error::new(format!("a texture of {width}x{height} needs {} bytes of RGBA", count * 4)));
        }
        let has_alpha = rgba_has_alpha(&rgba);
        Ok(Self {
            width,
            height,
            has_alpha,
            wrap_u: TextureWrap::Repeat,
            wrap_v: TextureWrap::Repeat,
            filter: TextureFilter::Linear,
            repeat: Vec2::ONE,
            offset: Vec2::ZERO,
            rotation: 0.0,
            linear: false,
            uv_set: 0,
            flip_y: false,
            anisotropy: 8,
            mipmaps: None,
            raw_rgba8: Some(rgba),
            unconverted_rgba8: None,
            ktx2_mips: None,
            texels: Arc::default(),
            color_mips: Arc::default(),
            normal_mips: Arc::default(),
            pixel_digest: Arc::default(),
        })
    }

    pub fn from_linear_rgba8(width: u32, height: u32, rgba: &[u8]) -> Result<Self> {
        let count = width as usize * height as usize;
        if width == 0 || height == 0 || rgba.len() != count * 4 {
            return Err(Error::new(format!("a texture of {width}x{height} needs {} bytes of RGBA", count * 4)));
        }
        Self::from_linear_rgba8_owned(width, height, rgba.to_vec())
    }

    pub fn from_linear_rgba8_owned(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self> {
        let count = width as usize * height as usize;
        if width == 0 || height == 0 || rgba.len() != count * 4 {
            return Err(Error::new(format!("a texture of {width}x{height} needs {} bytes of RGBA", count * 4)));
        }
        let has_alpha = rgba_has_alpha(&rgba);
        Ok(Self {
            width,
            height,
            has_alpha,
            wrap_u: TextureWrap::Repeat,
            wrap_v: TextureWrap::Repeat,
            filter: TextureFilter::Linear,
            repeat: Vec2::ONE,
            offset: Vec2::ZERO,
            rotation: 0.0,
            linear: true,
            uv_set: 0,
            flip_y: false,
            anisotropy: 8,
            mipmaps: None,
            raw_rgba8: Some(Arc::from(rgba)),
            unconverted_rgba8: None,
            ktx2_mips: None,
            texels: Arc::default(),
            color_mips: Arc::default(),
            normal_mips: Arc::default(),
            pixel_digest: Arc::default(),
        })
    }

    pub fn from_encoded(bytes: &[u8]) -> Result<Self> {
        let Decoded { width, height, rgba, icc, ktx2_mips, .. } = decode_encoded(bytes, "a texture")?;
        let mips = ktx2_mips_from_vec(ktx2_mips);
        let Some(srgb) = icc.and_then(|icc| to_srgb(&rgba, &icc)) else {
            let mut texture = Self::from_srgb_rgba8_owned(width, height, rgba)?;
            texture.ktx2_mips = mips;
            return Ok(texture);
        };
        let mut texture = Self::from_srgb_rgba8_owned(width, height, srgb)?;
        texture.unconverted_rgba8 = Some(Arc::from(rgba));
        texture.ktx2_mips = mips;
        Ok(texture)
    }

    pub fn from_encoded_linear(bytes: &[u8]) -> Result<Self> {
        let Decoded { width, height, rgba, ktx2_mips, .. } = decode_encoded(bytes, "a texture")?;
        let mut texture = Self::from_linear_rgba8_owned(width, height, rgba)?;
        texture.ktx2_mips = ktx2_mips_from_vec(ktx2_mips);
        Ok(texture)
    }

    pub fn as_linear_data(&self) -> Self {
        if self.linear {
            return self.clone();
        }
        if let Some(raw) = self.unconverted_rgba8.as_ref().or(self.raw_rgba8.as_ref()) {
            let has_alpha = raw.as_chunks::<4>().0.iter().any(|texel| texel[3] < 255);
            return Self {
                width: self.width,
                height: self.height,
                has_alpha,
                wrap_u: self.wrap_u,
                wrap_v: self.wrap_v,
                filter: self.filter,
                repeat: self.repeat,
                offset: self.offset,
                rotation: self.rotation,
                linear: true,
                uv_set: self.uv_set,
                flip_y: self.flip_y,
                anisotropy: self.anisotropy,
                mipmaps: self.mipmaps,
                raw_rgba8: Some(Arc::clone(raw)),
                unconverted_rgba8: None,
                ktx2_mips: self.ktx2_mips.clone(),
                texels: Arc::default(),
                color_mips: Arc::default(),
                normal_mips: Arc::default(),
                pixel_digest: Arc::default(),
            };
        }
        let texels: Box<[Vec4]> = self
            .texels()
            .iter()
            .map(|t| {
                Vec4::new(
                    linear_to_srgb(t.x.clamp(0.0, 1.0)),
                    linear_to_srgb(t.y.clamp(0.0, 1.0)),
                    linear_to_srgb(t.z.clamp(0.0, 1.0)),
                    t.w.clamp(0.0, 1.0),
                )
            })
            .collect();
        Self {
            width: self.width,
            height: self.height,
            has_alpha: self.has_alpha,
            wrap_u: self.wrap_u,
            wrap_v: self.wrap_v,
            filter: self.filter,
            repeat: self.repeat,
            offset: self.offset,
            rotation: self.rotation,
            linear: true,
            uv_set: self.uv_set,
            flip_y: self.flip_y,
            anisotropy: self.anisotropy,
            mipmaps: self.mipmaps,
            raw_rgba8: None,
            unconverted_rgba8: None,
            ktx2_mips: self.ktx2_mips.clone(),
            texels: Arc::new(OnceLock::from(texels)),
            color_mips: Arc::default(),
            normal_mips: Arc::default(),
            pixel_digest: Arc::default(),
        }
    }

    pub fn with_sampler(mut self, wrap_u: TextureWrap, wrap_v: TextureWrap, filter: TextureFilter) -> Self {
        self.wrap_u = wrap_u;
        self.wrap_v = wrap_v;
        self.filter = filter;
        self
    }

    pub fn with_repeat(mut self, repeat: Vec2) -> Self {
        self.repeat = repeat;
        if repeat != Vec2::ONE {
            self.wrap_u = TextureWrap::Repeat;
            self.wrap_v = TextureWrap::Repeat;
        }
        self
    }

    pub fn with_offset(mut self, offset: Vec2) -> Self {
        self.offset = offset;
        self
    }

    pub fn with_rotation(mut self, rotation: f32) -> Self {
        self.rotation = rotation;
        self
    }

    pub fn with_mipmaps(mut self, mipmaps: bool) -> Self {
        self.mipmaps = Some(mipmaps);
        self
    }

    pub fn with_anisotropy(mut self, anisotropy: u16) -> Self {
        self.anisotropy = anisotropy;
        self
    }

    pub(crate) fn pixel_digest(&self) -> [u8; 32] {
        *self.pixel_digest.get_or_init(|| {
            let mut hasher = blake3::Hasher::new();
            hasher.update(&[u8::from(self.linear)]);
            for (width, height, bytes) in self.ktx2_mips.iter().flat_map(|mips| mips.iter()) {
                hasher.update(&width.to_le_bytes());
                hasher.update(&height.to_le_bytes());
                hasher.update(bytes);
            }
            if let Some(raw) = &self.raw_rgba8 {
                hasher.update(raw);
                if let Some(unconverted) = &self.unconverted_rgba8 {
                    hasher.update(unconverted);
                }
            } else {
                let mut block = [0; 4096];
                for texels in self.texels().chunks(block.len() / 16) {
                    let values = texels.iter().flat_map(|texel| texel.to_array());
                    for (bytes, value) in block.as_chunks_mut::<4>().0.iter_mut().zip(values) {
                        *bytes = value.to_bits().to_le_bytes();
                    }
                    hasher.update(&block[..texels.len() * 16]);
                }
            }
            *hasher.finalize().as_bytes()
        })
    }

    pub(crate) fn check(&self, what: &str) -> Result<()> {
        if !self.repeat.is_finite() {
            return Err(Error::new(format!("{what} repeat must be finite, got {:?}", self.repeat)));
        }
        if !self.offset.is_finite() {
            return Err(Error::new(format!("{what} offset must be finite, got {:?}", self.offset)));
        }
        if !self.rotation.is_finite() {
            return Err(Error::new(format!("{what} rotation must be finite, got {}", self.rotation)));
        }
        if !(1..=16).contains(&self.anisotropy) {
            return Err(Error::new(format!("{what} anisotropy must be from 1 to 16, got {}", self.anisotropy)));
        }
        Ok(())
    }
}

const KTX2_MAGIC: [u8; 12] = [0xAB, b'K', b'T', b'X', b' ', b'2', b'0', 0xBB, b'\r', b'\n', 0x1A, b'\n'];
const MAX_KTX2_SIDE: u32 = 8192;
const MAX_TEXTURE_TEXELS: u64 = 8192 * 8192;

pub(crate) struct Decoded {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
    pub(crate) icc: Option<Vec<u8>>,
    pub(crate) orientation: Orientation,
    pub(crate) ktx2_mips: Vec<(u32, u32, Vec<u8>)>,
}

fn check_texture_size(width: u32, height: u32, what: &str) -> Result<()> {
    if u64::from(width) * u64::from(height) > MAX_TEXTURE_TEXELS {
        return Err(Error::new(format!(
            "{what} of {width}x{height} pixels is over the limit of {MAX_TEXTURE_TEXELS} pixels (8192x8192)"
        )));
    }
    Ok(())
}

pub(crate) fn decode_encoded(bytes: &[u8], what: &str) -> Result<Decoded> {
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return decode_webp(bytes, what);
    }
    if bytes.starts_with(&KTX2_MAGIC) {
        return decode_ktx2(bytes, what);
    }
    let unreadable = |error| Error::new(format!("{what} is not a readable PNG, JPEG, WebP or KTX2: {error}"));
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(image::ImageError::IoError)
        .and_then(ImageReader::into_decoder)
        .map_err(unreadable)?;
    let (width, height) = decoder.dimensions();
    check_texture_size(width, height, what)?;
    let icc = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let rgba = DynamicImage::from_decoder(decoder).map_err(unreadable)?.into_rgba8();
    Ok(Decoded {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
        icc,
        orientation,
        ktx2_mips: Vec::new(),
    })
}

fn decode_webp(bytes: &[u8], what: &str) -> Result<Decoded> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes))
        .map_err(|error| Error::new(format!("{what} is not a readable WebP: {error}")))?;
    let (width, height) = decoder.dimensions();
    check_texture_size(width, height, what)?;
    let size = decoder
        .output_buffer_size()
        .ok_or_else(|| Error::new(format!("{what} is a WebP that exceeds address space")))?;
    let mut buffer = vec![0u8; size];
    decoder
        .read_image(&mut buffer)
        .map_err(|error| Error::new(format!("{what} is a WebP that could not decode: {error}")))?;
    let rgba: Vec<u8> = if decoder.has_alpha() {
        buffer
    } else {
        buffer.as_chunks::<3>().0.iter().flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255]).collect()
    };
    let icc = decoder.icc_profile().ok().flatten();
    let exif = decoder.exif_metadata().ok().flatten();
    let orientation = exif.and_then(|exif| Orientation::from_exif_chunk(&exif)).unwrap_or(Orientation::NoTransforms);
    Ok(Decoded { width, height, rgba, icc, orientation, ktx2_mips: Vec::new() })
}

fn decode_ktx2(bytes: &[u8], what: &str) -> Result<Decoded> {
    use basisu::{DecodeFlags, SourceFormat, TargetFormat, Transcoder};
    let unreadable =
        |error: basisu::Error| Error::new(format!("{what} is not a readable Basis Universal KTX2: {error:?}"));
    let texture = Transcoder::new(bytes).map_err(unreadable)?;
    if !matches!(texture.source_format(), SourceFormat::Etc1s | SourceFormat::UastcLdr) {
        return Err(Error::new(format!("{what} is a KTX2 that is neither ETC1S nor UASTC")));
    }
    let (width, height) = texture.base_dimensions();
    if width == 0 || height == 0 || width > MAX_KTX2_SIDE || height > MAX_KTX2_SIDE {
        return Err(Error::new(format!("{what} is a KTX2 of {width}x{height} pixels, past the {MAX_KTX2_SIDE} limit")));
    }
    let rgba = texture.transcode(0, TargetFormat::Rgba32, DecodeFlags::NONE).map_err(unreadable)?;
    let mut ktx2_mips = Vec::new();
    let (mut prev_w, mut prev_h) = (width, height);
    for level in 1..texture.level_count() {
        let expected_w = (prev_w / 2).max(1);
        let expected_h = (prev_h / 2).max(1);
        let Ok(info) = texture.image_level_info(level) else {
            break;
        };
        if info.width != expected_w || info.height != expected_h {
            break;
        }
        let Ok(bytes) = texture.transcode(level, TargetFormat::Rgba32, DecodeFlags::NONE) else {
            break;
        };
        if bytes.len() != (info.width as usize) * (info.height as usize) * 4 {
            break;
        }
        ktx2_mips.push((info.width, info.height, bytes));
        prev_w = info.width;
        prev_h = info.height;
    }
    Ok(Decoded { width, height, rgba, icc: None, orientation: Orientation::NoTransforms, ktx2_mips })
}

#[derive(Clone, Debug)]
pub(crate) struct MaterialExtras {
    pub(crate) clip_planes: Vec<Vec4>,
    pub(crate) depth_write: Option<bool>,
    pub(crate) polygon_offset: bool,
    pub(crate) polygon_offset_factor: f32,
    pub(crate) polygon_offset_units: f32,
    pub(crate) color_write: bool,
    pub(crate) dithering: bool,
    pub(crate) alpha_map: Option<Arc<Texture>>,
    pub(crate) light_map: Option<Arc<Texture>>,
    pub(crate) light_map_intensity: f32,
    pub(crate) gradient_map: Option<Arc<Texture>>,
    pub(crate) render_order: i32,
    pub(crate) stencil: Option<StencilState>,
    pub(crate) data: Option<Box<crate::data::DataShade>>,
    pub(crate) light_mask: u128,
    pub(crate) soft: f32,
}

impl MaterialExtras {
    fn is_default(&self) -> bool {
        self.clip_planes.is_empty()
            && self.depth_write.is_none()
            && !self.polygon_offset
            && self.polygon_offset_factor == 0.0
            && self.polygon_offset_units == 0.0
            && self.color_write
            && !self.dithering
            && self.alpha_map.is_none()
            && self.light_map.is_none()
            && self.light_map_intensity == 1.0
            && self.gradient_map.is_none()
            && self.render_order == 0
            && self.stencil.is_none()
            && self.data.is_none()
            && self.light_mask == u128::MAX
            && self.soft == 0.0
    }
}

impl Default for MaterialExtras {
    fn default() -> Self {
        Self {
            clip_planes: Vec::new(),
            depth_write: None,
            polygon_offset: false,
            polygon_offset_factor: 0.0,
            polygon_offset_units: 0.0,
            color_write: true,
            dithering: false,
            alpha_map: None,
            light_map: None,
            light_map_intensity: 1.0,
            gradient_map: None,
            render_order: 0,
            stencil: None,
            data: None,
            light_mask: u128::MAX,
            soft: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Material {
    pub color: Vec4,
    pub metalness: f32,
    pub roughness: f32,
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    pub sheen: f32,
    pub sheen_color: Vec3,
    pub sheen_roughness: f32,
    pub toon_steps: u32,
    pub anisotropy: f32,
    pub anisotropy_rotation: f32,
    pub iridescence: f32,
    pub iridescence_ior: f32,
    pub iridescence_thickness: f32,
    pub iridescence_thickness_min: f32,
    pub specular: f32,
    pub specular_color: Vec3,
    pub dispersion: f32,
    pub clearcoat_normal_scale: f32,
    pub smooth_clearcoat: bool,
    pub uv_anisotropy: bool,
    pub surface_maps: Option<Arc<SurfaceMaps>>,
    pub emissive: Vec3,
    pub emissive_from_color: f32,
    pub wireframe: bool,
    pub flat_shading: bool,
    pub double_sided: bool,
    pub unlit: bool,
    pub blending: Blending,
    pub alpha_mode: AlphaMode,
    pub texture: Option<Arc<Texture>>,
    pub triplanar: Option<f32>,
    pub matcap: Option<Arc<Texture>>,
    pub subsurface: f32,
    pub subsurface_color: Vec3,
    pub emissive_map: Option<Arc<Texture>>,
    pub normal_map: Option<Arc<Texture>>,
    pub normal_scale: f32,
    pub roughness_map: Option<Arc<Texture>>,
    pub metalness_from_roughness: bool,
    pub ao_map: Option<Arc<Texture>>,
    pub ao_strength: f32,
    pub shadow_catcher: Option<f32>,
    pub cast_shadow: bool,
    pub receive_shadow: bool,
    pub clip_plane: Option<Vec4>,
    pub(crate) extras: Option<Box<MaterialExtras>>,
    pub(crate) point_disc: bool,
    pub(crate) depth_test: bool,
    pub transmission: f32,
    pub ior: f32,
    pub thickness: f32,
    pub attenuation_color: Vec3,
    pub attenuation_distance: f32,
    pub shader: Option<Box<ShaderMaterial>>,
    pub(crate) fur: bool,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            color: Vec4::ONE,
            metalness: 0.0,
            roughness: 0.5,
            clearcoat: 0.0,
            clearcoat_roughness: 0.08,
            sheen: 0.0,
            sheen_color: Vec3::ONE,
            sheen_roughness: 0.5,
            toon_steps: 0,
            anisotropy: 0.0,
            anisotropy_rotation: 0.0,
            iridescence: 0.0,
            iridescence_ior: 1.3,
            iridescence_thickness: 380.0,
            iridescence_thickness_min: 100.0,
            specular: 1.0,
            specular_color: Vec3::ONE,
            dispersion: 0.0,
            clearcoat_normal_scale: 1.0,
            smooth_clearcoat: false,
            uv_anisotropy: false,
            surface_maps: None,
            emissive: Vec3::ZERO,
            emissive_from_color: 0.0,
            wireframe: false,
            flat_shading: false,
            double_sided: false,
            unlit: false,
            blending: Blending::Normal,
            alpha_mode: AlphaMode::Auto,
            texture: None,
            triplanar: None,
            matcap: None,
            subsurface: 0.0,
            subsurface_color: Vec3::ONE,
            emissive_map: None,
            normal_map: None,
            normal_scale: 1.0,
            roughness_map: None,
            metalness_from_roughness: false,
            ao_map: None,
            ao_strength: 1.0,
            shadow_catcher: None,
            cast_shadow: true,
            receive_shadow: true,
            clip_plane: None,
            extras: None,
            point_disc: false,
            depth_test: true,
            transmission: 0.0,
            ior: DEFAULT_IOR,
            thickness: 0.0,
            attenuation_color: Vec3::ONE,
            attenuation_distance: f32::INFINITY,
            shader: None,
            fur: false,
        }
    }
}

impl Material {
    pub fn is_transparent(&self) -> bool {
        if self.shadow_catcher.is_some()
            || matches!(self.blending, Blending::Additive | Blending::Multiply)
            || self.point_disc
            || self.transmission > 0.0
            || self.soft() > 0.0
            || self.shader.as_ref().is_some_and(|shader| shader.transparent)
        {
            return true;
        }
        match self.alpha_mode {
            AlphaMode::Opaque | AlphaMode::Mask { .. } => false,
            AlphaMode::Blend => true,
            AlphaMode::Auto => {
                self.color.w < 1.0
                    || self.texture.as_ref().is_some_and(|texture| texture.has_alpha)
                    || self.alpha_map().is_some()
            }
        }
    }

    pub(crate) fn f0(&self) -> f32 {
        // why: the formula rounds away from 0.04 at the default ior
        if self.ior == DEFAULT_IOR { 0.04 } else { ((self.ior - 1.0) / (self.ior + 1.0)).powi(2) }
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn displaces(&self) -> bool {
        self.shader.as_ref().is_some_and(|shader| shader.vertex_wgsl.is_some())
    }

    pub(crate) fn extras_mut(&mut self) -> &mut MaterialExtras {
        self.extras.get_or_insert_with(Default::default)
    }

    fn compact_extras(&mut self) {
        if self.extras.as_deref().is_some_and(MaterialExtras::is_default) {
            self.extras = None;
        }
    }

    pub fn clip_planes(&self) -> &[Vec4] {
        self.extras.as_deref().map_or(&[], |e| &e.clip_planes)
    }

    pub fn set_clip_planes(&mut self, planes: Vec<Vec4>) {
        if planes.is_empty() && self.extras.is_none() {
            return;
        }
        self.extras_mut().clip_planes = planes;
        self.compact_extras();
    }

    pub(crate) fn every_clip_plane(&self) -> impl Iterator<Item = Vec4> + '_ {
        self.clip_plane.into_iter().chain(self.clip_planes().iter().copied())
    }

    pub fn light_mask(&self) -> u128 {
        self.extras.as_deref().map_or(u128::MAX, |e| e.light_mask)
    }

    pub fn set_light_mask(&mut self, light_mask: u128) {
        if light_mask == u128::MAX && self.extras.is_none() {
            return;
        }
        self.extras_mut().light_mask = light_mask;
        self.compact_extras();
    }

    pub fn soft(&self) -> f32 {
        self.extras.as_deref().map_or(0.0, |e| e.soft)
    }

    pub fn set_soft(&mut self, soft: f32) {
        if soft == 0.0 && self.extras.is_none() {
            return;
        }
        self.extras_mut().soft = soft;
        self.compact_extras();
    }

    pub fn depth_write(&self) -> Option<bool> {
        self.extras.as_deref().and_then(|e| e.depth_write)
    }

    pub fn set_depth_write(&mut self, depth_write: Option<bool>) {
        if depth_write.is_none() && self.extras.is_none() {
            return;
        }
        self.extras_mut().depth_write = depth_write;
        self.compact_extras();
    }

    pub fn polygon_offset(&self) -> bool {
        self.extras.as_deref().is_some_and(|e| e.polygon_offset)
    }

    pub fn set_polygon_offset(&mut self, polygon_offset: bool) {
        if !polygon_offset && self.extras.is_none() {
            return;
        }
        self.extras_mut().polygon_offset = polygon_offset;
        self.compact_extras();
    }

    pub fn polygon_offset_factor(&self) -> f32 {
        self.extras.as_deref().map_or(0.0, |e| e.polygon_offset_factor)
    }

    pub fn set_polygon_offset_factor(&mut self, factor: f32) {
        if factor == 0.0 && self.extras.is_none() {
            return;
        }
        self.extras_mut().polygon_offset_factor = factor;
        self.compact_extras();
    }

    pub fn polygon_offset_units(&self) -> f32 {
        self.extras.as_deref().map_or(0.0, |e| e.polygon_offset_units)
    }

    pub fn set_polygon_offset_units(&mut self, units: f32) {
        if units == 0.0 && self.extras.is_none() {
            return;
        }
        self.extras_mut().polygon_offset_units = units;
        self.compact_extras();
    }

    pub fn color_write(&self) -> bool {
        self.extras.as_deref().is_none_or(|e| e.color_write)
    }

    pub fn set_color_write(&mut self, color_write: bool) {
        if color_write && self.extras.is_none() {
            return;
        }
        self.extras_mut().color_write = color_write;
        self.compact_extras();
    }

    pub fn dithering(&self) -> bool {
        self.extras.as_deref().is_some_and(|e| e.dithering)
    }

    pub fn set_dithering(&mut self, dithering: bool) {
        if !dithering && self.extras.is_none() {
            return;
        }
        self.extras_mut().dithering = dithering;
        self.compact_extras();
    }

    pub fn alpha_map(&self) -> Option<&Arc<Texture>> {
        self.extras.as_deref().and_then(|e| e.alpha_map.as_ref())
    }

    pub fn set_alpha_map(&mut self, map: Option<Arc<Texture>>) {
        if map.is_none() && self.extras.is_none() {
            return;
        }
        self.extras_mut().alpha_map = map;
        self.compact_extras();
    }

    pub fn light_map(&self) -> Option<&Arc<Texture>> {
        self.extras.as_deref().and_then(|e| e.light_map.as_ref())
    }

    pub fn set_light_map(&mut self, map: Option<Arc<Texture>>) {
        if map.is_none() && self.extras.is_none() {
            return;
        }
        self.extras_mut().light_map = map;
        self.compact_extras();
    }

    pub fn light_map_intensity(&self) -> f32 {
        self.extras.as_deref().map_or(1.0, |e| e.light_map_intensity)
    }

    pub fn set_light_map_intensity(&mut self, intensity: f32) {
        if intensity == 1.0 && self.extras.is_none() {
            return;
        }
        self.extras_mut().light_map_intensity = intensity;
        self.compact_extras();
    }

    pub fn gradient_map(&self) -> Option<&Arc<Texture>> {
        self.extras.as_deref().and_then(|e| e.gradient_map.as_ref())
    }

    pub fn set_gradient_map(&mut self, map: Option<Arc<Texture>>) {
        if map.is_none() && self.extras.is_none() {
            return;
        }
        self.extras_mut().gradient_map = map;
        self.compact_extras();
    }

    pub fn render_order(&self) -> i32 {
        self.extras.as_deref().map_or(0, |e| e.render_order)
    }

    pub fn set_render_order(&mut self, order: i32) {
        if order == 0 && self.extras.is_none() {
            return;
        }
        self.extras_mut().render_order = order;
        self.compact_extras();
    }

    pub fn stencil(&self) -> Option<StencilState> {
        self.extras.as_deref().and_then(|e| e.stencil)
    }

    pub fn set_stencil(&mut self, stencil: Option<StencilState>) {
        if stencil.is_none() && self.extras.is_none() {
            return;
        }
        self.extras_mut().stencil = stencil;
        self.compact_extras();
    }

    pub(crate) fn data(&self) -> Option<&crate::data::DataShade> {
        self.extras.as_deref().and_then(|e| e.data.as_deref())
    }

    pub(crate) fn set_data(&mut self, data: Option<Box<crate::data::DataShade>>) {
        if data.is_none() && self.extras.is_none() {
            return;
        }
        self.extras_mut().data = data;
        self.compact_extras();
    }

    pub fn has_extra_maps(&self) -> bool {
        self.matcap.is_some()
            || self.emissive_map.is_some()
            || self.normal_map.is_some()
            || self.roughness_map.is_some()
            || self.ao_map.is_some()
            || self.alpha_map().is_some()
            || self.light_map().is_some()
            || self.gradient_map().is_some()
            || self.surface_maps.is_some()
    }

    pub fn surface_map(&self, map: SurfaceMap) -> Option<&Arc<Texture>> {
        self.surface_maps.as_ref()?.get(map)
    }

    pub fn set_surface_map(&mut self, map: SurfaceMap, texture: Option<Arc<Texture>>) {
        let mut maps = self.surface_maps.as_deref().cloned().unwrap_or_default();
        maps.set(map, texture);
        self.surface_maps = (!maps.is_empty()).then(|| Arc::new(maps));
    }

    pub fn check(&self) -> Result<()> {
        if !self.sheen.is_finite() || !(0.0..=1.0).contains(&self.sheen) {
            return Err(Error::new(format!("material sheen must be from 0 to 1, not {}", self.sheen)));
        }
        if !self.sheen_color.is_finite() || self.sheen_color.min_element() < 0.0 {
            return Err(Error::new("material sheenColor must be finite and non-negative"));
        }
        if !self.sheen_roughness.is_finite() || !(0.0..=1.0).contains(&self.sheen_roughness) {
            return Err(Error::new(format!(
                "material sheenRoughness must be from 0 to 1, not {}",
                self.sheen_roughness
            )));
        }
        if self.toon_steps == 1 || self.toon_steps > 16 {
            return Err(Error::new(format!("material toonSteps must be 0 or from 2 to 16, not {}", self.toon_steps)));
        }
        if !self.anisotropy.is_finite() || !(0.0..=1.0).contains(&self.anisotropy) {
            return Err(Error::new(format!("material anisotropy must be from 0 to 1, not {}", self.anisotropy)));
        }
        if !self.anisotropy_rotation.is_finite() {
            return Err(Error::new(format!(
                "material anisotropyRotation must be a finite number, not {}",
                self.anisotropy_rotation
            )));
        }
        if !self.iridescence.is_finite() || !(0.0..=1.0).contains(&self.iridescence) {
            return Err(Error::new(format!("material iridescence must be from 0 to 1, not {}", self.iridescence)));
        }
        if !self.iridescence_ior.is_finite() || !(1.0..=2.5).contains(&self.iridescence_ior) {
            return Err(Error::new(format!(
                "material iridescenceIor must be from 1 to 2.5, not {}",
                self.iridescence_ior
            )));
        }
        if !self.iridescence_thickness.is_finite() || !(0.0..=1200.0).contains(&self.iridescence_thickness) {
            return Err(Error::new(format!(
                "material iridescenceThickness must be from 0 to 1200, not {}",
                self.iridescence_thickness
            )));
        }
        if !(0.0..=1200.0).contains(&self.iridescence_thickness_min) {
            return Err(Error::new(format!(
                "material iridescenceThicknessMin must be from 0 to 1200, not {}",
                self.iridescence_thickness_min
            )));
        }
        if !(0.0..=1.0).contains(&self.specular) {
            return Err(Error::new(format!("material specular must be from 0 to 1, not {}", self.specular)));
        }
        if !self.specular_color.is_finite() || self.specular_color.min_element() < 0.0 {
            return Err(Error::new("material specularColor must be finite and non-negative"));
        }
        if !(self.dispersion.is_finite() && self.dispersion >= 0.0) {
            return Err(Error::new(format!(
                "material dispersion must be a finite number 0 or above, not {}",
                self.dispersion
            )));
        }
        if !(self.emissive_from_color.is_finite() && self.emissive_from_color >= 0.0) {
            return Err(Error::new(format!(
                "material emissiveFromColor must be a finite number 0 or above, not {}",
                self.emissive_from_color
            )));
        }
        if !self.clearcoat_normal_scale.is_finite() {
            return Err(Error::new(format!(
                "material clearcoat normal scale must be finite, not {}",
                self.clearcoat_normal_scale
            )));
        }
        if let Some(maps) = &self.surface_maps {
            maps.check()?;
        }
        for (slot, texture) in [
            ("material map", self.texture.as_deref()),
            ("material matcap", self.matcap.as_deref()),
            ("material emissiveMap", self.emissive_map.as_deref()),
            ("material normalMap", self.normal_map.as_deref()),
            ("material roughnessMap", self.roughness_map.as_deref()),
            ("material aoMap", self.ao_map.as_deref()),
            ("material alphaMap", self.alpha_map().map(Arc::as_ref)),
            ("material lightMap", self.light_map().map(Arc::as_ref)),
            ("material gradientMap", self.gradient_map().map(Arc::as_ref)),
        ] {
            if let Some(tex) = texture {
                tex.check(slot)?;
            }
        }
        if !self.polygon_offset_factor().is_finite() {
            return Err(Error::new(format!(
                "material polygonOffsetFactor must be finite, not {}",
                self.polygon_offset_factor()
            )));
        }
        if !self.polygon_offset_units().is_finite() {
            return Err(Error::new(format!(
                "material polygonOffsetUnits must be finite, not {}",
                self.polygon_offset_units()
            )));
        }
        if !(self.light_map_intensity().is_finite() && self.light_map_intensity() >= 0.0) {
            return Err(Error::new(format!(
                "material lightMapIntensity must be a finite number 0 or above, not {}",
                self.light_map_intensity()
            )));
        }
        let soft = self.soft();
        if !(soft.is_finite() && soft >= 0.0) {
            return Err(Error::new(format!("material soft must be a finite number 0 or above, not {soft}")));
        }
        if soft > 0.0 {
            for (name, present) in [
                ("transmission", self.transmission > 0.0),
                ("shadowCatcher", self.shadow_catcher.is_some()),
                ("a shader", self.shader.is_some()),
            ] {
                if present {
                    return Err(Error::new(format!("Material: soft cannot be combined with {name}")));
                }
            }
        }
        if self.clip_planes().len() > MAX_CLIP_PLANES {
            return Err(Error::new(format!(
                "material accepts at most {MAX_CLIP_PLANES} clipPlanes, not {}",
                self.clip_planes().len()
            )));
        }
        for &plane in self.clip_planes() {
            check_clip_plane(plane)?;
        }
        if self.texture.as_ref().is_some_and(|texture| texture.uv_set != 0) {
            return Err(Error::new("material map must read UV set 0"));
        }
        if !self.normal_scale.is_finite() {
            return Err(Error::new(format!("material normal scale must be finite, not {}", self.normal_scale)));
        }
        if !(0.0..=1.0).contains(&self.ao_strength) {
            return Err(Error::new(format!("material ao strength must be from 0 to 1, not {}", self.ao_strength)));
        }
        if !(self.ior.is_finite() && self.ior >= 0.0) {
            return Err(Error::new(format!("a material's ior must be a finite number 0 or above, not {}", self.ior)));
        }
        if self.transmission != 0.0 {
            let field = |name: &str, value: f32, range: &str, valid: bool| {
                valid
                    .then_some(())
                    .ok_or_else(|| Error::new(format!("a material's {name} must be {range}, not {value}")))
            };
            field("transmission", self.transmission, "from 0 to 1", (0.0..=1.0).contains(&self.transmission))?;
            field("ior", self.ior, "from 1 to 2.5", (MIN_IOR..=MAX_IOR).contains(&self.ior))?;
            field("thickness", self.thickness, "0 or more", self.thickness.is_finite() && self.thickness >= 0.0)?;
            field(
                "attenuationDistance",
                self.attenuation_distance,
                "above 0 or infinity",
                self.attenuation_distance == f32::INFINITY
                    || (self.attenuation_distance.is_finite() && self.attenuation_distance > 0.0),
            )?;
            if !self.attenuation_color.is_finite() {
                return Err(Error::new("a material's attenuationColor must be finite"));
            }
        }
        if !(0.0..=1.0).contains(&self.subsurface) {
            return Err(Error::new(format!("material subsurface must be from 0 to 1, not {}", self.subsurface)));
        }
        if !self.subsurface_color.is_finite() || self.subsurface_color.min_element() < 0.0 {
            return Err(Error::new("material subsurfaceColor must be finite and non-negative"));
        }
        if self.subsurface > 0.0 && !(self.thickness.is_finite() && self.thickness >= 0.0) {
            return Err(Error::new(format!("a material's thickness must be 0 or more, not {}", self.thickness)));
        }
        if self.matcap.is_some() {
            for (name, present) in [
                ("subsurface", self.subsurface > 0.0),
                ("shader", self.shader.is_some()),
                ("transmission", self.transmission > 0.0),
                ("shadowCatcher", self.shadow_catcher.is_some()),
            ] {
                if present {
                    return Err(Error::new(format!("Material: matcap cannot be combined with {name}")));
                }
            }
        }
        if let Some(shader) = &self.shader {
            if shader.surface {
                for (name, present) in [
                    ("vertexWgsl", shader.vertex_wgsl.is_some()),
                    ("unlit", self.unlit),
                    ("wireframe", self.wireframe),
                    ("transmission", self.transmission > 0.0),
                    ("shadowCatcher", self.shadow_catcher.is_some()),
                ] {
                    if present {
                        return Err(Error::new(format!("Material: surfaceMaterial cannot be combined with {name}")));
                    }
                }
            }
            shader.check()?;
        }
        Ok(())
    }
}

pub fn check_transform(matrix: &Mat4) -> Result<()> {
    if !matrix.is_finite() {
        return Err(Error::new("an object has a non-finite transform"));
    }
    if (0..3).any(|column| matrix.col(column).truncate().length() < 1e-9) {
        return Err(Error::new("an object has a singular transform: its scale is zero on an axis"));
    }
    Ok(())
}

fn check_soft(component: &str, soft: f32) -> Result<()> {
    if soft.is_finite() && soft >= 0.0 {
        return Ok(());
    }
    Err(Error::new(format!("{component}: soft must be a finite number 0 or above, not {soft}")))
}

pub(crate) fn check_points(
    positions: &[Vec3],
    tails: &[Vec3],
    colors: &[Vec4],
    sizes: &[f32],
    size: f32,
    color: Vec4,
    texture: Option<&Texture>,
    matrix: &Mat4,
    shader: Option<&ShaderMaterial>,
    attributes: &[(String, Vec<f32>)],
    soft: f32,
) -> Result<()> {
    check_transform(matrix).map_err(|error| Error::new(format!("Points3D: {}", error.message())))?;
    check_soft("Points3D", soft)?;
    if !(size.is_finite() && size > 0.0) {
        return Err(Error::new(format!("Points3D: size must be a finite number above 0, not {size}")));
    }
    if !color.is_finite() {
        return Err(Error::new("Points3D: color must be finite numbers"));
    }
    if positions.iter().any(|point| !point.is_finite()) {
        return Err(Error::new("Points3D: positions must be finite numbers"));
    }
    if !tails.is_empty() && tails.len() != positions.len() {
        return Err(Error::new(format!(
            "Points3D: tails length {} must match positions length {}",
            tails.len(),
            positions.len()
        )));
    }
    if tails.iter().any(|tail| !tail.is_finite()) {
        return Err(Error::new("Points3D: tails must be finite numbers"));
    }
    if !colors.is_empty() && colors.len() != positions.len() {
        return Err(Error::new(format!(
            "Points3D: colors length {} must match positions length {}",
            colors.len(),
            positions.len()
        )));
    }
    if colors.iter().any(|c| !c.is_finite()) {
        return Err(Error::new("Points3D: colors must be finite numbers"));
    }
    if !sizes.is_empty() && sizes.len() != positions.len() {
        return Err(Error::new(format!(
            "Points3D: sizes length {} must match positions length {}",
            sizes.len(),
            positions.len()
        )));
    }
    if sizes.iter().any(|s| !(s.is_finite() && *s >= 0.0)) {
        return Err(Error::new("Points3D: sizes must be finite numbers 0 or above"));
    }
    if let Some(tex) = texture {
        tex.check("Points3D map")?;
    }
    if attributes.len() > MAX_POINT_ATTRIBUTES {
        return Err(Error::new(format!(
            "Points3D: accepts at most {MAX_POINT_ATTRIBUTES} attributes, not {}",
            attributes.len()
        )));
    }
    let mut attr_names = Vec::with_capacity(attributes.len());
    for (index, (name, values)) in attributes.iter().enumerate() {
        check_shader_ident(name, "attribute").map_err(|e| Error::new(format!("Points3D: {}", e.message())))?;
        if matches!(name.as_str(), "uv" | "local" | "color" | "world" | "time" | "attrs") {
            return Err(Error::new(format!("Points3D: attribute name \"{name}\" is reserved")));
        }
        if attributes[..index].iter().any(|(prev, _)| prev == name) {
            return Err(Error::new(format!("Points3D: duplicate attribute \"{name}\"")));
        }
        if values.len() != positions.len() {
            return Err(Error::new(format!(
                "Points3D: attribute \"{name}\" length {} must match positions length {}",
                values.len(),
                positions.len()
            )));
        }
        if values.iter().any(|v| !v.is_finite()) {
            return Err(Error::new(format!("Points3D: attribute \"{name}\" must be finite numbers")));
        }
        attr_names.push(name.as_str());
    }
    if let Some(shader) = shader {
        if soft > 0.0 {
            return Err(Error::new("Points3D: soft cannot be combined with a shader"));
        }
        shader.check_point(&attr_names)?;
    }
    Ok(())
}

pub(crate) fn check_sprite(
    position: Vec3,
    size: Vec2,
    center: Vec2,
    rotation: f32,
    color: Vec4,
    texture: Option<&Texture>,
    matrix: &Mat4,
    soft: f32,
) -> Result<()> {
    check_transform(matrix).map_err(|error| Error::new(format!("Sprite3D: {}", error.message())))?;
    check_soft("Sprite3D", soft)?;
    if !position.is_finite() {
        return Err(Error::new("Sprite3D: position must be finite numbers"));
    }
    if !(size.is_finite() && size.x > 0.0 && size.y > 0.0) {
        return Err(Error::new(format!("Sprite3D: size must be finite numbers above 0, not ({}, {})", size.x, size.y)));
    }
    if !center.is_finite() {
        return Err(Error::new("Sprite3D: center must be finite numbers"));
    }
    if !rotation.is_finite() {
        return Err(Error::new(format!("Sprite3D: rotation must be a finite number, not {rotation}")));
    }
    if !color.is_finite() {
        return Err(Error::new("Sprite3D: color must be finite numbers"));
    }
    if let Some(tex) = texture {
        tex.check("Sprite3D map")?;
    }
    Ok(())
}

pub(crate) fn check_reflector(
    width: f32,
    depth: f32,
    color: Vec3,
    reflectivity: f32,
    fresnel: f32,
    roughness: f32,
    matrix: &Mat4,
) -> Result<()> {
    check_transform(matrix).map_err(|error| Error::new(format!("Reflector3D: {}", error.message())))?;
    if !(width.is_finite() && width > 0.0) {
        return Err(Error::new(format!("Reflector3D: width must be a finite number above 0, not {width}")));
    }
    if !(depth.is_finite() && depth > 0.0) {
        return Err(Error::new(format!("Reflector3D: depth must be a finite number above 0, not {depth}")));
    }
    if !color.is_finite() || color.min_element() < 0.0 {
        return Err(Error::new("Reflector3D: color must be finite and non-negative"));
    }
    if !reflectivity.is_finite() || !(0.0..=1.0).contains(&reflectivity) {
        return Err(Error::new(format!("Reflector3D: reflectivity must be from 0 to 1, not {reflectivity}")));
    }
    if !fresnel.is_finite() || !(0.0..=1.0).contains(&fresnel) {
        return Err(Error::new(format!("Reflector3D: fresnel must be from 0 to 1, not {fresnel}")));
    }
    if !roughness.is_finite() || !(0.0..=1.0).contains(&roughness) {
        return Err(Error::new(format!("Reflector3D: roughness must be from 0 to 1, not {roughness}")));
    }
    Ok(())
}

pub(crate) fn check_contact_shadows(
    width: f32,
    depth: f32,
    height: f32,
    blur: f32,
    opacity: f32,
    color: Vec3,
    matrix: &Mat4,
) -> Result<()> {
    let fail = |problem: String| Err(Error::new(format!("ContactShadows3D: {problem}")));
    check_transform(matrix).map_err(|error| Error::new(format!("ContactShadows3D: {}", error.message())))?;
    for (name, value) in [("width", width), ("depth", depth), ("height", height)] {
        if !(value.is_finite() && value > 0.0) {
            return fail(format!("{name} must be a finite number above 0, not {value}"));
        }
    }
    if !(blur.is_finite() && blur >= 0.0) {
        return fail(format!("blur must be a finite number of 0 or more, not {blur}"));
    }
    if !(0.0..=1.0).contains(&opacity) {
        return fail(format!("opacity must be from 0 to 1, not {opacity}"));
    }
    if !color.is_finite() || color.min_element() < 0.0 {
        return fail("color must be finite and non-negative".to_owned());
    }
    Ok(())
}

pub fn check_clip_plane(plane: Vec4) -> Result<Vec4> {
    if !plane.is_finite() {
        return Err(Error::new("material clipPlane must be finite numbers"));
    }
    let length = plane.truncate().length();
    if length < 1e-6 {
        return Err(Error::new("material clipPlane normal length must be at least 1e-6"));
    }
    Ok(plane / length)
}

pub fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

pub fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.003_130_8 { value * 12.92 } else { 1.055 * value.powf(1.0 / 2.4) - 0.055 }
}

pub fn srgb_color(red: f32, green: f32, blue: f32) -> Vec3 {
    Vec3::new(srgb_to_linear(red), srgb_to_linear(green), srgb_to_linear(blue))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instance {
    pub matrix: Mat4,
    pub color: Vec4,
    pub attrs: Vec4,
}

impl Default for Instance {
    fn default() -> Self {
        Self { matrix: Mat4::IDENTITY, color: Vec4::ONE, attrs: Vec4::ZERO }
    }
}

#[derive(Clone, Debug)]
pub enum Object {
    Mesh {
        mesh: Arc<Mesh>,
        matrix: Mat4,
        material: Material,
    },
    InstancedMesh {
        mesh: Arc<Mesh>,
        matrix: Mat4,
        material: Material,
        instances: Vec<Instance>,
    },
    Line {
        points: Vec<Vec3>,
        width: f32,
        color: Vec4,
        matrix: Mat4,
        closed: bool,
        dash_size: f32,
        gap_size: f32,
        dash_scale: f32,
        dash_offset: f32,
        colors: Vec<Vec4>,
    },
    LineSegments {
        segments: Vec<[Vec3; 2]>,
        width: f32,
        color: Vec4,
        matrix: Mat4,
        dash_size: f32,
        gap_size: f32,
        dash_scale: f32,
        dash_offset: f32,
        colors: Vec<Vec4>,
    },
    Points {
        positions: Vec<Vec3>,
        tails: Vec<Vec3>,
        colors: Vec<Vec4>,
        sizes: Vec<f32>,
        size: f32,
        color: Vec4,
        size_attenuation: bool,
        blending: Blending,
        texture: Option<Arc<Texture>>,
        matrix: Mat4,
        shader: Option<Box<ShaderMaterial>>,
        attributes: Vec<(String, Vec<f32>)>,
        soft: f32,
    },
    Sprite {
        position: Vec3,
        size: Vec2,
        center: Vec2,
        rotation: f32,
        color: Vec4,
        size_attenuation: bool,
        blending: Blending,
        depth_test: bool,
        texture: Option<Arc<Texture>>,
        matrix: Mat4,
        axis_lock_y: bool,
        soft: f32,
    },
    Reflector {
        width: f32,
        depth: f32,
        matrix: Mat4,
        color: Vec3,
        reflectivity: f32,
        fresnel: f32,
        roughness: f32,
    },
    ContactShadows {
        width: f32,
        depth: f32,
        matrix: Mat4,
        height: f32,
        blur: f32,
        opacity: f32,
        color: Vec3,
    },
    Volume(Volume),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Output {
    #[default]
    Color,
    Depth {
        near: f32,
        far: f32,
    },
    Normal,
    ObjectId,
    Matte {
        ids: Vec<u8>,
    },
}

impl Output {
    pub(crate) fn is_middle_frame_only(&self) -> bool {
        matches!(self, Self::Depth { .. } | Self::Normal | Self::ObjectId)
    }

    pub(crate) fn check(&self) -> Result<()> {
        match self {
            Self::Depth { near, far } if !(near.is_finite() && far.is_finite() && *near >= 0.0 && far > near) => {
                Err(Error::new(format!("Scene3D: output depth needs 0 <= near < far, not near {near} and far {far}")))
            }
            Self::Matte { ids } if ids.is_empty() || ids.contains(&0) => {
                Err(Error::new("Scene3D: output matte needs ids from 1 to 255"))
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToneMapping {
    #[default]
    Aces,
    Neutral,
    AgX,
    Linear,
    Reinhard,
    Cineon,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fog {
    Linear { near: f32, far: f32, color: Vec3 },
    Exp2 { density: f32, color: Vec3 },
    Height { density: f32, base_y: f32, falloff: f32, color: Vec3 },
}

impl Fog {
    pub fn amount(&self, distance: f32) -> f32 {
        match *self {
            Fog::Linear { near, far, .. } => ((distance - near) / (far - near).max(1e-6)).clamp(0.0, 1.0),
            Fog::Exp2 { density, .. } => {
                let depth = density * distance;
                1.0 - (-depth * depth).exp()
            }
            Fog::Height { density, .. } => {
                if density <= 0.0 || distance <= 0.0 {
                    0.0
                } else {
                    (1.0 - (-density * distance).exp()).clamp(0.0, 1.0)
                }
            }
        }
    }

    pub fn amount_at(&self, eye: Vec3, world: Vec3) -> f32 {
        match *self {
            Fog::Linear { .. } | Fog::Exp2 { .. } => self.amount(world.distance(eye)),
            Fog::Height { density, base_y, falloff, .. } => {
                let d = (world - eye).length();
                if density <= 0.0 || d <= 0.0 {
                    return 0.0;
                }
                let min_h = (falloff * (eye.y.min(world.y) - base_y)).clamp(-60.0, 60.0);
                let abs_k = falloff * (world.y - eye.y).abs();
                let factor = if abs_k < 1e-4 { 1.0 - 0.5 * abs_k } else { (1.0 - (-abs_k.min(60.0)).exp()) / abs_k };
                let optical = (density * d * (-min_h).exp() * factor).max(0.0);
                (1.0 - (-optical).exp()).clamp(0.0, 1.0)
            }
        }
    }

    pub fn color(&self) -> Vec3 {
        match *self {
            Fog::Linear { color, .. } | Fog::Exp2 { color, .. } | Fog::Height { color, .. } => color,
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        !matches!(*self, Fog::Height { density, .. } if density == 0.0)
    }

    pub(crate) fn check(&self) -> Result<()> {
        match *self {
            Fog::Linear { near, far, color } => {
                if !(near.is_finite() && near >= 0.0) {
                    return Err(Error::new(format!("Scene3D: fog near must be finite and 0 or more, not {near}")));
                }
                if !(far.is_finite() && far > near) {
                    return Err(Error::new(format!("Scene3D: fog far {far} must be past its near {near}")));
                }
                if !color.is_finite() {
                    return Err(Error::new("Scene3D: fog color must be finite"));
                }
            }
            Fog::Exp2 { density, color } => {
                if !(density.is_finite() && density > 0.0) {
                    return Err(Error::new(format!("Scene3D: fog density must be finite and above 0, not {density}")));
                }
                if !color.is_finite() {
                    return Err(Error::new("Scene3D: fog color must be finite"));
                }
            }
            Fog::Height { density, base_y, falloff, color } => {
                if !(density.is_finite() && density >= 0.0) {
                    return Err(Error::new(format!(
                        "Scene3D: fog density must be finite and 0 or more, not {density}"
                    )));
                }
                if !base_y.is_finite() {
                    return Err(Error::new(format!("Scene3D: fog baseY must be finite, not {base_y}")));
                }
                if !(falloff.is_finite() && falloff > 0.0) {
                    return Err(Error::new(format!("Scene3D: fog falloff must be finite and above 0, not {falloff}")));
                }
                if !color.is_finite() {
                    return Err(Error::new("Scene3D: fog color must be finite"));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Bloom {
    pub threshold: f32,
    pub intensity: f32,
    pub radius: f32,
}

impl Default for Bloom {
    fn default() -> Self {
        Self { threshold: 1.0, intensity: 0.6, radius: 0.02 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Ssao {
    pub radius: f32,
    pub intensity: f32,
    pub bias: f32,
}

impl Default for Ssao {
    fn default() -> Self {
        Self { radius: 0.5, intensity: 1.0, bias: 0.025 }
    }
}

impl Ssao {
    pub(crate) fn check(&self) -> Result<()> {
        if !(self.radius.is_finite() && self.radius > 0.0) {
            return Err(Error::new(format!("Scene3D: ssao radius must be above 0, not {}", self.radius)));
        }
        if !(self.intensity.is_finite() && self.intensity >= 0.0) {
            return Err(Error::new(format!("Scene3D: ssao intensity must be 0 or more, not {}", self.intensity)));
        }
        if !(self.bias.is_finite() && self.bias >= 0.0) {
            return Err(Error::new(format!("Scene3D: ssao bias must be 0 or more, not {}", self.bias)));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LensBend {
    Radial { k1: f32, k2: f32 },
    Panini { amount: f32 },
}

impl LensBend {
    pub(crate) fn check(&self) -> Result<()> {
        match *self {
            Self::Radial { k1, k2 } => {
                if !(k1.is_finite() && k2.is_finite()) {
                    return Err(Error::new("Scene3D: lens k1 and k2 must be finite"));
                }
                let slope = |r2: f32| 1.0 + r2 * (3.0 * k1 + r2 * 5.0 * k2);
                let flattest = if k2 > 0.0 { (-3.0 * k1 / (10.0 * k2)).clamp(0.0, 1.0) } else { 0.0 };
                if slope(flattest) <= 0.0 || slope(1.0) <= 0.0 {
                    return Err(Error::new(format!(
                        "Scene3D: lens k1 {k1} and k2 {k2} fold the picture over itself; bring them closer to 0"
                    )));
                }
            }
            Self::Panini { amount } => {
                if !(0.0..=1.0).contains(&amount) {
                    return Err(Error::new(format!("Scene3D: lens amount must be from 0 to 1, not {amount}")));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Dof {
    pub focus_distance: f32,
    pub aperture: f32,
    pub max_blur: f32,
    pub blades: u32,
    pub blade_rotation: f32,
    pub squeeze: f32,
    pub samples: u32,
}

pub(crate) const MIN_DOF_SAMPLES: u32 = 8;
pub(crate) const MAX_DOF_SAMPLES: u32 = 128;
pub(crate) const DEFAULT_DOF_SAMPLES: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct GodRays {
    pub position: Vec3,
    pub intensity: f32,
    pub decay: f32,
    pub samples: u32,
}

impl Default for GodRays {
    fn default() -> Self {
        Self { position: Vec3::ZERO, intensity: 1.0, decay: 0.97, samples: 64 }
    }
}

impl GodRays {
    fn check(&self) -> Result<()> {
        if !self.position.is_finite() {
            return Err(Error::new("Scene3D: godRays position must be finite"));
        }
        if !(self.intensity.is_finite() && self.intensity >= 0.0) {
            return Err(Error::new(format!("Scene3D: godRays intensity must be 0 or more, not {}", self.intensity)));
        }
        if !(0.0..=1.0).contains(&self.decay) {
            return Err(Error::new(format!("Scene3D: godRays decay must be from 0 to 1, not {}", self.decay)));
        }
        if !(1..=256).contains(&self.samples) {
            return Err(Error::new(format!("Scene3D: godRays samples must be from 1 to 256, not {}", self.samples)));
        }
        Ok(())
    }
}

impl Default for Dof {
    fn default() -> Self {
        Self {
            focus_distance: 5.0,
            aperture: 1.0,
            max_blur: 0.02,
            blades: 0,
            blade_rotation: 0.0,
            squeeze: 1.0,
            samples: DEFAULT_DOF_SAMPLES,
        }
    }
}

impl Dof {
    pub(crate) fn check(&self) -> Result<()> {
        if !(self.focus_distance.is_finite() && self.focus_distance > 0.0) {
            return Err(Error::new(format!(
                "Scene3D: dof focusDistance must be finite and above 0, not {}",
                self.focus_distance
            )));
        }
        if !(self.aperture.is_finite() && self.aperture >= 0.0) {
            return Err(Error::new(format!(
                "Scene3D: dof aperture must be finite and 0 or more, not {}",
                self.aperture
            )));
        }
        if !(self.max_blur.is_finite() && (0.0..=0.1).contains(&self.max_blur)) {
            return Err(Error::new(format!(
                "Scene3D: dof maxBlur must be finite and from 0 to 0.1, not {}",
                self.max_blur
            )));
        }
        if !(self.blades == 0 || (3..=16).contains(&self.blades)) {
            return Err(Error::new(format!("Scene3D: dof blades must be 0 or from 3 to 16, not {}", self.blades)));
        }
        if !self.blade_rotation.is_finite() {
            return Err(Error::new("Scene3D: dof bladeRotation must be a finite number"));
        }
        if !(1.0..=4.0).contains(&self.squeeze) {
            return Err(Error::new(format!("Scene3D: dof squeeze must be from 1 to 4, not {}", self.squeeze)));
        }
        if !(MIN_DOF_SAMPLES..=MAX_DOF_SAMPLES).contains(&self.samples) {
            return Err(Error::new(format!(
                "Scene3D: dof samples must be a whole number from {MIN_DOF_SAMPLES} to {MAX_DOF_SAMPLES}, not {}",
                self.samples
            )));
        }
        Ok(())
    }

    pub(crate) fn is_active(&self) -> bool {
        self.aperture > 0.0 && self.max_blur > 0.0
    }
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PostFx {
    pub vignette: f32,
    pub chromatic_aberration: f32,
    pub saturation: f32,
    pub contrast: f32,
    pub grain: f32,
    pub grain_seed: u32,
    pub lut: Option<Arc<Lut3D>>,
    pub lut_intensity: f32,
    pub halation: f32,
    pub halation_threshold: f32,
    pub fxaa: bool,
    pub smaa: bool,
    pub sharpen: f32,
    pub outline_thickness: f32,
    pub outline_color: Vec3,
    pub outline_threshold: f32,
    pub halftone_scale: f32,
    pub halftone_angle: f32,
    pub halftone_dot_size: f32,
    pub glitch: f32,
    pub glitch_seed: f32,
    pub tilt_shift_focus: f32,
    pub tilt_shift_range: f32,
    pub tilt_shift_blur: f32,
    pub anamorphic_threshold: f32,
    pub anamorphic_intensity: f32,
    pub anamorphic_length: f32,
    pub anamorphic_color: Vec3,
    pub ssr_strength: f32,
    pub ssr_max_distance: f32,
    pub gtao: bool,
}

impl Default for PostFx {
    fn default() -> Self {
        Self {
            vignette: 0.0,
            chromatic_aberration: 0.0,
            saturation: 1.0,
            contrast: 1.0,
            grain: 0.0,
            grain_seed: 0,
            lut: None,
            lut_intensity: 1.0,
            halation: 0.0,
            halation_threshold: 0.8,
            fxaa: false,
            smaa: false,
            sharpen: 0.0,
            outline_thickness: 0.0,
            outline_color: Vec3::ZERO,
            outline_threshold: 0.2,
            halftone_scale: 0.0,
            halftone_angle: 0.0,
            halftone_dot_size: 0.5,
            glitch: 0.0,
            glitch_seed: 0.0,
            tilt_shift_focus: 0.5,
            tilt_shift_range: 0.2,
            tilt_shift_blur: 0.0,
            anamorphic_threshold: 1.0,
            anamorphic_intensity: 0.0,
            anamorphic_length: 0.2,
            anamorphic_color: Vec3::ONE,
            ssr_strength: 0.0,
            ssr_max_distance: 10.0,
            gtao: false,
        }
    }
}

impl PostFx {
    pub(crate) fn check(&self) -> Result<()> {
        if !(self.vignette.is_finite() && (0.0..=1.0).contains(&self.vignette)) {
            return Err(Error::new(format!(
                "Scene3D: post vignette must be finite and from 0 to 1, not {}",
                self.vignette
            )));
        }
        if !(self.chromatic_aberration.is_finite() && (0.0..=0.05).contains(&self.chromatic_aberration)) {
            return Err(Error::new(format!(
                "Scene3D: post chromaticAberration must be finite and from 0 to 0.05, not {}",
                self.chromatic_aberration
            )));
        }
        if !(self.saturation.is_finite() && (0.0..=3.0).contains(&self.saturation)) {
            return Err(Error::new(format!(
                "Scene3D: post saturation must be finite and from 0 to 3, not {}",
                self.saturation
            )));
        }
        if !(self.contrast.is_finite() && (0.0..=3.0).contains(&self.contrast)) {
            return Err(Error::new(format!(
                "Scene3D: post contrast must be finite and from 0 to 3, not {}",
                self.contrast
            )));
        }
        if !(self.grain.is_finite() && (0.0..=0.5).contains(&self.grain)) {
            return Err(Error::new(format!(
                "Scene3D: post grain must be finite and from 0 to 0.5, not {}",
                self.grain
            )));
        }
        if !(self.lut_intensity.is_finite() && (0.0..=1.0).contains(&self.lut_intensity)) {
            return Err(Error::new(format!(
                "Scene3D: post lutIntensity must be finite and from 0 to 1, not {}",
                self.lut_intensity
            )));
        }
        if !(self.halation.is_finite() && (0.0..=1.0).contains(&self.halation)) {
            return Err(Error::new(format!(
                "Scene3D: post halation must be finite and from 0 to 1, not {}",
                self.halation
            )));
        }
        if !(self.halation_threshold.is_finite() && (0.0..=1.0).contains(&self.halation_threshold)) {
            return Err(Error::new(format!(
                "Scene3D: post halationThreshold must be finite and from 0 to 1, not {}",
                self.halation_threshold
            )));
        }
        for (name, value) in [
            ("sharpen", self.sharpen),
            ("outlineThickness", self.outline_thickness),
            ("outlineThreshold", self.outline_threshold),
            ("halftoneScale", self.halftone_scale),
            ("halftoneDotSize", self.halftone_dot_size),
            ("glitch", self.glitch),
            ("tiltShiftFocus", self.tilt_shift_focus),
            ("tiltShiftRange", self.tilt_shift_range),
            ("tiltShiftBlur", self.tilt_shift_blur),
            ("anamorphicThreshold", self.anamorphic_threshold),
            ("anamorphicIntensity", self.anamorphic_intensity),
            ("anamorphicLength", self.anamorphic_length),
            ("ssrStrength", self.ssr_strength),
            ("ssrMaxDistance", self.ssr_max_distance),
        ] {
            if !(value.is_finite() && value >= 0.0) {
                return Err(Error::new(format!("Scene3D: post {name} must be finite and 0 or more, not {value}")));
            }
        }
        if !self.halftone_angle.is_finite() {
            return Err(Error::new(format!("Scene3D: post halftoneAngle must be finite, not {}", self.halftone_angle)));
        }
        if !self.glitch_seed.is_finite() {
            return Err(Error::new(format!("Scene3D: post glitchSeed must be finite, not {}", self.glitch_seed)));
        }
        if !self.outline_color.is_finite() || self.outline_color.min_element() < 0.0 {
            return Err(Error::new("Scene3D: post outlineColor must be finite and non-negative"));
        }
        if !self.anamorphic_color.is_finite() || self.anamorphic_color.min_element() < 0.0 {
            return Err(Error::new("Scene3D: post anamorphicColor must be finite and non-negative"));
        }
        if let Some(lut) = &self.lut {
            lut.check()?;
        }
        Ok(())
    }

    pub(crate) fn is_post_pass_active(&self) -> bool {
        self.vignette > 0.0
            || self.chromatic_aberration > 0.0
            || self.saturation != 1.0
            || self.contrast != 1.0
            || self.grain > 0.0
            || self.halation > 0.0
            || (self.lut.is_some() && self.lut_intensity > 0.0)
            || self.fxaa
            || self.smaa
            || self.sharpen > 0.0
            || self.outline_thickness > 0.0
            || self.halftone_scale > 0.0
            || self.glitch > 0.0
            || self.tilt_shift_blur > 0.0
            || self.anamorphic_intensity > 0.0
    }

    pub(crate) fn is_active(&self) -> bool {
        self.is_post_pass_active() || self.ssr_strength > 0.0 || self.gtao
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MotionBlur {
    pub samples: u32,
    pub shutter_angle: f32,
}

impl Default for MotionBlur {
    fn default() -> Self {
        Self { samples: 4, shutter_angle: 180.0 }
    }
}

impl MotionBlur {
    pub const MAX_SAMPLES: u32 = 16;

    pub fn new(samples: u32, shutter_angle: f32) -> Result<Self> {
        let blur = Self { samples, shutter_angle };
        blur.check()?;
        Ok(blur)
    }

    pub(crate) fn check(&self) -> Result<()> {
        if !(1..=Self::MAX_SAMPLES).contains(&self.samples) {
            return Err(Error::new(format!(
                "Scene3D: motionBlur samples must be a whole number from 1 to {}, not {}",
                Self::MAX_SAMPLES,
                self.samples
            )));
        }
        if !(self.shutter_angle.is_finite() && (0.0..=360.0).contains(&self.shutter_angle)) {
            return Err(Error::new(format!(
                "Scene3D: motionBlur shutterAngle must be finite and from 0 to 360, not {}",
                self.shutter_angle
            )));
        }
        Ok(())
    }

    pub fn is_active(&self) -> bool {
        self.samples > 1 && self.shutter_angle > 0.0
    }
}

pub const MAX_PATH_SAMPLES: u32 = 4096;
pub const MAX_PATH_BOUNCES: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PathTrace {
    pub samples: u32,
    pub bounces: u32,
    pub seed: u32,
    pub denoise: bool,
    pub caustics: bool,
}

impl Default for PathTrace {
    fn default() -> Self {
        Self { samples: 64, bounces: 4, seed: 0, denoise: false, caustics: false }
    }
}

impl PathTrace {
    pub(crate) fn check(&self) -> Result<()> {
        for (name, value, limit) in
            [("samples", self.samples, MAX_PATH_SAMPLES), ("bounces", self.bounces, MAX_PATH_BOUNCES)]
        {
            if !(1..=limit).contains(&value) {
                return Err(Error::new(format!("Scene3D: quality {name} must be from 1 to {limit}, not {value}")));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Scene {
    pub camera: Camera,
    pub layout_height: Option<f32>,
    pub background: Option<Vec4>,
    pub environment: Environment,
    pub env_map: Option<Arc<EnvMap>>,
    pub background_environment: bool,
    pub env_intensity: f32,
    pub env_rotation: f32,
    pub background_rotation: Option<f32>,
    pub background_blurriness: f32,
    pub lights: Vec<Light>,
    pub gobos: Vec<Arc<Texture>>,
    pub shadows: bool,
    pub antialias: u32,
    pub objects: Vec<Object>,
    pub tone_mapping: ToneMapping,
    pub exposure: f32,
    pub fog: Option<Fog>,
    pub bloom: Option<Bloom>,
    pub ssao: Option<Ssao>,
    pub dof: Option<Dof>,
    pub god_rays: Option<GodRays>,
    pub lens: Option<LensBend>,
    pub post: Option<PostFx>,
    pub motion_blur: Option<MotionBlur>,
    pub output: Output,
    pub outputs: Vec<(String, Output)>,
    pub object_ids: Vec<u8>,
    pub path: Option<PathTrace>,
    pub output_color_space: OutputColorSpace,
    pub shadow_map_type: ShadowMapType,
    pub clip_planes: Vec<Vec4>,
    pub light_probe_sh: Option<[Vec3; 9]>,
    pub light_probe_intensity: f32,
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            camera: Camera::default(),
            layout_height: None,
            background: None,
            environment: Environment::Studio,
            env_map: None,
            background_environment: false,
            env_intensity: 1.0,
            env_rotation: 0.0,
            background_rotation: None,
            background_blurriness: 0.0,
            lights: Vec::new(),
            gobos: Vec::new(),
            shadows: false,
            antialias: 2,
            objects: Vec::new(),
            tone_mapping: ToneMapping::Aces,
            exposure: 1.0,
            fog: None,
            bloom: None,
            ssao: None,
            dof: None,
            god_rays: None,
            lens: None,
            post: None,
            motion_blur: None,
            output: Output::Color,
            outputs: Vec::new(),
            object_ids: Vec::new(),
            path: None,
            output_color_space: OutputColorSpace::Srgb,
            shadow_map_type: ShadowMapType::Pcf,
            clip_planes: Vec::new(),
            light_probe_sh: None,
            light_probe_intensity: 1.0,
        }
    }
}

impl Scene {
    pub(crate) fn layout_height_drawn_at(&self, drawn: u32, height: u32) -> Option<f32> {
        self.layout_height.map(|layout| drawn as f32 / (height as f32 / layout))
    }

    pub fn traced_path(&self) -> Option<PathTrace> {
        self.path.filter(|_| self.output == Output::Color)
    }

    pub(crate) fn check_sky(&self) -> Result<()> {
        if let Some(angle) = self.background_rotation
            && !angle.is_finite()
        {
            return Err(Error::new(format!("Scene3D: backgroundRotation must be a finite number, not {angle}")));
        }
        if !(0.0..=1.0).contains(&self.background_blurriness) {
            return Err(Error::new(format!(
                "Scene3D: backgroundBlurriness must be from 0 to 1, not {}",
                self.background_blurriness
            )));
        }
        if let Some(rays) = self.god_rays {
            rays.check()?;
            if self.background.is_none() && !(self.background_environment && self.env_map.is_some()) {
                return Err(Error::new(
                    "Scene3D: godRays needs a background colour or background=\"environment\" to make beams",
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn sky_rotation(&self) -> f32 {
        self.background_rotation.unwrap_or(self.env_rotation)
    }

    pub(crate) fn sky_level(&self) -> f32 {
        self.background_blurriness * self.env_map.as_deref().map_or(0.0, EnvMap::max_level)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn from_encoded_decodes_png_jpeg_and_webp() -> Result<()> {
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 2, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .expect("header")
                .write_image_data(&[255, 0, 0, 255, 0, 255, 0, 128])
                .expect("png data");
        }
        let png_tex = Texture::from_encoded(&png_bytes)?;
        assert_eq!((png_tex.width, png_tex.height), (2, 1));
        assert!(png_tex.has_alpha);
        assert!((png_tex.texels()[0].x - 1.0).abs() < 1e-4);
        assert!((png_tex.texels()[1].y - 1.0).abs() < 1e-4);

        let rgb = image::RgbImage::from_raw(2, 1, vec![255, 0, 0, 0, 0, 255]).expect("rgb image");
        let mut jpeg_bytes = Vec::new();
        image::DynamicImage::ImageRgb8(rgb)
            .write_to(&mut Cursor::new(&mut jpeg_bytes), image::ImageFormat::Jpeg)
            .expect("jpeg encode");
        let jpeg_tex = Texture::from_encoded(&jpeg_bytes)?;
        assert_eq!((jpeg_tex.width, jpeg_tex.height), (2, 1));
        assert!(!jpeg_tex.has_alpha);
        assert!(jpeg_tex.texels()[0].x > 0.7);
        assert!(jpeg_tex.texels()[1].z > 0.7);

        let mut webp_rgba = Vec::new();
        image_webp::WebPEncoder::new(&mut webp_rgba)
            .encode(&[0, 255, 0, 255, 0, 0, 255, 128], 2, 1, image_webp::ColorType::Rgba8)
            .expect("webp rgba encode");
        let webp_tex = Texture::from_encoded(&webp_rgba)?;
        assert_eq!((webp_tex.width, webp_tex.height), (2, 1));
        assert!(webp_tex.has_alpha);
        assert!(webp_tex.texels()[0].y > 0.9);
        assert!(webp_tex.texels()[1].w < 0.6);

        let mut webp_rgb = Vec::new();
        image_webp::WebPEncoder::new(&mut webp_rgb)
            .encode(&[255, 255, 0, 0, 255, 255], 2, 1, image_webp::ColorType::Rgb8)
            .expect("webp rgb encode");
        let webp_rgb_tex = Texture::from_encoded(&webp_rgb)?;
        assert!(!webp_rgb_tex.has_alpha);
        assert!(webp_rgb_tex.texels()[0].x > 0.9 && webp_rgb_tex.texels()[0].y > 0.9);

        assert!(Texture::from_encoded(b"not an image").is_err());
        Ok(())
    }

    #[test]
    fn a_texture_over_the_size_limit_is_refused_before_it_is_decoded() {
        let mut bytes = Vec::new();
        let mut writer = png::Encoder::new(&mut bytes, 8193, 8193).write_header().expect("header");
        writer.write_chunk(png::chunk::IDAT, &[0x78, 0x9c]).expect("data");
        drop(writer);
        let error = Texture::from_encoded(&bytes).expect_err("too large").to_string();
        assert!(error.contains("8193x8193") && error.contains("over the limit"), "{error}");
    }

    #[test]
    fn srgb_rgba8_lut_matches_exact_srgb_to_linear_and_roundtrips() {
        let mut rgba = Vec::with_capacity(256 * 4);
        for v in 0..=255u8 {
            rgba.extend_from_slice(&[v, 255 - v, v, v]);
        }
        let tex = Texture::from_srgb_rgba8(256, 1, &rgba).expect("texture");
        for v in 0..=255u8 {
            let expected = srgb_to_linear(f32::from(v) / 255.0);
            assert_eq!(tex.texels()[usize::from(v)].x.to_bits(), expected.to_bits());
            let back = (linear_to_srgb(expected.clamp(0.0, 1.0)) * 255.0).round() as u8;
            assert_eq!(back, v);
        }
    }

    #[test]
    fn material_stays_compact() {
        assert!(std::mem::size_of::<Material>() <= 320, "Material grew to {} bytes", std::mem::size_of::<Material>());
    }

    #[test]
    fn material_alpha_map_is_transparent_under_auto_and_default_setters_do_not_allocate_extras() {
        let mut mat = Material::default();
        assert!(!mat.is_transparent());
        assert!(mat.extras.is_none());

        mat.set_clip_planes(Vec::new());
        mat.set_depth_write(None);
        mat.set_polygon_offset(false);
        mat.set_polygon_offset_factor(0.0);
        mat.set_polygon_offset_units(0.0);
        mat.set_color_write(true);
        mat.set_dithering(false);
        mat.set_alpha_map(None);
        mat.set_light_map(None);
        mat.set_light_map_intensity(1.0);
        mat.set_gradient_map(None);
        mat.set_render_order(0);
        mat.set_stencil(None);
        mat.set_data(None);
        mat.set_light_mask(u128::MAX);
        assert!(mat.extras.is_none(), "writing default/empty values must not allocate MaterialExtras");

        mat.set_light_mask(1);
        assert_eq!(mat.light_mask(), 1);
        mat.set_light_mask(u128::MAX);
        assert!(mat.extras.is_none(), "a mask of every light should compact MaterialExtras");

        let alpha = Arc::new(Texture::from_linear_rgba8(1, 1, &[255, 128, 255, 255]).unwrap());
        mat.set_alpha_map(Some(alpha));
        assert!(mat.extras.is_some());
        assert!(mat.is_transparent(), "AlphaMode::Auto with alpha_map must be transparent");

        mat.alpha_mode = AlphaMode::Opaque;
        assert!(!mat.is_transparent());
        mat.alpha_mode = AlphaMode::Mask { cutoff: 0.5 };
        assert!(!mat.is_transparent());
        mat.alpha_mode = AlphaMode::Auto;

        mat.set_alpha_map(None);
        assert!(mat.extras.is_none(), "clearing back to defaults should compact MaterialExtras");
        assert!(!mat.is_transparent());
    }

    #[test]
    fn mesh_check_rejects_non_finite_attributes() {
        let base = Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
            normals: vec![Vec3::Z; 3],
            uvs: vec![Vec2::ZERO; 3],
            uvs1: vec![Vec2::ZERO; 3],
            colors: vec![Vec4::ONE; 3],
            indices: vec![0, 1, 2],
            laid_on: Vec::new(),
        };
        assert!(base.check().is_ok());

        let mut bad_pos = base.clone();
        bad_pos.positions[1].x = f32::NAN;
        assert!(bad_pos.check().unwrap_err().message().contains("positions"));

        let mut bad_norm = base.clone();
        bad_norm.normals[0].y = f32::INFINITY;
        assert!(bad_norm.check().unwrap_err().message().contains("normals"));

        let mut bad_uv = base.clone();
        bad_uv.uvs[2].x = f32::NEG_INFINITY;
        assert!(bad_uv.check().unwrap_err().message().contains("uvs"));

        let mut bad_uv1 = base.clone();
        bad_uv1.uvs1[0].y = f32::NAN;
        assert!(bad_uv1.check().unwrap_err().message().contains("uvs"));

        let mut bad_color = base;
        bad_color.colors[0].w = f32::NAN;
        assert!(bad_color.check().unwrap_err().message().contains("colors"));
    }

    #[test]
    fn camera_projection_respects_ortho_width_and_aspect_ratio() {
        let ortho =
            Camera { ortho_height: Some(2.0), ortho_width: Some(6.0), near: 0.0, far: 10.0, ..Camera::default() };
        let expected_ortho = glam::camera::rh::proj::directx::orthographic(-3.0, 3.0, -1.0, 1.0, 0.0, 10.0);
        assert_eq!(ortho.projection(1.0), expected_ortho);

        let persp = Camera { fov_y_degrees: 60.0, aspect_ratio: Some(2.0), near: 0.1, far: 50.0, ..Camera::default() };
        let expected_persp = glam::camera::rh::proj::directx::perspective(60.0f32.to_radians(), 2.0, 0.1, 50.0);
        assert_eq!(persp.projection(1.0), expected_persp);
    }

    #[test]
    fn check_lights_rejects_shadow_cascades_other_than_one() {
        assert!(check_lights(&[Light { shadow_cascades: 1, ..Light::default() }]).is_ok());
        for cascades in [0, 2, 4] {
            let err = check_lights(&[Light { shadow_cascades: cascades, ..Light::default() }])
                .expect_err("non-1 shadow_cascades")
                .to_string();
            assert!(
                err.contains("shadowCascades is not drawn yet; use shadowBounds and shadowMapSize"),
                "{cascades}: {err}"
            );
        }
    }

    #[test]
    fn mipmap_generation_alpha_weights_srgb_and_renormalizes_normals() {
        let cutout =
            Texture::from_srgb_rgba8(2, 2, &[0, 255, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).expect("cutout");
        let color_mips = cutout.mip_chain(false);
        assert_eq!(color_mips.len(), 2);
        assert_eq!((color_mips[1].width, color_mips[1].height), (1, 1));
        assert_eq!(&*color_mips[1].rgba8, &[0, 255, 0, 64]);

        let bw = Texture::from_srgb_rgba8(2, 2, &[255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255])
            .expect("bw");
        let bw_mips = bw.mip_chain(false);
        let expected_srgb = (linear_to_srgb(0.5) * 255.0).round() as u8;
        assert!((bw_mips[1].rgba8[0] as i32 - expected_srgb as i32).abs() <= 1);
        assert_eq!(bw_mips[1].rgba8[3], 255);

        let n1 = Vec3::new(0.6, 0.0, 0.8);
        let n2 = Vec3::new(0.0, 0.6, 0.8);
        let enc = |n: Vec3| -> [u8; 4] {
            [
                ((n.x * 0.5 + 0.5) * 255.0).round() as u8,
                ((n.y * 0.5 + 0.5) * 255.0).round() as u8,
                ((n.z * 0.5 + 0.5) * 255.0).round() as u8,
                255,
            ]
        };
        let mut normal_bytes = Vec::new();
        for n in [n1, n2, n1, n2] {
            normal_bytes.extend_from_slice(&enc(n));
        }
        let normal_tex = Texture::from_linear_rgba8(2, 2, &normal_bytes).expect("normal");
        let color_first = normal_tex.mip_chain(false);
        let normal_mips = normal_tex.mip_chain(true);
        let dec = |bytes: &[u8]| {
            Vec3::new(
                f32::from(bytes[0]) / 255.0 * 2.0 - 1.0,
                f32::from(bytes[1]) / 255.0 * 2.0 - 1.0,
                f32::from(bytes[2]) / 255.0 * 2.0 - 1.0,
            )
        };
        let avg_n = dec(&normal_mips[1].rgba8);
        assert!((avg_n.length() - 1.0).abs() < 0.02, "normal mip must be renormalized: {avg_n:?}");
        let unnorm_n = dec(&color_first[1].rgba8);
        assert!(unnorm_n.length() < avg_n.length() - 0.02, "color and normal mip caches must stay isolated");

        let npot = Texture::from_linear_rgba8(5, 3, &[128u8; 5 * 3 * 4]).expect("npot");
        let dims: Vec<(u32, u32)> = npot.mip_chain(false).iter().map(|m| (m.width, m.height)).collect();
        assert_eq!(dims, vec![(5, 3), (2, 1), (1, 1)]);

        let linear_copy = cutout.clone().with_mipmaps(false).with_anisotropy(4).as_linear_data();
        assert_eq!(linear_copy.mipmaps, Some(false));
        assert_eq!(linear_copy.anisotropy, 4);
        assert!(!linear_copy.use_mipmaps());
        assert_eq!(linear_copy.effective_anisotropy(), 1);
    }

    #[test]
    fn ktx2_mips_are_preserved_verbatim_and_completed_to_1x1() {
        let mut tex = Texture::from_srgb_rgba8(4, 4, &[0u8, 0, 0, 255].repeat(16)).expect("ktx2 base");
        let authored_l1: Arc<[u8]> = Arc::from([200u8, 10, 20, 255].repeat(4));
        tex.ktx2_mips = Some(Arc::from([(2, 2, Arc::clone(&authored_l1))]));
        let chain = tex.mip_chain(false);
        assert_eq!(chain.len(), 3);
        assert_eq!((chain[0].width, chain[0].height), (4, 4));
        assert_eq!((chain[1].width, chain[1].height), (2, 2));
        assert_eq!(&*chain[1].rgba8, &*authored_l1);
        assert_eq!((chain[2].width, chain[2].height), (1, 1));
        assert_eq!(&*chain[2].rgba8, &[200, 10, 20, 255]);

        let linear = tex.as_linear_data();
        let linear_chain = linear.mip_chain(false);
        assert_eq!(linear_chain.len(), 3);
        assert_eq!(&*linear_chain[1].rgba8, &*authored_l1);
    }

    #[test]
    fn linear_to_srgb_u8_lut_matches_exact_formula() {
        let lut = LinearToSrgbU8Lut::get();
        let exact = |v: f32| (linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
        for v in [-1.0, -0.0, 0.0, 1.0, 1.0001, 2.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            assert_eq!(lut.encode(v), exact(v), "special value {v:?}");
        }
        for (k, &threshold) in lut.thresholds[..255].iter().enumerate() {
            let center = threshold.to_bits();
            for bits in center.saturating_sub(64)..=center.saturating_add(64) {
                let v = f32::from_bits(bits);
                assert_eq!(lut.encode(v), exact(v), "threshold {k} bits {bits:#x}");
            }
        }
        for b in 0..LinearToSrgbU8Lut::BUCKET_COUNT {
            let start = LinearToSrgbU8Lut::BASE_BITS + ((b as u32) << LinearToSrgbU8Lut::SHIFT);
            let end = (start + (1 << LinearToSrgbU8Lut::SHIFT) - 1).min(LinearToSrgbU8Lut::ONE_BITS);
            for bits in [start, end] {
                let v = f32::from_bits(bits);
                assert_eq!(lut.encode(v), exact(v), "bucket {b} bits {bits:#x}");
            }
        }
        let step = LinearToSrgbU8Lut::ONE_BITS / 262_144;
        for i in 0..=262_144u32 {
            let bits = (i * step).min(LinearToSrgbU8Lut::ONE_BITS);
            let v = f32::from_bits(bits);
            assert_eq!(lut.encode(v), exact(v), "sweep bits {bits:#x}");
        }
        for i in 0..=255u8 {
            assert_eq!(DIV_255_LUT[usize::from(i)].to_bits(), (f32::from(i) / 255.0).to_bits());
            assert_eq!(NORM_LUT[usize::from(i)].to_bits(), (f32::from(i) / 255.0 * 2.0 - 1.0).to_bits());
        }
    }

    #[test]
    fn downsample_mip_rgba8_matches_reference_bit_for_bit() {
        fn reference(src: &[u8], src_w: u32, src_h: u32, linear: bool, normal_map: bool) -> (u32, u32, Vec<u8>) {
            let dst_w = (src_w / 2).max(1);
            let dst_h = (src_h / 2).max(1);
            let lut = srgb_u8_to_linear_lut();
            let mut dst = Vec::with_capacity((dst_w * dst_h * 4) as usize);
            let read_chan = |byte: u8| if linear { f32::from(byte) / 255.0 } else { lut[usize::from(byte)] };
            let write_chan = |value: f32| {
                let clamped = value.clamp(0.0, 1.0);
                let encoded = if linear { clamped } else { linear_to_srgb(clamped) };
                (encoded * 255.0).round() as u8
            };
            for oy in 0..dst_h {
                let sy0 = oy * 2;
                let sy1 = (sy0 + 1).min(src_h - 1);
                for ox in 0..dst_w {
                    let sx0 = ox * 2;
                    let sx1 = (sx0 + 1).min(src_w - 1);
                    let coords = [(sx0, sy0), (sx1, sy0), (sx0, sy1), (sx1, sy1)];
                    if normal_map {
                        let mut sum_n = Vec3::ZERO;
                        let mut sum_a = 0.0f32;
                        for (sx, sy) in coords {
                            let i = ((sy * src_w + sx) * 4) as usize;
                            sum_n += Vec3::new(
                                f32::from(src[i]) / 255.0 * 2.0 - 1.0,
                                f32::from(src[i + 1]) / 255.0 * 2.0 - 1.0,
                                f32::from(src[i + 2]) / 255.0 * 2.0 - 1.0,
                            );
                            sum_a += f32::from(src[i + 3]) / 255.0;
                        }
                        let n = sum_n.normalize_or(Vec3::Z);
                        dst.extend([
                            ((n.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8,
                            ((n.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8,
                            ((n.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8,
                            ((sum_a * 0.25).clamp(0.0, 1.0) * 255.0).round() as u8,
                        ]);
                    } else {
                        let mut sum_rgb = Vec3::ZERO;
                        let mut sum_a = 0.0f32;
                        for (sx, sy) in coords {
                            let i = ((sy * src_w + sx) * 4) as usize;
                            let a = f32::from(src[i + 3]) / 255.0;
                            sum_rgb += Vec3::new(read_chan(src[i]), read_chan(src[i + 1]), read_chan(src[i + 2])) * a;
                            sum_a += a;
                        }
                        let avg_a = sum_a * 0.25;
                        let rgb = if sum_a > 1e-6 { sum_rgb / sum_a } else { Vec3::ZERO };
                        dst.extend([
                            write_chan(rgb.x),
                            write_chan(rgb.y),
                            write_chan(rgb.z),
                            (avg_a.clamp(0.0, 1.0) * 255.0).round() as u8,
                        ]);
                    }
                }
            }
            (dst_w, dst_h, dst)
        }

        for v in 0..=255u8 {
            let uniform = [v, 255 - v, v.wrapping_mul(3), 255].repeat(4);
            for linear in [false, true] {
                let (gw, gh, got) = downsample_mip_rgba8(&uniform, 2, 2, linear, false);
                let (ew, eh, exp) = reference(&uniform, 2, 2, linear, false);
                assert_eq!((gw, gh), (ew, eh));
                assert_eq!(&*got, exp.as_slice(), "uniform v={v} linear={linear}");
            }
        }

        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next_byte = || -> u8 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 56) as u8
        };
        for (w, h) in [(16, 10), (7, 5), (5, 3), (2, 1), (1, 2), (1, 5), (5, 1), (1, 1)] {
            let count = (w * h) as usize;
            let mut mixed = Vec::with_capacity(count * 4);
            for idx in 0..count {
                let pixel = match idx % 7 {
                    0 => [13, 17, 23, 255],
                    1 => [0, 0, 0, 0],
                    2 => [200, 100, 50, 0],
                    3 => [next_byte(), next_byte(), next_byte(), 255],
                    4 => [128, 128, 128, 255],
                    5 => [next_byte(), next_byte(), next_byte(), 1],
                    _ => [next_byte(), next_byte(), next_byte(), next_byte()],
                };
                mixed.extend_from_slice(&pixel);
            }
            for (linear, normal_map) in [(false, false), (true, false), (true, true), (false, true)] {
                let (gw, gh, got) = downsample_mip_rgba8(&mixed, w, h, linear, normal_map);
                let (ew, eh, exp) = reference(&mixed, w, h, linear, normal_map);
                assert_eq!((gw, gh), (ew, eh));
                assert_eq!(&*got, exp.as_slice(), "{w}x{h} linear={linear} normal={normal_map}");
            }
        }
    }

    #[test]
    fn from_srgb_rgba8_arc_reuses_buffer_and_detects_alpha() {
        let opaque: Arc<[u8]> = Arc::from([10, 20, 30, 255].repeat(7));
        let tex = Texture::from_srgb_rgba8_arc(7, 1, Arc::clone(&opaque)).expect("opaque arc texture");
        assert!(!tex.has_alpha);
        assert!(Arc::ptr_eq(tex.raw_rgba8.as_ref().expect("raw bytes"), &opaque));

        for alpha_at in [0, 3, 6] {
            let mut bytes = [10, 20, 30, 255].repeat(7);
            bytes[alpha_at * 4 + 3] = 254;
            let tex = Texture::from_srgb_rgba8_arc(7, 1, Arc::from(bytes)).expect("alpha arc texture");
            assert!(tex.has_alpha, "alpha at pixel {alpha_at}");
        }
        assert!(Texture::from_srgb_rgba8_arc(0, 1, Arc::from([])).is_err());
        assert!(Texture::from_srgb_rgba8_arc(2, 2, Arc::from([255u8; 4])).is_err());
    }
}
