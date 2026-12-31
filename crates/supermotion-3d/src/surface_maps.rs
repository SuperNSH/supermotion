use std::sync::Arc;

use glam::Vec3;

use crate::error::{Error, Result};
use crate::scene::{Texture, TextureWrap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceMap {
    Clearcoat,
    ClearcoatRoughness,
    ClearcoatNormal,
    SheenColor,
    SheenRoughness,
    Iridescence,
    IridescenceThickness,
    Anisotropy,
    Transmission,
    Thickness,
    Specular,
    SpecularColor,
}

impl SurfaceMap {
    pub const COUNT: usize = 12;
    pub const ALL: [Self; Self::COUNT] = [
        Self::Clearcoat,
        Self::ClearcoatRoughness,
        Self::ClearcoatNormal,
        Self::SheenColor,
        Self::SheenRoughness,
        Self::Iridescence,
        Self::IridescenceThickness,
        Self::Anisotropy,
        Self::Transmission,
        Self::Thickness,
        Self::Specular,
        Self::SpecularColor,
    ];

    pub fn is_linear(self) -> bool {
        !matches!(self, Self::SheenColor | Self::SpecularColor)
    }

    pub fn prop(self) -> &'static str {
        match self {
            Self::Clearcoat => "clearcoatMap",
            Self::ClearcoatRoughness => "clearcoatRoughnessMap",
            Self::ClearcoatNormal => "clearcoatNormalMap",
            Self::SheenColor => "sheenColorMap",
            Self::SheenRoughness => "sheenRoughnessMap",
            Self::Iridescence => "iridescenceMap",
            Self::IridescenceThickness => "iridescenceThicknessMap",
            Self::Anisotropy => "anisotropyMap",
            Self::Transmission => "transmissionMap",
            Self::Thickness => "thicknessMap",
            Self::Specular => "specularMap",
            Self::SpecularColor => "specularColorMap",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Clearcoat => "material clearcoatMap",
            Self::ClearcoatRoughness => "material clearcoatRoughnessMap",
            Self::ClearcoatNormal => "material clearcoatNormalMap",
            Self::SheenColor => "material sheenColorMap",
            Self::SheenRoughness => "material sheenRoughnessMap",
            Self::Iridescence => "material iridescenceMap",
            Self::IridescenceThickness => "material iridescenceThicknessMap",
            Self::Anisotropy => "material anisotropyMap",
            Self::Transmission => "material transmissionMap",
            Self::Thickness => "material thicknessMap",
            Self::Specular => "material specularMap",
            Self::SpecularColor => "material specularColorMap",
        }
    }
}

pub(crate) fn texture_digest(texture: &Texture, purpose: &str, amount: f32) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(purpose.as_bytes());
    for value in [
        texture.width,
        texture.height,
        texture.wrap_u as u32,
        texture.wrap_v as u32,
        texture.filter as u32,
        u32::from(texture.use_mipmaps()),
        u32::from(texture.effective_anisotropy()),
    ] {
        hasher.update(&value.to_le_bytes());
    }
    let [repeat_u, repeat_v] = texture.repeat.to_array();
    let [offset_u, offset_v] = texture.offset.to_array();
    for value in [amount, repeat_u, repeat_v, offset_u, offset_v, texture.rotation, f32::from(texture.uv_set)] {
        hasher.update(&value.to_bits().to_le_bytes());
    }
    hasher.update(&texture.pixel_digest());
    *hasher.finalize().as_bytes()
}

pub(crate) fn variant_key(texture: &Texture, as_linear: bool) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"variant");
    for value in [
        u32::from(as_linear),
        u32::from(texture.linear),
        texture.width,
        texture.height,
        u32::from(texture.has_alpha),
        texture.wrap_u as u32,
        texture.wrap_v as u32,
        texture.filter as u32,
        u32::from(texture.uv_set),
        u32::from(texture.flip_y),
        u32::from(texture.anisotropy),
        texture.mipmaps.map_or(2, u32::from),
    ] {
        hasher.update(&value.to_le_bytes());
    }
    let [repeat_u, repeat_v] = texture.repeat.to_array();
    let [offset_u, offset_v] = texture.offset.to_array();
    for value in [repeat_u, repeat_v, offset_u, offset_v, texture.rotation] {
        hasher.update(&value.to_bits().to_le_bytes());
    }
    hasher.update(&texture.pixel_digest());
    *hasher.finalize().as_bytes()
}

pub(crate) fn normal_from_height(heights: &Texture, scale: f32) -> Result<Texture> {
    let (width, height) = (heights.width as usize, heights.height as usize);
    let beside = |at: usize, step: isize, size: usize, wrap: TextureWrap| {
        let next = at as isize + step;
        match wrap {
            TextureWrap::Repeat => next.rem_euclid(size as isize) as usize,
            TextureWrap::ClampToEdge | TextureWrap::MirroredRepeat => next.clamp(0, size as isize - 1) as usize,
        }
    };
    let level = |x: usize, y: usize| {
        let index = y * width + x;
        heights.raw_rgba8.as_deref().map_or_else(|| heights.texels()[index].x, |raw| f32::from(raw[index * 4]) / 255.0)
    };
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let (above, below) = (beside(y, -1, height, heights.wrap_v), beside(y, 1, height, heights.wrap_v));
        for x in 0..width {
            let (left, right) = (beside(x, -1, width, heights.wrap_u), beside(x, 1, width, heights.wrap_u));
            let slope = Vec3::new(level(left, y) - level(right, y), level(x, below) - level(x, above), 0.0);
            let normal = (slope * (scale / 2.0) + Vec3::Z).normalize();
            let [r, g, b] = (normal * 0.5 + 0.5).to_array().map(|axis| (axis * 255.0).round() as u8);
            rgba.extend([r, g, b, 255]);
        }
    }
    let mut map = Texture::from_linear_rgba8_owned(heights.width, heights.height, rgba)?
        .with_repeat(heights.repeat)
        .with_sampler(heights.wrap_u, heights.wrap_v, heights.filter)
        .with_offset(heights.offset)
        .with_rotation(heights.rotation);
    map.uv_set = heights.uv_set;
    map.mipmaps = heights.mipmaps;
    map.anisotropy = heights.anisotropy;
    Ok(map)
}

#[derive(Clone, Debug, Default)]
pub struct SurfaceMaps([Option<Arc<Texture>>; SurfaceMap::COUNT]);

impl SurfaceMaps {
    pub fn get(&self, map: SurfaceMap) -> Option<&Arc<Texture>> {
        self.0[map as usize].as_ref()
    }

    pub(crate) fn get_mut(&mut self, map: SurfaceMap) -> Option<&mut Arc<Texture>> {
        self.0[map as usize].as_mut()
    }

    pub fn set(&mut self, map: SurfaceMap, texture: Option<Arc<Texture>>) {
        self.0[map as usize] = texture;
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(Option::is_none)
    }

    pub(crate) fn check(&self) -> Result<()> {
        for map in SurfaceMap::ALL {
            if let Some(texture) = self.get(map) {
                let what = map.label();
                texture.check(what)?;
                if texture.linear != map.is_linear() {
                    return Err(Error::new(format!("{what} was decoded in the wrong colour space")));
                }
            }
        }
        Ok(())
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn slots(&self) -> &[Option<Arc<Texture>>; SurfaceMap::COUNT] {
        &self.0
    }
}
