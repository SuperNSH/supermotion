#![cfg(feature = "gpu")]

use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};
use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder, codecs::png::PngEncoder};
use moxcms::ColorProfile;
use supermotion_3d::{
    EnvMap, Environment, Image, Material, Object, Result, Scene, Texture, ToneMapping, gpu::render_gpu, primitive,
    render,
};

const SIDE: u32 = 16;
const SRGB_RED: [u8; 3] = [220, 40, 40];
const SRGB_RED_IN_P3: [u8; 3] = [202, 59, 51];

fn pixels(rgb: [u8; 3]) -> Vec<u8> {
    rgb.repeat((SIDE * SIDE) as usize)
}

fn encode(mut encoder: impl ImageEncoder, rgb: [u8; 3], profile: Option<&ColorProfile>) {
    if let Some(profile) = profile {
        encoder.set_icc_profile(profile.encode().expect("a profile")).expect("takes a profile");
    }
    encoder.write_image(&pixels(rgb), SIDE, SIDE, ExtendedColorType::Rgb8).expect("encodes");
}

fn png(rgb: [u8; 3], profile: Option<&ColorProfile>) -> Vec<u8> {
    let mut bytes = Vec::new();
    encode(PngEncoder::new(&mut bytes), rgb, profile);
    bytes
}

fn jpeg(rgb: [u8; 3], profile: Option<&ColorProfile>) -> Vec<u8> {
    let mut bytes = Vec::new();
    encode(JpegEncoder::new_with_quality(&mut bytes, 100), rgb, profile);
    bytes
}

fn webp(rgb: [u8; 3], profile: &ColorProfile) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = image_webp::WebPEncoder::new(&mut bytes);
    encoder.set_icc_profile(profile.encode().expect("a profile"));
    encoder.encode(&pixels(rgb), SIDE, SIDE, image_webp::ColorType::Rgb8).expect("encodes");
    bytes
}

fn wall(texture: Texture) -> Result<Scene> {
    let mut material = Material::default();
    material.unlit = true;
    material.texture = Some(Arc::new(texture));
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.objects = vec![Object::Mesh {
        mesh: Arc::new(primitive("plane", &[20.0, 20.0])?),
        matrix: Mat4::from_translation(Vec3::ZERO),
        material,
    }];
    Ok(scene)
}

fn center(image: &Image) -> [u8; 3] {
    let at = ((image.height / 2 * image.width + image.width / 2) * 4) as usize;
    [image.rgba[at], image.rgba[at + 1], image.rgba[at + 2]]
}

fn close(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

// why: Dx12's software adapter hangs, and Mesa's crashes, when test threads open and drop devices concurrently.
fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
    static SHARED: std::sync::OnceLock<Option<(wgpu::Device, wgpu::Queue)>> = std::sync::OnceLock::new();
    SHARED.get_or_init(open_device).clone()
}

fn open_device() -> Option<(wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        if cfg!(target_os = "macos") {
            panic!("a Mac has a Metal adapter");
        }
        return None;
    };
    let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
    let descriptor = wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() };
    Some(pollster::block_on(adapter.request_device(&descriptor)).expect("the adapter opens a device"))
}

#[test]
fn a_display_p3_colour_map_is_drawn_as_its_srgb_colour_on_the_cpu_and_the_gpu() -> Result<()> {
    let p3 = ColorProfile::new_display_p3();
    let gpu = device();
    for (name, bytes, tolerance) in [
        ("PNG", png(SRGB_RED_IN_P3, Some(&p3)), 1),
        ("JPEG", jpeg(SRGB_RED_IN_P3, Some(&p3)), 4),
        ("WebP", webp(SRGB_RED_IN_P3, &p3), 1),
    ] {
        let scene = wall(Texture::from_encoded(&bytes)?)?;
        let shown = center(&render(&scene, 32, 32, 1)?);
        assert!(close(shown, SRGB_RED, tolerance), "{name} on the CPU: {shown:?}");
        if let Some((device, queue)) = &gpu {
            let shown = center(&render_gpu(device, queue, &scene, 32, 32)?.read(device, queue)?);
            assert!(close(shown, SRGB_RED, tolerance), "{name} on the GPU: {shown:?}");
        }
    }
    Ok(())
}

#[test]
fn a_data_map_keeps_its_stored_numbers_whatever_its_profile() -> Result<()> {
    let stored = [128, 64, 250];
    let bytes = png(stored, Some(&ColorProfile::new_display_p3()));
    let expected = Vec4::new(128.0 / 255.0, 64.0 / 255.0, 250.0 / 255.0, 1.0);
    assert_eq!(Texture::from_encoded_linear(&bytes)?.texels()[0], expected);
    assert_eq!(Texture::from_encoded(&bytes)?.as_linear_data().texels()[0], expected);
    Ok(())
}

#[test]
fn an_environment_picture_with_a_profile_is_read_as_srgb() -> Result<()> {
    let tagged = EnvMap::from_encoded(&png(SRGB_RED_IN_P3, Some(&ColorProfile::new_display_p3())))?;
    let plain = EnvMap::from_encoded(&png(SRGB_RED, None))?;
    assert!(tagged.texels[0].abs_diff_eq(plain.texels[0], 0.01), "{} {}", tagged.texels[0], plain.texels[0]);
    Ok(())
}

#[test]
fn srgb_and_mismatched_profiles_change_no_texel_and_a_gray_profile_is_followed() -> Result<()> {
    let stored = [13, 137, 201];
    let plain = Texture::from_encoded(&png(stored, None))?;
    let tagged = Texture::from_encoded(&png(stored, Some(&ColorProfile::new_srgb())))?;
    assert_eq!(plain.texels(), tagged.texels());
    let mismatched = Texture::from_encoded(&png(stored, Some(&ColorProfile::new_gray_with_gamma(1.0))))?;
    assert_eq!(plain.texels(), mismatched.texels(), "a gray profile says nothing about colour pixels");

    let mut bytes = Vec::new();
    let mut encoder = PngEncoder::new(&mut bytes);
    let linear_gray = ColorProfile::new_gray_with_gamma(1.0).encode().expect("a profile");
    encoder.set_icc_profile(linear_gray).expect("takes a profile");
    encoder.write_image(&vec![128; (SIDE * SIDE) as usize], SIDE, SIDE, ExtendedColorType::L8).expect("encodes");
    let gray = Texture::from_encoded(&bytes)?.texels()[0];
    assert!(gray.truncate().abs_diff_eq(Vec3::splat(128.0 / 255.0), 0.01), "{gray}");
    Ok(())
}
