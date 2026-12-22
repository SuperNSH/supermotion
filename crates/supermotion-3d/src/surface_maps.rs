use std::sync::Arc;

use crate::error::{Error, Result};
use crate::scene::Texture;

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
}

#[derive(Clone, Debug, Default)]
pub struct SurfaceMaps([Option<Arc<Texture>>; SurfaceMap::COUNT]);

impl SurfaceMaps {
    pub fn get(&self, map: SurfaceMap) -> Option<&Arc<Texture>> {
        self.0[map as usize].as_ref()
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
                let what = format!("material {}", map.prop());
                texture.check(&what)?;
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
