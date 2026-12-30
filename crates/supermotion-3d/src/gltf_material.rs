use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use glam::{Vec2, Vec3, Vec4};
use serde_json::{Map, Value};

use crate::error::{Error, Result};
use crate::gltf_model::{ReadFile, SUPPORTED_EXTENSIONS, read_uri};
use crate::scene::{AlphaMode, DEFAULT_IOR, Material, Texture, TextureFilter, TextureWrap};
use crate::surface_maps::SurfaceMap;

const SURFACE_TEXTURES: [(SurfaceMap, &str, &str); SurfaceMap::COUNT] = [
    (SurfaceMap::Clearcoat, "KHR_materials_clearcoat", "clearcoatTexture"),
    (SurfaceMap::ClearcoatRoughness, "KHR_materials_clearcoat", "clearcoatRoughnessTexture"),
    (SurfaceMap::ClearcoatNormal, "KHR_materials_clearcoat", "clearcoatNormalTexture"),
    (SurfaceMap::SheenColor, "KHR_materials_sheen", "sheenColorTexture"),
    (SurfaceMap::SheenRoughness, "KHR_materials_sheen", "sheenRoughnessTexture"),
    (SurfaceMap::Iridescence, "KHR_materials_iridescence", "iridescenceTexture"),
    (SurfaceMap::IridescenceThickness, "KHR_materials_iridescence", "iridescenceThicknessTexture"),
    (SurfaceMap::Anisotropy, "KHR_materials_anisotropy", "anisotropyTexture"),
    (SurfaceMap::Transmission, "KHR_materials_transmission", "transmissionTexture"),
    (SurfaceMap::Thickness, "KHR_materials_volume", "thicknessTexture"),
    (SurfaceMap::Specular, "KHR_materials_specular", "specularTexture"),
    (SurfaceMap::SpecularColor, "KHR_materials_specular", "specularColorTexture"),
];

type JsonObject = Map<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq)]
struct UvTransform {
    offset: Vec2,
    scale: Vec2,
    rotation: f32,
}

impl UvTransform {
    fn key(self) -> [u32; 5] {
        let bits = |value: f32| if value == 0.0 { 0.0f32.to_bits() } else { value.to_bits() };
        [bits(self.scale.x), bits(self.scale.y), bits(self.offset.x), bits(self.offset.y), bits(self.rotation)]
    }
}

struct MapRef<'a> {
    texture: gltf::Texture<'a>,
    transform: UvTransform,
    set: u32,
}

type SamplerKey = (usize, bool, u8, u8, u8, u8, [u32; 5]);

pub(crate) struct TextureCache<'a, 'b, 'r> {
    pub(crate) document: &'a gltf::Document,
    pub(crate) buffers: &'a [Cow<'b, [u8]>],
    pub(crate) read: &'a mut ReadFile<'r>,
    pub(crate) decoded: HashMap<(usize, bool), Arc<Texture>>,
    pub(crate) sampled: HashMap<SamplerKey, Arc<Texture>>,
    pub(crate) warnings: Vec<String>,
}

impl TextureCache<'_, '_, '_> {
    pub(crate) fn warn(&mut self, warning: String) {
        if !self.warnings.contains(&warning) {
            self.warnings.push(warning);
        }
    }

    fn load_texture(&mut self, map: MapRef<'_>, linear: bool, uv_set: u8) -> Result<Arc<Texture>> {
        let MapRef { texture, transform, .. } = map;
        let image = texture.source();
        let sampler = texture.sampler();
        let wrap_u = map_wrap(sampler.wrap_s());
        let wrap_v = map_wrap(sampler.wrap_t());
        let filter = match sampler.mag_filter() {
            Some(gltf::texture::MagFilter::Nearest) => TextureFilter::Nearest,
            _ => TextureFilter::Linear,
        };
        let key: SamplerKey =
            (image.index(), linear, wrap_u as u8, wrap_v as u8, filter as u8, uv_set, transform.key());
        if let Some(hit) = self.sampled.get(&key) {
            return Ok(hit.clone());
        }
        let decode_key = (image.index(), linear);
        let base_texture = if let Some(decoded) = self.decoded.get(&decode_key) {
            Arc::clone(decoded)
        } else {
            let bytes = read_image_bytes(&image, self.buffers, self.read)?;
            let decoded =
                Arc::new(if linear { Texture::from_encoded_linear(&bytes)? } else { Texture::from_encoded(&bytes)? });
            self.decoded.insert(decode_key, Arc::clone(&decoded));
            decoded
        };
        let mut entry = (*base_texture).clone().with_sampler(wrap_u, wrap_v, filter);
        entry.repeat = transform.scale;
        entry.offset = transform.offset;
        entry.rotation = transform.rotation;
        entry.uv_set = uv_set;
        let entry = Arc::new(entry);
        self.sampled.insert(key, entry.clone());
        Ok(entry)
    }
}

fn map_wrap(mode: gltf::texture::WrappingMode) -> TextureWrap {
    match mode {
        gltf::texture::WrappingMode::ClampToEdge => TextureWrap::ClampToEdge,
        gltf::texture::WrappingMode::MirroredRepeat => TextureWrap::MirroredRepeat,
        gltf::texture::WrappingMode::Repeat => TextureWrap::Repeat,
    }
}

fn read_image_bytes<'a>(
    image: &gltf::Image<'_>,
    buffers: &'a [Cow<'_, [u8]>],
    read: &mut ReadFile<'_>,
) -> Result<Cow<'a, [u8]>> {
    match image.source() {
        gltf::image::Source::View { view, .. } => {
            let buffer = buffers
                .get(view.buffer().index())
                .ok_or_else(|| Error::new(format!("a model image buffer {} is missing", view.buffer().index())))?;
            let start = view.offset();
            let end =
                start.checked_add(view.length()).ok_or_else(|| Error::new("a model image buffer view overflows"))?;
            buffer
                .get(start..end)
                .map(Cow::Borrowed)
                .ok_or_else(|| Error::new("a model image buffer view extends past its buffer"))
        }
        gltf::image::Source::Uri { uri, .. } => read_uri(uri, read).map(Cow::Owned),
    }
}

pub(crate) type UvSets = Vec<u32>;

pub(crate) struct ReadMaterial {
    pub(crate) material: Material,
    pub(crate) uv_sets: UvSets,
    pub(crate) emissive_base: (Vec3, f32),
}

struct Extensions<'a> {
    fields: Option<&'a JsonObject>,
    material: &'a str,
}

impl<'a> Extensions<'a> {
    fn get(&self, name: &'static str) -> Result<Extension<'a>> {
        let what = || format!("a model material {:?}: {name}", self.material);
        let fields = match self.fields.and_then(|fields| fields.get(name)) {
            Some(value) => Some(value.as_object().ok_or_else(|| Error::new(format!("{} must be an object", what())))?),
            None => None,
        };
        Ok(Extension { fields, what: what() })
    }
}

struct Extension<'a> {
    fields: Option<&'a JsonObject>,
    what: String,
}

impl<'a> Extension<'a> {
    fn is_present(&self) -> bool {
        self.fields.is_some()
    }

    fn value(&self, key: &str) -> Option<&'a Value> {
        self.fields?.get(key)
    }

    fn number(&self, key: &str) -> Result<Option<f32>> {
        self.value(key).map(|value| finite_f32(value, &format!("{} {key}", self.what))).transpose()
    }

    fn numbers<const N: usize>(&self, key: &str) -> Result<Option<[f32; N]>> {
        let Some(value) = self.value(key) else {
            return Ok(None);
        };
        let what = format!("{} {key}", self.what);
        let items =
            value.as_array().ok_or_else(|| Error::new(format!("{what} must be an array of {N} finite numbers")))?;
        if items.len() != N {
            return Err(Error::new(format!("{what} must have {N} elements, not {}", items.len())));
        }
        let mut numbers = [0.0; N];
        for (number, item) in numbers.iter_mut().zip(items) {
            *number = finite_f32(item, &what)?;
        }
        Ok(Some(numbers))
    }

    fn color(&self, key: &str) -> Result<Option<Vec3>> {
        Ok(self.numbers(key)?.map(Vec3::from_array))
    }
}

fn finite_f32(value: &serde_json::Value, what: &str) -> Result<f32> {
    let number = value.as_f64().ok_or_else(|| Error::new(format!("{what} must be a finite number")))?;
    let cast = number as f32;
    if !cast.is_finite() {
        return Err(Error::new(format!("{what} must be a finite number, not {number}")));
    }
    Ok(cast)
}

fn texture_transform(extensions: Option<&JsonObject>, material: &str, slot: &str) -> Result<UvTransform> {
    let transform = Extensions { fields: extensions, material }.get("KHR_texture_transform")?;
    let transform =
        Extension { what: format!("a model material {material:?}: {slot} KHR_texture_transform"), ..transform };
    Ok(UvTransform {
        offset: transform.numbers("offset")?.map_or(Vec2::ZERO, Vec2::from_array),
        scale: transform.numbers("scale")?.map_or(Vec2::ONE, Vec2::from_array),
        rotation: transform.number("rotation")?.unwrap_or(0.0),
    })
}

fn map_ref<'a>(
    texture: gltf::Texture<'a>,
    set: u32,
    extensions: Option<&JsonObject>,
    material: &str,
    slot: &str,
) -> Result<MapRef<'a>> {
    let transform = texture_transform(extensions, material, slot)?;
    let moved = extensions.and_then(|ext| ext.get("KHR_texture_transform")?.get("texCoord")?.as_u64());
    Ok(MapRef { texture, transform, set: moved.map_or(set, |set| set as u32) })
}

fn ext_map_ref<'a>(
    document: &'a gltf::Document,
    extensions: &Extensions<'_>,
    ext_name: &'static str,
    slot: &str,
) -> Result<Option<MapRef<'a>>> {
    let extension = extensions.get(ext_name)?;
    let Some(info) = extension.value(slot) else {
        return Ok(None);
    };
    let index = info.get("index").and_then(Value::as_u64).and_then(|index| usize::try_from(index).ok());
    let texture = index
        .and_then(|index| document.textures().nth(index))
        .ok_or_else(|| Error::new(format!("{} {slot} names no texture of the model", extension.what)))?;
    let set = info.get("texCoord").and_then(Value::as_u64).unwrap_or(0) as u32;
    let nested = info.get("extensions").and_then(Value::as_object);
    map_ref(texture, set, nested, extensions.material, slot).map(Some)
}

fn surface_map_ref<'a>(
    document: &'a gltf::Document,
    extensions: &Extensions<'_>,
    (_, extension, slot): (SurfaceMap, &'static str, &str),
) -> Result<Option<MapRef<'a>>> {
    ext_map_ref(document, extensions, extension, slot)
}

pub(crate) fn read_material(
    source: &gltf::Material<'_>,
    cache: &mut TextureCache<'_, '_, '_>,
    has_uv: impl Fn(u32) -> bool,
) -> Result<ReadMaterial> {
    let name = source.name().unwrap_or("");
    let pbr = source.pbr_metallic_roughness();
    let color = pbr
        .base_color_texture()
        .map(|info| map_ref(info.texture(), info.tex_coord(), info.extensions(), name, "baseColorTexture"))
        .transpose()?;
    let roughness = pbr
        .metallic_roughness_texture()
        .map(|info| map_ref(info.texture(), info.tex_coord(), info.extensions(), name, "metallicRoughnessTexture"))
        .transpose()?;
    let normal = source
        .normal_texture()
        .map(|info| map_ref(info.texture(), info.tex_coord(), info.extensions(), name, "normalTexture"))
        .transpose()?;
    let emissive = source
        .emissive_texture()
        .map(|info| map_ref(info.texture(), info.tex_coord(), info.extensions(), name, "emissiveTexture"))
        .transpose()?;
    let occlusion = source
        .occlusion_texture()
        .map(|info| map_ref(info.texture(), info.tex_coord(), info.extensions(), name, "occlusionTexture"))
        .transpose()?;
    let extensions = Extensions { fields: source.extensions(), material: name };
    let document = cache.document;
    let spec_gloss = extensions.get("KHR_materials_pbrSpecularGlossiness")?;
    let color = match color {
        Some(map) => Some(map),
        None if spec_gloss.is_present() => {
            ext_map_ref(document, &extensions, "KHR_materials_pbrSpecularGlossiness", "diffuseTexture")?
        }
        None => None,
    };
    let mut surface = Vec::new();
    for entry in SURFACE_TEXTURES {
        if let Some(map) = surface_map_ref(document, &extensions, entry)? {
            surface.push((entry, map));
        }
    }
    if spec_gloss.is_present()
        && !surface.iter().any(|((kind, _, _), _)| *kind == SurfaceMap::SpecularColor)
        && let Some(sg_map) =
            ext_map_ref(document, &extensions, "KHR_materials_pbrSpecularGlossiness", "specularGlossinessTexture")?
    {
        surface.push((
            (SurfaceMap::SpecularColor, "KHR_materials_pbrSpecularGlossiness", "specularGlossinessTexture"),
            sg_map,
        ));
    }
    let resolve_set = |set: u32| if has_uv(set) { set } else { 0 };
    let mut uv_sets = Vec::new();
    for map in [&color, &roughness, &normal, &emissive, &occlusion]
        .into_iter()
        .flatten()
        .chain(surface.iter().map(|(_, map)| map))
    {
        let set = resolve_set(map.set);
        if !uv_sets.contains(&set) {
            uv_sets.push(set);
        }
    }
    if uv_sets.is_empty() {
        uv_sets.push(0);
    }
    if uv_sets.len() > 2 {
        return Err(Error::new(format!(
            "a model material {name:?} uses {} distinct UV sets ({uv_sets:?}), more than the 2 supported per primitive",
            uv_sets.len()
        )));
    }
    let ignored: Vec<String> = extensions
        .fields
        .into_iter()
        .flat_map(Map::keys)
        .filter(|extension| !SUPPORTED_EXTENSIONS.contains(&extension.as_str()))
        .cloned()
        .collect();
    let mut load = |map: Option<MapRef<'_>>, linear: bool| -> Result<Option<Arc<Texture>>> {
        let Some(map) = map else {
            return Ok(None);
        };
        let set = resolve_set(map.set);
        let uv_set = uv_sets.iter().position(|&candidate| candidate == set).unwrap_or(0) as u8;
        cache.load_texture(map, linear, uv_set).map(Some)
    };
    let texture = load(color, false)?;
    let roughness_map = load(roughness, true)?;
    let normal_map = load(normal, true)?;
    let emissive_map = load(emissive, false)?;
    let ao_map = load(occlusion, true)?;
    let mut surface_maps = Vec::with_capacity(surface.len());
    for ((map, _, _), found) in surface {
        surface_maps.push((map, load(Some(found), map.is_linear())?));
    }
    if !ignored.is_empty() {
        cache.warn(format!("material {name:?} ignores {}", ignored.join(", ")));
    }
    let emissive_factor = Vec3::from_array(source.emissive_factor());
    let mut material = Material {
        color: Vec4::from_array(pbr.base_color_factor()),
        metalness: pbr.metallic_factor(),
        roughness: pbr.roughness_factor().max(0.04),
        emissive: emissive_factor,
        double_sided: source.double_sided(),
        alpha_mode: match source.alpha_mode() {
            gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
            gltf::material::AlphaMode::Mask => AlphaMode::Mask { cutoff: source.alpha_cutoff().unwrap_or(0.5) },
            gltf::material::AlphaMode::Blend => AlphaMode::Blend,
        },
        metalness_from_roughness: roughness_map.is_some(),
        texture,
        emissive_map,
        normal_map,
        roughness_map,
        normal_scale: source.normal_texture().map_or(1.0, |info| info.scale()),
        ao_map,
        ao_strength: source.occlusion_texture().map_or(1.0, |info| info.strength().clamp(0.0, 1.0)),
        ..Material::default()
    };
    let emissive_strength = apply_extensions(&mut material, &extensions)?;
    for (map, texture) in surface_maps {
        material.set_surface_map(map, texture);
    }
    // why: KHR_materials_clearcoat leaves the coat smooth unless it has a normal texture of its own
    material.smooth_clearcoat = material.clearcoat > 0.0
        && material.normal_map.is_some()
        && material.surface_map(SurfaceMap::ClearcoatNormal).is_none();
    material.check().map_err(|error| Error::new(format!("a model material {name:?}: {}", error.message())))?;
    Ok(ReadMaterial { material, uv_sets, emissive_base: (emissive_factor, emissive_strength) })
}

fn apply_extensions(material: &mut Material, extensions: &Extensions<'_>) -> Result<f32> {
    material.unlit = extensions.get("KHR_materials_unlit")?.is_present();
    let emissive_strength =
        extensions.get("KHR_materials_emissive_strength")?.number("emissiveStrength")?.unwrap_or(1.0).max(0.0);
    material.emissive *= emissive_strength;
    material.ior = extensions.get("KHR_materials_ior")?.number("ior")?.unwrap_or(DEFAULT_IOR);
    material.transmission = extensions.get("KHR_materials_transmission")?.number("transmissionFactor")?.unwrap_or(0.0);
    material.dispersion = extensions.get("KHR_materials_dispersion")?.number("dispersion")?.unwrap_or(0.0);

    let volume = extensions.get("KHR_materials_volume")?;
    material.thickness = volume.number("thicknessFactor")?.unwrap_or(0.0);
    material.attenuation_color = volume.color("attenuationColor")?.unwrap_or(Vec3::ONE);
    material.attenuation_distance = volume.number("attenuationDistance")?.unwrap_or(f32::INFINITY);

    let specular = extensions.get("KHR_materials_specular")?;
    material.specular = specular.number("specularFactor")?.unwrap_or(1.0);
    material.specular_color = specular.color("specularColorFactor")?.unwrap_or(Vec3::ONE);

    let clearcoat = extensions.get("KHR_materials_clearcoat")?;
    if clearcoat.is_present() {
        material.clearcoat = clearcoat.number("clearcoatFactor")?.unwrap_or(0.0);
        material.clearcoat_roughness = clearcoat.number("clearcoatRoughnessFactor")?.unwrap_or(0.0);
        let normal = clearcoat.value("clearcoatNormalTexture").and_then(|info| info.get("scale")?.as_f64());
        material.clearcoat_normal_scale = normal.unwrap_or(1.0) as f32;
    }

    let sheen = extensions.get("KHR_materials_sheen")?;
    if sheen.is_present() {
        material.sheen_color = sheen.color("sheenColorFactor")?.unwrap_or(Vec3::ZERO);
        material.sheen_roughness = sheen.number("sheenRoughnessFactor")?.unwrap_or(0.0);
        material.sheen = if material.sheen_color.max_element() > 0.0 { 1.0 } else { 0.0 };
    }

    let anisotropy = extensions.get("KHR_materials_anisotropy")?;
    if anisotropy.is_present() {
        material.anisotropy = anisotropy.number("anisotropyStrength")?.unwrap_or(0.0);
        material.anisotropy_rotation = anisotropy.number("anisotropyRotation")?.unwrap_or(0.0);
        material.uv_anisotropy = material.anisotropy > 0.0;
    }

    let iridescence = extensions.get("KHR_materials_iridescence")?;
    if iridescence.is_present() {
        material.iridescence = iridescence.number("iridescenceFactor")?.unwrap_or(0.0);
        material.iridescence_ior = iridescence.number("iridescenceIor")?.unwrap_or(1.3);
        material.iridescence_thickness = iridescence.number("iridescenceThicknessMaximum")?.unwrap_or(400.0);
        material.iridescence_thickness_min = iridescence.number("iridescenceThicknessMinimum")?.unwrap_or(100.0);
    }

    let spec_gloss = extensions.get("KHR_materials_pbrSpecularGlossiness")?;
    if spec_gloss.is_present() {
        if let Some(diffuse) = spec_gloss.numbers::<4>("diffuseFactor")? {
            material.color = Vec4::from_array(diffuse);
        }
        let sg_specular = spec_gloss.color("specularFactor")?.unwrap_or(Vec3::ONE);
        let glossiness = spec_gloss.number("glossinessFactor")?.unwrap_or(1.0).clamp(0.0, 1.0);
        material.specular_color = sg_specular;
        material.roughness = (1.0 - glossiness).max(0.04);
        let dielectric_f0 = 0.04;
        let max_spec = sg_specular.max_element().clamp(0.0, 1.0);
        let max_diff = material.color.truncate().max_element().clamp(0.0, 1.0);
        material.metalness = if max_spec <= dielectric_f0 {
            0.0
        } else {
            ((max_spec - dielectric_f0) / (max_spec + max_diff).max(1e-6)).clamp(0.0, 1.0)
        };
    }
    Ok(emissive_strength)
}
