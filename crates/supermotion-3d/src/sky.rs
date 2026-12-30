use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::Vec3;

use crate::env_map::{EnvMap, direction};
use crate::error::Result;

pub(crate) const WIDTH: u32 = 512;
pub(crate) const HEIGHT: u32 = 256;
const RADIANCE_PER_KCD: f32 = 0.05;
pub(crate) const DISC_RADIANCE: f32 = 50.0;
pub(crate) const DISC_INNER_DEGREES: f32 = 1.5;
pub(crate) const DISC_OUTER_DEGREES: f32 = 2.5;
const RGB_WAVELENGTHS_UM: Vec3 = Vec3::new(0.68, 0.55, 0.44);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SunDisc {
    pub(crate) direction: Vec3,
    pub(crate) radiance: Vec3,
    pub(crate) inner_cos: f32,
    pub(crate) outer_cos: f32,
}

impl SunDisc {
    pub(crate) fn radiance_in(self, direction: Vec3, roughness: f32) -> Vec3 {
        let r = roughness.clamp(0.0, 1.0);
        let r2 = r * r;
        if r2 <= 1e-4 {
            return self.radiance * smoothstep(self.outer_cos, self.inner_cos, direction.dot(self.direction));
        }
        let outer_angle = self.outer_cos.clamp(-1.0, 1.0).acos();
        let inner_angle = self.inner_cos.clamp(-1.0, 1.0).acos();
        let spread = r2 * 0.65;
        let wide_outer = (outer_angle + spread).min(PI);
        let wide_inner = (inner_angle - spread * 0.25).max(0.0);
        let lobe = smoothstep(wide_outer.cos(), wide_inner.cos(), direction.dot(self.direction));
        let energy = (1.0 - self.outer_cos) / (1.0 - wide_outer.cos()).max(1e-6);
        self.radiance * lobe * energy.min(1.0)
    }
}

#[cfg(any(feature = "gpu", test))]
pub(crate) fn pack_rgb9e5(rgb: Vec3) -> u32 {
    const N: i32 = 9;
    const B: i32 = 15;
    const MAX_VAL: f32 = ((1 << N) - 1) as f32 / (1 << N) as f32 * (1u32 << (31 - B)) as f32;
    let r = rgb.x.clamp(0.0, MAX_VAL);
    let g = rgb.y.clamp(0.0, MAX_VAL);
    let b = rgb.z.clamp(0.0, MAX_VAL);
    let max_c = r.max(g).max(b);
    if max_c <= 0.0 {
        return 0;
    }
    let exp_shared = (max_c.log2().floor() as i32 + B + 1).clamp(0, 31);
    let denom = 2.0f32.powi(exp_shared - B - N);
    let max_m = (max_c / denom + 0.5).floor() as i32;
    let exp_shared = if max_m == (1 << N) { (exp_shared + 1).min(31) } else { exp_shared };
    let denom = 2.0f32.powi(exp_shared - B - N);
    let rm = ((r / denom + 0.5).floor() as u32).min(511);
    let gm = ((g / denom + 0.5).floor() as u32).min(511);
    let bm = ((b / denom + 0.5).floor() as u32).min(511);
    rm | (gm << 9) | (bm << 18) | ((exp_shared as u32) << 27)
}

pub(crate) struct Sky {
    pub sun_elevation: f32,
    pub sun_azimuth: f32,
    pub turbidity: f32,
}

impl Sky {
    pub(crate) fn key(&self) -> String {
        format!(
            "sky:{:08x}:{:08x}:{:08x}",
            self.sun_elevation.to_bits(),
            self.sun_azimuth.to_bits(),
            self.turbidity.to_bits()
        )
    }

    pub(crate) fn sun_disc(&self) -> SunDisc {
        let elevation = self.sun_elevation.to_radians();
        let azimuth = self.sun_azimuth.to_radians();
        SunDisc {
            direction: sun_direction(elevation, azimuth),
            radiance: transmittance(self.turbidity, self.sun_elevation) * DISC_RADIANCE,
            inner_cos: DISC_INNER_DEGREES.to_radians().cos(),
            outer_cos: DISC_OUTER_DEGREES.to_radians().cos(),
        }
    }

    pub(crate) fn map(&self) -> Result<EnvMap> {
        let dome = Preetham::new(self.turbidity, FRAC_PI_2 - self.sun_elevation.max(0.0).to_radians());
        let elevation = self.sun_elevation.to_radians();
        let azimuth = self.sun_azimuth.to_radians();
        let sun_disc = self.sun_disc();
        let model_sun = sun_direction(elevation.max(0.0), azimuth);
        let twilight = 0.01 + 0.99 * smoothstep(-6.0, 0.0, self.sun_elevation);
        let mut texels = Vec::with_capacity((WIDTH * HEIGHT) as usize);
        let mut horizon: Option<Vec<Vec3>> = None;
        for row in 0..HEIGHT {
            let v = (row as f32 + 0.5) / HEIGHT as f32;
            let (sin_theta, cos_theta) = (v * PI).sin_cos();
            let ground = 1.0 - 0.8 * (-cos_theta * 8.0).clamp(0.0, 1.0);
            let scale = twilight * ground;
            if cos_theta < 0.0 {
                let cached = horizon.get_or_insert_with(|| {
                    let horizon_terms = dome.horizon_terms(0.01);
                    (0..WIDTH)
                        .map(|column| {
                            let phi = ((column as f32 + 0.5) / WIDTH as f32 - 0.5) * TAU;
                            let (sin_phi, cos_phi) = phi.sin_cos();
                            let above = Vec3::new(sin_theta * cos_phi, 0.0, sin_theta * sin_phi).normalize_or(Vec3::X);
                            dome.radiance_with(above, model_sun, horizon_terms)
                        })
                        .collect()
                });
                for &radiance in cached.iter() {
                    texels.push(radiance * scale);
                }
            } else {
                let horizon_terms = dome.horizon_terms(cos_theta.max(0.01));
                for column in 0..WIDTH {
                    let view = direction((column as f32 + 0.5) / WIDTH as f32, v);
                    let above = Vec3::new(view.x, view.y, view.z).normalize_or(Vec3::X);
                    let radiance = dome.radiance_with(above, model_sun, horizon_terms) * scale;
                    texels.push(radiance);
                }
            }
        }
        EnvMap::from_texels_with_sun_disc(WIDTH, HEIGHT, texels, Some(sun_disc))
    }
}

pub(crate) fn sun_direction(elevation: f32, azimuth: f32) -> Vec3 {
    let (up, level) = elevation.sin_cos();
    let (x, z) = azimuth.sin_cos();
    Vec3::new(level * x, up, level * z)
}

pub(crate) fn smoothstep(from: f32, to: f32, value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn transmittance(turbidity: f32, sun_elevation_degrees: f32) -> Vec3 {
    let zenith = 90.0 - sun_elevation_degrees.max(0.0);
    let air_mass = 1.0 / (zenith.to_radians().cos() + 0.50572 * (96.07995 - zenith).powf(-1.6364));
    let haze = 0.04608 * turbidity - 0.04586;
    let depth = |wavelength: f32| 0.008735 * wavelength.powf(-4.08) + haze * wavelength.powf(-1.3);
    let [r, g, b] = RGB_WAVELENGTHS_UM.to_array().map(|wavelength| (-depth(wavelength) * air_mass).exp());
    Vec3::new(r, g, b) * smoothstep(-0.5, 0.5, sun_elevation_degrees)
}

struct Perez([f32; 5]);

impl Perez {
    fn horizon_term(&self, cos_view: f32) -> f32 {
        let [a, b, ..] = self.0;
        1.0 + a * (b / cos_view).exp()
    }

    fn at_with(&self, horizon: f32, sun_angle: f32, cos_sun_sq: f32) -> f32 {
        let [_, _, c, d, e] = self.0;
        horizon * (1.0 + c * (d * sun_angle).exp() + e * cos_sun_sq)
    }

    fn at(&self, cos_view: f32, sun_angle: f32) -> f32 {
        let cos_sun = sun_angle.cos();
        self.at_with(self.horizon_term(cos_view), sun_angle, cos_sun * cos_sun)
    }
}

struct Preetham {
    distributions: [Perez; 3],
    zenith_over_reference: [f32; 3],
}

impl Preetham {
    fn new(t: f32, sun_zenith: f32) -> Self {
        let distributions = [
            Perez([
                0.1787 * t - 1.4630,
                -0.3554 * t + 0.4275,
                -0.0227 * t + 5.3251,
                0.1206 * t - 2.5771,
                -0.0670 * t + 0.3703,
            ]),
            Perez([
                -0.0193 * t - 0.2592,
                -0.0665 * t + 0.0008,
                -0.0004 * t + 0.2125,
                -0.0641 * t - 0.8989,
                -0.0033 * t + 0.0452,
            ]),
            Perez([
                -0.0167 * t - 0.2608,
                -0.0950 * t + 0.0092,
                -0.0079 * t + 0.2102,
                -0.0441 * t - 1.6537,
                -0.0109 * t + 0.0529,
            ]),
        ];
        let chi = (4.0 / 9.0 - t / 120.0) * (PI - 2.0 * sun_zenith);
        let luminance = (4.0453 * t - 4.9710) * chi.tan() - 0.2155 * t + 2.4192;
        let s = sun_zenith;
        let powers = [s * s * s, s * s, s, 1.0];
        let chromaticity = |rows: [[f32; 4]; 3]| {
            let [squared, linear, constant] = rows.map(|row| row.iter().zip(powers).map(|(k, p)| k * p).sum::<f32>());
            t * t * squared + t * linear + constant
        };
        let x = chromaticity([
            [0.00166, -0.00375, 0.00209, 0.0],
            [-0.02903, 0.06377, -0.03202, 0.00394],
            [0.11693, -0.21196, 0.06052, 0.25886],
        ]);
        let y = chromaticity([
            [0.00275, -0.00610, 0.00317, 0.0],
            [-0.04214, 0.08970, -0.04153, 0.00516],
            [0.15346, -0.26756, 0.06670, 0.26688],
        ]);
        let zenith = [luminance, x, y];
        let zenith_over_reference = std::array::from_fn(|i| zenith[i] / distributions[i].at(1.0, sun_zenith));
        Self { distributions, zenith_over_reference }
    }

    fn horizon_terms(&self, cos_view: f32) -> [f32; 3] {
        std::array::from_fn(|i| self.distributions[i].horizon_term(cos_view))
    }

    fn radiance_with(&self, view: Vec3, sun: Vec3, horizon_terms: [f32; 3]) -> Vec3 {
        let cos_sun = view.dot(sun).clamp(-1.0, 1.0);
        let sun_angle = cos_sun.acos();
        let cos_sun_sq = cos_sun * cos_sun;
        let [luminance, x, y] = std::array::from_fn(|i| {
            self.zenith_over_reference[i] * self.distributions[i].at_with(horizon_terms[i], sun_angle, cos_sun_sq)
        });
        let luminance = luminance.max(0.0) * RADIANCE_PER_KCD;
        let (big_x, big_z) = (luminance * x / y, luminance * (1.0 - x - y) / y);
        Vec3::new(
            3.2406 * big_x - 1.5372 * luminance - 0.4986 * big_z,
            -0.9689 * big_x + 1.8758 * luminance + 0.0415 * big_z,
            0.0557 * big_x - 0.2040 * luminance + 1.0570 * big_z,
        )
        .max(Vec3::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack_rgb9e5(packed: u32) -> Vec3 {
        if packed == 0 {
            return Vec3::ZERO;
        }
        let e = ((packed >> 27) as i32) - 24;
        let scale = 2.0f32.powi(e);
        Vec3::new((packed & 0x1ff) as f32, ((packed >> 9) & 0x1ff) as f32, ((packed >> 18) & 0x1ff) as f32) * scale
    }

    #[test]
    fn analytic_sun_disc_renders_crisp_center_and_packs_rgb9e5() {
        let sky = Sky { sun_elevation: 35.0, sun_azimuth: 45.0, turbidity: 3.0 };
        let disc = sky.sun_disc();
        assert!((disc.radiance_in(disc.direction, 0.0) - disc.radiance).length() < 1e-4);
        assert_eq!(disc.radiance_in(-disc.direction, 0.0), Vec3::ZERO);
        let packed = pack_rgb9e5(disc.radiance);
        let unpacked = unpack_rgb9e5(packed);
        assert!((unpacked - disc.radiance).length() / disc.radiance.length() < 0.01);
        let map = sky.map().expect("sky map");
        assert_eq!(map.sun_disc(), Some(disc));
        let sampled = map.sample(disc.direction, 0.0);
        assert!(sampled.x > disc.radiance.x);
    }
}
