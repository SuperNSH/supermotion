use nsh_core::{
    BackdropMaterial, Filter, GlassEffect, MacOsBackdropMaterial, MacOsBackdropState, ViewStyle, geometry::Points,
};

use crate::display::Rgba;

const GLASS_TINT_SHARE: f32 = 0.7;
const WINDOW_BLUR: f32 = 20.0;
const VIBRANT: f32 = 1.8;

#[derive(Debug, PartialEq)]
pub(crate) struct Material {
    pub(crate) backdrop: Vec<Filter>,
    pub(crate) tint: Rgba,
    pub(crate) rim: Option<Rgba>,
}

impl Material {
    pub(crate) fn of(style: &ViewStyle) -> Option<Self> {
        if let Some(glass) = glass(style) {
            return Some(glass);
        }
        if let Some(backdrop) = style.macos_backdrop {
            let saturation = if backdrop.state == MacOsBackdropState::Inactive { 1.0 } else { VIBRANT };
            return Some(Self {
                backdrop: vec![Filter::Blur(Points(WINDOW_BLUR)), Filter::Saturate(saturation)],
                tint: macos_tint(backdrop.material),
                rim: None,
            });
        }
        if style.windows_backdrop.is_some() {
            return Some(Self {
                backdrop: vec![Filter::Blur(Points(WINDOW_BLUR))],
                tint: Rgba::TRANSPARENT,
                rim: None,
            });
        }
        let tint = ios_tint(style.backdrop_material)?;
        let effects = style.effects.as_deref()?;
        // why: iOS draws a masked backdrop filter without its material, and a material without a filter not at all.
        if effects.backdrop_filters.is_empty() || !effects.mask_images.is_empty() {
            return None;
        }
        let mut backdrop = effects.backdrop_filters.clone();
        backdrop.push(Filter::Saturate(VIBRANT));
        Some(Self { backdrop, tint, rim: None })
    }
}

fn glass(style: &ViewStyle) -> Option<Material> {
    let (blur, saturation, tint, rim) = match style.glass_effect {
        GlassEffect::None => return None,
        GlassEffect::Regular => (8.0, 1.5, Rgba::new(255, 255, 255, 71), Rgba::new(255, 255, 255, 115)),
        GlassEffect::Clear => (2.0, 1.15, Rgba::new(255, 255, 255, 20), Rgba::new(255, 255, 255, 89)),
    };
    let tint = style.glass_tint_color.map_or(tint, |color| {
        let color = Rgba::from_color(color);
        Rgba { a: (f32::from(color.a) * GLASS_TINT_SHARE).round() as u8, ..color }
    });
    Some(Material { backdrop: vec![Filter::Blur(Points(blur)), Filter::Saturate(saturation)], tint, rim: Some(rim) })
}

fn ios_tint(material: BackdropMaterial) -> Option<Rgba> {
    let alpha = match material {
        BackdropMaterial::UltraThin => return None,
        BackdropMaterial::Thin => 89,
        BackdropMaterial::Regular => 128,
        BackdropMaterial::Thick => 173,
        BackdropMaterial::Chrome => 191,
    };
    Some(Rgba::new(250, 250, 250, alpha))
}

fn macos_tint(material: MacOsBackdropMaterial) -> Rgba {
    use MacOsBackdropMaterial as M;
    match material {
        M::Titlebar | M::HeaderView | M::ToolTip => Rgba::new(246, 246, 246, 210),
        M::Selection => Rgba::new(0, 99, 225, 204),
        M::Menu => Rgba::new(246, 246, 246, 179),
        M::Popover => Rgba::new(246, 246, 246, 166),
        M::Sidebar => Rgba::new(236, 236, 236, 153),
        M::Sheet => Rgba::new(240, 240, 240, 204),
        M::WindowBackground => Rgba::new(236, 236, 236, 245),
        M::HudWindow => Rgba::new(30, 30, 30, 166),
        M::FullScreenUI => Rgba::new(230, 230, 230, 140),
        M::ContentBackground => Rgba::new(255, 255, 255, 245),
        M::UnderWindowBackground => Rgba::new(220, 220, 220, 191),
        M::UnderPageBackground => Rgba::new(150, 150, 150, 230),
    }
}
