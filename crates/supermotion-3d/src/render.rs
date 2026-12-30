#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::f32::consts::TAU;
use std::sync::{Arc, OnceLock};

use glam::{Mat3, Mat4, Vec2, Vec3, Vec4};

use crate::contact::{Contact, ContactMap};
use crate::data::{self, SideOutput, SideSurface, data_scene, object_id};
use crate::env_map::EnvMap;
use crate::equirect;
use crate::error::{Error, Result};
use crate::lens::Bent;
use crate::parallel;
use crate::path::{self, Lens, Tracer};
use crate::raster::{
    self, DepthRange, Drawing, FocusLens, Overlay, Pass, ReflectorTarget, Screen, SideSample, TILE, Tile, TileBuffers,
    TileSamples, View, WVertex,
};
use crate::rays::Beam;
use crate::refraction::{Mip, Refraction};
use crate::scene::{
    AlphaMode, Blending, Bloom, Camera, DEFAULT_DOF_SAMPLES, Dof, Environment, Fog, LensBend, Light, LightKind,
    MAX_LIGHTS, Material, Mesh, Object, Output, OutputColorSpace, PathTrace, PostFx, Scene, ShadowMapType, Ssao,
    Texture, ToneMapping, check_clip_plane, check_contact_shadows, check_lights, check_points, check_reflector,
    check_sprite, check_transform, linear_to_srgb,
};
use crate::shade::Lighting;
use crate::shadow::{self, CasterPart, Casters, LightShadow};
use crate::volume;
use crate::world::World;

pub(crate) const MAX_SIDE: u32 = 8192;

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Window {
    pub(crate) fn grown(self, by: u32, (width, height): (u32, u32)) -> Self {
        let (x, y) = (self.x.min(width - 1).saturating_sub(by), self.y.min(height - 1).saturating_sub(by));
        let end = |at: u32, side: u32, limit: u32| at.saturating_add(side.max(1)).saturating_add(by).min(limit);
        Self { x, y, width: end(self.x, self.width, width) - x, height: end(self.y, self.height, height) - y }
    }
}

fn spread(scene: &Scene, (width, height): (u32, u32)) -> u32 {
    let bloom = scene.bloom.map_or(0.0, |bloom| {
        let radius_px = bloom.radius * height as f32;
        radius_px + BLOOM_SPILL_TEXELS * (1u32 << bloom_level(radius_px)) as f32
    });
    let post = scene.post.as_ref().filter(|post| post.is_active()).map_or(0.0, |post| {
        let halation = if post.halation > 0.0 { halation_steps((width, height)).0 as f32 } else { 0.0 };
        halation + post.chromatic_aberration * 0.5 * width.max(height) as f32 + 2.0
    });
    (bloom + post).ceil() as u32
}

fn check_image_size(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(Error::new(format!(
            "Scene3D: the image is {width}x{height}: each side must be from 1 to {MAX_SIDE}"
        )));
    }
    Ok(())
}

fn render_bent(
    scenes: &[&Scene],
    bend: LensBend,
    (width, height): (u32, u32),
    threads: usize,
    wanted: &[Output],
) -> Result<Pictures> {
    let center = scenes[scenes.len() / 2];
    let bent = Bent::new(center, bend, (width, height))?;
    let wide: Vec<Scene> = scenes.iter().map(|scene| bent.widen(scene, height)).collect();
    let wide: Vec<&Scene> = wide.iter().collect();
    let pictures = render_with_sides(&wide, bent.wide, None, threads, wanted)?;
    let image = bent.remap(&pictures.image, (width, height), threads);
    let image = match center.post.as_ref().filter(|post| post.is_post_pass_active() && center.output == Output::Color) {
        Some(post) => apply_post(&image, post, threads),
        None => image,
    };
    let sides = wanted.iter().zip(&pictures.sides).map(|(output, side)| {
        let nearest = (*output == Output::ObjectId).then(|| bent.nearest());
        nearest.as_ref().unwrap_or(&bent).remap(side, (width, height), threads)
    });
    Ok(Pictures { image, sides: sides.collect() })
}

pub fn render(scene: &Scene, width: u32, height: u32, threads: usize) -> Result<Image> {
    render_scenes(&[scene], width, height, threads)
}

struct Pictures {
    image: Image,
    sides: Vec<Image>,
}

struct Radiance {
    pixels: Vec<[f32; 4]>,
    look: Look,
    post: Option<PostFx>,
    sides: Vec<Vec<[f32; 4]>>,
}

fn encode_sides(sides: &[Vec<[f32; 4]>], size: (u32, u32), wanted: &[Output]) -> Vec<Image> {
    sides.iter().zip(wanted).map(|(radiance, output)| data::encode(radiance, size, output)).collect()
}

pub(crate) fn with_output(scene: &Scene, output: &Output) -> Scene {
    Scene { output: output.clone(), outputs: Vec::new(), ..scene.clone() }
}

pub(crate) fn side_outputs(center: &Scene) -> Result<Vec<Output>> {
    let mut wanted = Vec::with_capacity(center.outputs.len());
    for (_, output) in &center.outputs {
        output.check()?;
        if *output != center.output && !wanted.contains(output) {
            wanted.push(output.clone());
        }
    }
    Ok(wanted)
}

pub(crate) fn in_order<T: Clone>(center: &Scene, wanted: &[Output], main: T, sides: &[T]) -> Vec<T> {
    let named = center.outputs.iter().map(|(_, output)| {
        let side = wanted.iter().position(|other| other == output).and_then(|index| sides.get(index));
        side.unwrap_or(&main).clone()
    });
    let named: Vec<T> = named.collect();
    std::iter::once(main).chain(named).collect()
}

pub fn render_outputs(scenes: &[&Scene], width: u32, height: u32, threads: usize) -> Result<Vec<Image>> {
    let Some(&center) = scenes.get(scenes.len() / 2) else {
        return Err(no_scenes());
    };
    let wanted = side_outputs(center)?;
    let Pictures { image, sides } = render_with_sides(scenes, (width, height), None, threads, &wanted)?;
    Ok(in_order(center, &wanted, image, &sides))
}

pub(crate) fn no_scenes() -> Error {
    Error::new("Scene3D: motionBlur needs at least 1 scene")
}

pub(crate) type PathHook<'a> =
    &'a mut dyn FnMut(&World, &[Material], &Scene, &Lens, (u32, u32), PathTrace) -> Result<Option<Vec<[f32; 4]>>>;

#[cfg(feature = "gpu")]
pub(crate) fn render_path_with(
    scene: &Scene,
    (width, height): (u32, u32),
    threads: usize,
    path_hook: PathHook<'_>,
) -> Result<Image> {
    let data = data_scene(scene, height, false)?;
    let scene = data.as_ref().unwrap_or(scene);
    let Radiance { pixels, look, post, .. } =
        render_radiance(scene, (width, height), None, threads, Some(path_hook), &[])?;
    if scene.output != Output::Color {
        return Ok(data::encode(&pixels, (width, height), &scene.output));
    }
    let image = finish(&pixels, (width, height), look, scene.bloom, threads);
    Ok(match post {
        Some(post) => apply_post(&image, &post, threads),
        None => image,
    })
}

fn render_one(
    scene: &Scene,
    (width, height): (u32, u32),
    window: Option<Window>,
    threads: usize,
    wanted: &[Output],
) -> Result<Pictures> {
    if scene.camera.equirect {
        let image = equirect::render(scene, width, height, |face, side| render(face, side, side, threads))?;
        return Ok(Pictures { image, sides: Vec::new() });
    }
    if let Some(bend) = scene.lens {
        return render_bent(&[scene], bend, (width, height), threads, wanted);
    }
    let data = data_scene(scene, height, false)?;
    let scene = data.as_ref().unwrap_or(scene);
    let Radiance { pixels, look, post, sides } =
        render_radiance(scene, (width, height), window, threads, None, wanted)?;
    let sides = encode_sides(&sides, (width, height), wanted);
    if scene.output != Output::Color {
        return Ok(Pictures { image: data::encode(&pixels, (width, height), &scene.output), sides });
    }
    let image = finish(&pixels, (width, height), look, scene.bloom, threads);
    let image = match post {
        Some(post) => apply_post(&image, &post, threads),
        None => image,
    };
    Ok(Pictures { image, sides })
}

pub fn render_scenes(scenes: &[&Scene], width: u32, height: u32, threads: usize) -> Result<Image> {
    render_window(scenes, (width, height), None, threads)
}

pub fn render_window(
    scenes: &[&Scene],
    (width, height): (u32, u32),
    window: Option<Window>,
    threads: usize,
) -> Result<Image> {
    Ok(render_with_sides(scenes, (width, height), window, threads, &[])?.image)
}

fn render_with_sides(
    scenes: &[&Scene],
    (width, height): (u32, u32),
    window: Option<Window>,
    threads: usize,
    wanted: &[Output],
) -> Result<Pictures> {
    let Some((&first, rest)) = scenes.split_first() else {
        return Err(no_scenes());
    };
    let center = scenes[scenes.len() / 2];
    if !wanted.is_empty() && (center.camera.equirect || center.output != Output::Color) {
        let image = render_window(scenes, (width, height), window, threads)?;
        let alone = |output: &Output| {
            let scenes: Vec<Scene> = scenes.iter().map(|scene| with_output(scene, output)).collect();
            render_scenes(&scenes.iter().collect::<Vec<_>>(), width, height, threads)
        };
        return Ok(Pictures { image, sides: wanted.iter().map(alone).collect::<Result<_>>()? });
    }
    if rest.is_empty() {
        return render_one(first, (width, height), window, threads, wanted);
    }
    if center.camera.equirect {
        return Err(equirect::refused("motionBlur"));
    }
    if center.output.is_middle_frame_only() {
        return render_one(center, (width, height), window, threads, wanted);
    }
    if let Some(bend) = center.lens {
        return render_bent(scenes, bend, (width, height), threads, wanted);
    }
    check_image_size(width, height)?;
    let weight = 1.0 / scenes.len() as f32;
    let mut accum = vec![[0.0f32; 4]; width as usize * height as usize];
    let mut side_accum: Vec<Vec<[f32; 4]>> = wanted.iter().map(|_| accum.clone()).collect();
    let blurred: Vec<usize> = (0..wanted.len()).filter(|&index| !wanted[index].is_middle_frame_only()).collect();
    let every: Vec<usize> = (0..wanted.len()).collect();
    for (index, &scene) in scenes.iter().enumerate() {
        let data = data_scene(scene, height, false)?;
        let drawn = if index == scenes.len() / 2 { &every } else { &blurred };
        let outputs: Vec<Output> = drawn.iter().map(|&side| wanted[side].clone()).collect();
        let Radiance { pixels, look, sides, .. } =
            render_radiance(data.as_ref().unwrap_or(scene), (width, height), window, threads, None, &outputs)?;
        for (&side, radiance) in drawn.iter().zip(sides) {
            if wanted[side].is_middle_frame_only() {
                side_accum[side] = radiance;
                continue;
            }
            for (dst, src) in side_accum[side].iter_mut().zip(&radiance) {
                for (sum, channel) in dst.iter_mut().zip(src) {
                    *sum += channel * weight;
                }
            }
        }
        if look.sky.is_some() {
            let folded = snapshot(&pixels, &look, (width, height));
            for (dst, src) in accum.iter_mut().zip(&folded) {
                dst[0] += src.x * weight;
                dst[1] += src.y * weight;
                dst[2] += src.z * weight;
                dst[3] += src.w * weight;
            }
        } else {
            for (dst, src) in accum.iter_mut().zip(&pixels) {
                dst[0] += src[0] * weight;
                dst[1] += src[1] * weight;
                dst[2] += src[2] * weight;
                dst[3] += src[3] * weight;
            }
        }
    }
    let sides = encode_sides(&side_accum, (width, height), wanted);
    if center.output != Output::Color {
        return Ok(Pictures { image: data::encode(&accum, (width, height), &center.output), sides });
    }
    let final_look = Look {
        tone: center.tone_mapping,
        exposure: center.exposure,
        color_space: center.output_color_space,
        background: center.background,
        sky: None,
    };
    let active_post = center.post.as_ref().filter(|post| post.is_post_pass_active());
    let image = finish(&accum, (width, height), final_look, center.bloom, threads);
    let image = match active_post {
        Some(post) => apply_post(&image, post, threads),
        None => image,
    };
    Ok(Pictures { image, sides })
}

fn render_radiance(
    scene: &Scene,
    (width, height): (u32, u32),
    window: Option<Window>,
    threads: usize,
    path_hook: Option<PathHook<'_>>,
    wanted: &[Output],
) -> Result<Radiance> {
    check_image_size(width, height)?;
    let traced = scene.traced_path();
    if let Some(settings) = traced {
        path::check(scene, settings)?;
    }
    if !matches!(scene.antialias, 1 | 2 | 4) {
        return Err(Error::new(format!("Scene3D: antialias must be 1, 2 or 4, not {}", scene.antialias)));
    }
    let threads =
        if threads == 0 { std::thread::available_parallelism().map_or(1, |count| count.get()) } else { threads };
    let camera = scene.camera;
    let view = glam::camera::rh::view::look_at_mat4(camera.position, camera.target, camera_up(&camera));
    let aspect = width as f32 / height as f32;
    let projection = camera.projection(aspect);
    let view_projection = projection * view;
    if !view_projection.is_finite() {
        return Err(Error::new("Scene3D: the camera has a non-finite projection"));
    }
    let layout_height = scene.layout_height.unwrap_or(height as f32);
    let mut materials = Vec::new();
    let mut world = World::default();
    let mut reflector_specs = Vec::new();
    let outputs: Vec<SideOutput> =
        wanted.iter().map(|output| SideOutput::new(&camera, scene.antialias, output)).collect();
    let mut surfaces: Vec<Option<SideSurface>> = Vec::new();
    for (index, object) in scene.objects.iter().enumerate() {
        check_material(object)?;
        if let Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } = object
            && let Some(shader) = &material.shader
        {
            return Err(shader.cpu_error());
        }
        if let Object::Reflector { width, depth, matrix, color, reflectivity, fresnel, roughness } = *object {
            if reflectivity > 0.0 {
                reflector_specs.push((index, width, depth, matrix, color, reflectivity, fresnel, roughness));
            }
            continue;
        }
        ingest(object, &camera, layout_height, &mut materials, &mut world)?;
        if let Some(material) = materials.get(surfaces.len()).filter(|_| !wanted.is_empty()) {
            let loose_normals = !matches!(object, Object::Mesh { .. } | Object::InstancedMesh { .. });
            surfaces.push(Some(SideSurface::new(material, object_id(scene, index), index, loose_normals)));
        }
    }
    if !(scene.exposure.is_finite() && scene.exposure > 0.0) {
        return Err(Error::new(format!("Scene3D: exposure must be above 0, not {}", scene.exposure)));
    }
    scene.check_sky()?;
    if let Some(ssao) = scene.ssao {
        ssao.check()?;
    }
    if let Some(dof) = scene.dof {
        dof.check()?;
    }
    if let Some(post) = &scene.post {
        post.check()?;
    }
    if let Some(fog) = scene.fog {
        fog.check()?;
    }
    if let Some(blur) = scene.motion_blur {
        blur.check()?;
    }
    let gtao = scene.post.as_ref().is_some_and(|post| post.gtao);
    let active_ssao = scene.ssao.or_else(|| gtao.then(Ssao::default)).filter(|ssao| ssao.intensity > 0.0);
    let active_ssr = scene
        .post
        .as_ref()
        .filter(|post| post.ssr_strength > 0.0)
        .map(|post| (post.ssr_strength, post.ssr_max_distance));
    let active_dof = scene.dof.filter(Dof::is_active);
    let active_post = scene.post.as_ref().filter(|post| post.is_post_pass_active());
    check_lights(&scene.lights)?;
    let look = Look {
        tone: scene.tone_mapping,
        exposure: scene.exposure,
        color_space: scene.output_color_space,
        background: scene.background,
        sky: scene
            .background_environment
            .then(|| {
                scene.env_map.clone().map(|map| {
                    SkyBackdrop::new(
                        map,
                        &camera,
                        (width, height),
                        scene.sky_rotation(),
                        scene.env_intensity,
                        scene.sky_level(),
                    )
                })
            })
            .flatten(),
    };
    let view = View { view_projection, eye: camera.position, size: (width, height), mirrored: false };
    if let Some(settings) = traced {
        let sides = SideRequest { surfaces: &surfaces, outputs: &outputs }.paint_alone(
            &world,
            &materials,
            view,
            &scene.clip_planes,
            threads,
        )?;
        let lens = Lens::new(&camera, (width, height), active_dof);
        if window.is_none()
            && let Some(hook) = path_hook
            && let Some(pixels) = hook(&world, &materials, scene, &lens, (width, height), settings)?
        {
            return Ok(Radiance { pixels, look, post: active_post.cloned(), sides });
        }
        let mut lighting = Lighting::new(
            &scene.lights,
            scene.environment,
            scene.env_map.clone(),
            scene.env_intensity,
            scene.env_rotation,
            Vec::new(),
            scene.gobos.clone(),
        )?;
        lighting.set_light_probe(scene.light_probe_sh, scene.light_probe_intensity);
        let backdrop = |direction: Vec3| match (&look.sky, look.background) {
            (Some(sky), _) => Some((sky.toward(direction), 1.0)),
            (None, Some(color)) => Some((color.truncate() * color.w, color.w)),
            (None, None) => None,
        };
        let pixels = Tracer::new(&world, &materials, &lighting, &scene.lights, &backdrop).render(
            &lens,
            (width, height),
            window.map(|window| window.grown(spread(scene, (width, height)), (width, height))),
            settings,
            threads,
        );
        return Ok(Radiance { pixels, look, post: active_post.cloned(), sides });
    }
    let acquired_lighting = acquire_lighting(scene, &world, &materials, threads)?;
    let lighting = acquired_lighting.get();

    let mut reflectors: Vec<ReflectorTarget> = Vec::new();
    if !reflector_specs.is_empty() {
        let active_fog = scene.fog.filter(Fog::is_active);
        for (object, rw, rd, matrix, color, reflectivity, fresnel, roughness) in reflector_specs {
            let (origin, normal, clip_plane) = reflector_plane(&matrix);
            if normal.dot(camera.position - origin) <= 0.0 {
                continue;
            }
            let reflect = reflection_matrix(normal, origin);
            let reflect_vp = view_projection * reflect;
            let reflect_eye = reflect.transform_point3(camera.position);
            let reflect_view =
                View { view_projection: reflect_vp, eye: reflect_eye, size: (width, height), mirrored: true };
            let reflect_screen = Screen::project(&world, &materials, reflect_view, threads, |part| {
                let material = &materials[part.material as usize];
                part.overlay.is_none() && material.transmission <= 0.0 && material.shadow_catcher.is_none()
            });
            let reflect_drawing = Drawing {
                screen: &reflect_screen,
                pass: Pass::All,
                materials: &materials,
                lighting,
                eye: reflect_eye,
                samples: scene.antialias,
                fog: active_fog,
                refraction: None,
                reflect_clip: Some(clip_plane),
                clip_planes: &scene.clip_planes,
                reflectors: &[],
                contacts: &[],
                focus: None,
                soft_range: None,
                sides: None,
            };
            let painted = paint(&reflect_drawing, (width, height), threads, None, false, false, SideRequest::default());
            let reflect_look = Look {
                tone: look.tone,
                exposure: look.exposure,
                color_space: look.color_space,
                background: look.background,
                sky: look.sky.as_ref().map(|sky| sky.reflected(reflect)),
            };
            let mip = Mip {
                width,
                height,
                texels: snapshot(&compose_tiles(&painted.pixels, (width, height)), &reflect_look, (width, height)),
            };
            let index = reflectors.len();
            reflectors.push(ReflectorTarget {
                color,
                reflectivity,
                fresnel,
                roughness,
                snapshot: Refraction::with_reflector_mips(mip, view_projection, roughness > 0.0, threads),
            });
            let material_index = materials.len() as u32;
            materials.push(Material { color: color.extend(1.0), unlit: true, ..Material::default() });
            surfaces.push(Some(SideSurface::new(&Material::default(), object_id(scene, object), object, true)));
            for vertices in reflector_quad(rw, rd, &matrix, normal) {
                world.add_triangle(vertices, material_index, None, Some(Overlay::Reflector(index)));
            }
        }
    }
    let contacts: Vec<ContactMap> = scene
        .objects
        .iter()
        .filter_map(Contact::new)
        .map(|contact| ContactMap::paint(contact, scene, threads))
        .collect();
    for (index, map) in contacts.iter().enumerate() {
        let material = materials.len() as u32;
        materials.push(Material::default());
        surfaces.push(None);
        for vertices in map.contact.quad() {
            world.add_triangle(vertices, material, None, Some(Overlay::Contact(index)));
        }
    }
    let screen = Screen::project(&world, &materials, view, threads, |_| true);
    let range = DepthRange { near: camera.near, far: camera.far, ortho: camera.ortho_height.is_some() };
    let mut drawing = Drawing {
        screen: &screen,
        pass: Pass::All,
        materials: &materials,
        lighting,
        eye: camera.position,
        samples: scene.antialias,
        fog: scene.fog.filter(Fog::is_active),
        refraction: None,
        reflect_clip: None,
        clip_planes: &scene.clip_planes,
        reflectors: &reflectors,
        contacts: &contacts,
        focus: None,
        soft_range: materials.iter().any(|material| material.soft() > 0.0).then_some(range),
        sides: None,
    };
    let requested = SideRequest { surfaces: &surfaces, outputs: &outputs };
    let volumes = volume::prepare(scene, aspect)?;
    let capture_depth = active_ssao.is_some()
        || active_ssr.is_some()
        || active_dof.is_some()
        || !volumes.1.is_empty()
        || scene.god_rays.is_some();
    let lens = active_dof.map(|dof| FocusLens { dof, range });
    let layered = lens.filter(|_| screen.is_layered());
    let painted = if screen.is_refractive() {
        drawing.pass = Pass::Opaque;
        let opaque = paint(&drawing, (width, height), threads, None, true, false, SideRequest::default());
        let refraction = Refraction::new(
            Mip {
                width,
                height,
                texels: snapshot(&compose_tiles(&opaque.pixels, (width, height)), &look, (width, height)),
            },
            view_projection,
            threads,
        );
        drawing.pass = Pass::Transparent;
        drawing.refraction = Some(&refraction);
        drawing.focus = layered;
        paint(&drawing, (width, height), threads, Some(&opaque.samples), false, capture_depth, requested)
    } else {
        drawing.focus = layered;
        paint(&drawing, (width, height), threads, None, false, capture_depth, requested)
    };
    let sides = compose_sides(painted.sides, outputs.len(), (width, height));
    let mut radiance = compose_tiles(&painted.pixels, (width, height));
    let depth = capture_depth.then(|| compose_tiles(&painted.depths, (width, height)));
    if let (Some(ssao), Some(depth)) = (active_ssao, depth.as_deref()) {
        let half_ssao = ssao_use_half(ssao, projection, &camera, (width, height));
        apply_ssao(
            &mut radiance,
            depth,
            (width, height),
            projection,
            ssao,
            gtao,
            camera.ortho_height.is_some(),
            half_ssao,
            threads,
        );
    }
    if let Some(depth) = depth.as_deref().filter(|_| !volumes.1.is_empty()) {
        volume::draw(&mut radiance, depth, (width, height), &volumes, threads);
    }
    if let (Some((ssr_strength, ssr_max_distance)), Some(depth)) = (active_ssr, depth.as_deref()) {
        radiance = apply_ssr(
            &radiance,
            depth,
            (width, height),
            projection,
            ssr_strength,
            ssr_max_distance,
            camera.ortho_height.is_some(),
            threads,
        );
    }
    if let (Some(lens), Some(depth)) = (lens, depth.as_deref()) {
        let layers = layered.map_or_else(Vec::new, |_| compose_tiles(&painted.focus, (width, height)));
        let focus = focus_map(lens, depth, &layers, lens.dof.max_blur * height as f32, threads);
        radiance = apply_dof(&radiance, &focus, lens.dof, (width, height), threads);
    }
    if let Some(rays) = scene.god_rays {
        let beam = Beam::new(rays, &camera, view_projection, aspect);
        match (&look.sky, look.background) {
            (Some(sky), _) => {
                beam.add(&mut radiance, depth.as_deref(), Some(range), (width, height), threads, |uv| sky.at(uv), true);
            }
            (None, color) => {
                let color = color.map_or(Vec3::ZERO, |color| color.truncate() * color.w);
                beam.add(&mut radiance, depth.as_deref(), Some(range), (width, height), threads, |_| color, false);
            }
        }
    }
    Ok(Radiance { pixels: radiance, look, post: active_post.cloned(), sides })
}

fn snapshot(radiance: &[[f32; 4]], look: &Look, size: (u32, u32)) -> Vec<Vec4> {
    radiance
        .iter()
        .enumerate()
        .map(|(index, pixel)| {
            let behind = 1.0 - pixel[3];
            let (rgb, alpha) = match (&look.sky, look.background) {
                (Some(sky), _) => {
                    let sky_rgb = if behind > 0.0 {
                        sky.radiance(index as u32 % size.0, index as u32 / size.0, size)
                    } else {
                        Vec3::ZERO
                    };
                    (sky_rgb, 1.0)
                }
                (None, Some(backdrop)) => (backdrop.truncate() * backdrop.w, pixel[3] + backdrop.w * behind),
                (None, None) => (Vec3::ZERO, pixel[3]),
            };
            Vec4::new(pixel[0], pixel[1], pixel[2], alpha) + rgb.extend(0.0) * behind
        })
        .collect()
}

struct SkyBackdrop {
    map: Arc<EnvMap>,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    spread: Vec2,
    ortho: bool,
    env_cos: f32,
    env_sin: f32,
    intensity: f32,
    level: f32,
}

pub(crate) fn camera_basis(camera: &Camera) -> (Vec3, Vec3, Vec3) {
    let forward = (camera.target - camera.position).normalize_or(Vec3::NEG_Z);
    let right = forward.cross(camera_up(camera)).normalize_or(Vec3::X);
    (forward, right, right.cross(forward))
}

impl SkyBackdrop {
    fn new(map: Arc<EnvMap>, camera: &Camera, size: (u32, u32), rotation: f32, intensity: f32, level: f32) -> Self {
        let (forward, right, up) = camera_basis(camera);
        let half_tangent = (camera.fov_y_degrees.to_radians() * 0.5).tan();
        Self {
            map,
            forward,
            right,
            up,
            spread: Vec2::new(half_tangent * size.0 as f32 / size.1 as f32, half_tangent),
            ortho: camera.ortho_height.is_some(),
            env_cos: rotation.cos(),
            env_sin: rotation.sin(),
            intensity: intensity.max(0.0),
            level,
        }
    }

    fn reflected(&self, matrix: Mat4) -> Self {
        Self {
            map: self.map.clone(),
            forward: matrix.transform_vector3(self.forward),
            right: matrix.transform_vector3(self.right),
            up: matrix.transform_vector3(self.up),
            spread: self.spread,
            ortho: self.ortho,
            env_cos: self.env_cos,
            env_sin: self.env_sin,
            intensity: self.intensity,
            level: self.level,
        }
    }

    fn radiance(&self, x: u32, y: u32, size: (u32, u32)) -> Vec3 {
        self.at(Vec2::new((x as f32 + 0.5) / size.0 as f32, (y as f32 + 0.5) / size.1 as f32))
    }

    fn at(&self, uv: Vec2) -> Vec3 {
        let ndc = Vec2::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
        let direction = if self.ortho {
            self.forward
        } else {
            (self.forward + self.right * (ndc.x * self.spread.x) + self.up * (ndc.y * self.spread.y))
                .normalize_or(self.forward)
        };
        self.toward(direction)
    }

    fn toward(&self, direction: Vec3) -> Vec3 {
        let rotated = Vec3::new(
            direction.x * self.env_cos - direction.z * self.env_sin,
            direction.y,
            direction.x * self.env_sin + direction.z * self.env_cos,
        );
        self.map.sample(rotated, self.level) * self.intensity
    }
}

pub(crate) fn camera_up(camera: &Camera) -> Vec3 {
    let forward = (camera.target - camera.position).normalize_or_zero();
    let up = camera.up.normalize_or_zero();
    if forward.cross(up).length_squared() > 1e-12 {
        up
    } else if forward.z.abs() < 0.9 {
        Vec3::Z
    } else {
        Vec3::X
    }
}

pub(crate) fn casts_shadow(material: &Material, mesh: &Mesh) -> bool {
    material.cast_shadow
        && !material.wireframe
        && !material.is_transparent()
        && !(material.alpha_mode == AlphaMode::Auto && mesh.colors.iter().any(|color| color.w < 1.0))
}

pub(crate) fn check_material(object: &Object) -> Result<()> {
    match object {
        Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } => material.check(),
        Object::Reflector { width, depth, matrix, color, reflectivity, fresnel, roughness } => {
            check_reflector(*width, *depth, *color, *reflectivity, *fresnel, *roughness, matrix)
        }
        Object::Line { points, width, color, matrix, colors, .. } => {
            check_line("Line3D", points, colors, *width, *color, matrix)
        }
        Object::LineSegments { segments, width, color, matrix, colors, .. } => {
            check_line("LineSegments3D", segments.as_flattened(), colors, *width, *color, matrix)
        }
        Object::ContactShadows { width, depth, matrix, height, blur, opacity, color } => {
            check_contact_shadows(*width, *depth, *height, *blur, *opacity, *color, matrix)
        }
        Object::Volume(volume) => volume.check(),
        Object::Points { .. } | Object::Sprite { .. } => Ok(()),
    }
}

fn ingest(
    object: &Object,
    camera: &Camera,
    layout_height: f32,
    materials: &mut Vec<Material>,
    world: &mut World,
) -> Result<()> {
    let eye = camera.position;
    match object {
        Object::Mesh { mesh, matrix, material } => {
            let mut mat = material.clone();
            if let Some(plane) = mat.clip_plane {
                mat.clip_plane = Some(check_clip_plane(plane)?);
            }
            let material_index = materials.len() as u32;
            materials.push(mat);
            let mat_ref = &materials[material_index as usize];
            let casts = casts_shadow(mat_ref, mesh);
            world.add_mesh(mesh, matrix, mat_ref.flat_shading, Vec4::ONE, material_index, casts)?;
        }
        Object::InstancedMesh { mesh, matrix, material, instances } => {
            check_transform(matrix)?;
            if instances.is_empty() {
                return Ok(());
            }
            let mut mat = material.clone();
            if let Some(plane) = mat.clip_plane {
                mat.clip_plane = Some(check_clip_plane(plane)?);
            }
            let material_index = materials.len() as u32;
            materials.push(mat);
            let mat_ref = &materials[material_index as usize];
            let casts = casts_shadow(mat_ref, mesh);
            let auto = mat_ref.alpha_mode == AlphaMode::Auto;
            for inst in instances {
                let combined = *matrix * inst.matrix;
                let casts = casts && !(auto && inst.color.w < 1.0);
                world.add_mesh(mesh, &combined, mat_ref.flat_shading, inst.color, material_index, casts)?;
            }
        }
        Object::Line { color, .. } | Object::LineSegments { color, .. } => {
            let material = materials.len() as u32;
            materials.push(line_material(*color));
            line_quads(object, eye, |vertices| {
                world.add_triangle(vertices, material, None, None);
            });
        }
        Object::Points {
            positions,
            colors,
            sizes,
            size,
            color,
            size_attenuation,
            blending,
            texture,
            matrix,
            shader,
            attributes,
            tails,
            soft,
        } => {
            check_points(
                positions,
                tails,
                colors,
                sizes,
                *size,
                *color,
                texture.as_deref(),
                matrix,
                shader.as_deref(),
                attributes,
                *soft,
            )?;
            if let Some(shader) = shader {
                return Err(shader.cpu_error());
            }
            if positions.is_empty() {
                return Ok(());
            }
            let material_index = materials.len() as u32;
            materials.push(points_material(*color, *blending, texture, *soft));
            point_quads(
                camera,
                layout_height,
                positions,
                tails,
                colors,
                sizes,
                *size,
                *size_attenuation,
                matrix,
                |vertices, sort_key| {
                    world.add_triangle(vertices, material_index, Some(sort_key), None);
                },
            );
        }
        Object::Sprite {
            position,
            size,
            center,
            rotation,
            color,
            size_attenuation,
            blending,
            depth_test,
            axis_lock_y,
            texture,
            matrix,
            soft,
        } => {
            check_sprite(*position, *size, *center, *rotation, *color, texture.as_deref(), matrix, *soft)?;
            let material_index = materials.len() as u32;
            materials.push(sprite_material(*color, *blending, *depth_test, texture, *soft));
            sprite_quad(
                camera,
                layout_height,
                *position,
                *size,
                *center,
                *rotation,
                *size_attenuation,
                *axis_lock_y,
                matrix,
                |vertices, sort_key| {
                    world.add_triangle(vertices, material_index, Some(sort_key), None);
                },
            );
        }
        Object::Reflector { .. } | Object::ContactShadows { .. } | Object::Volume(_) => {}
    }
    Ok(())
}

pub(crate) fn points_material(color: Vec4, blending: Blending, texture: &Option<Arc<Texture>>, soft: f32) -> Material {
    let mut material = Material {
        color,
        roughness: 1.0,
        double_sided: true,
        unlit: true,
        blending,
        alpha_mode: AlphaMode::Blend,
        texture: texture.clone(),
        point_disc: texture.is_none(),
        ..Material::default()
    };
    material.set_soft(soft);
    material
}

pub(crate) fn point_quads(
    camera: &Camera,
    layout_height: f32,
    positions: &[Vec3],
    tails: &[Vec3],
    colors: &[Vec4],
    sizes: &[f32],
    size: f32,
    size_attenuation: bool,
    matrix: &Mat4,
    mut push_tri: impl FnMut([WVertex; 3], f32),
) {
    point_quads_indexed(
        camera,
        layout_height,
        positions,
        tails,
        colors,
        sizes,
        size,
        size_attenuation,
        matrix,
        |_, tri, sort_key| push_tri(tri, sort_key),
    );
}

pub(crate) fn point_quads_indexed(
    camera: &Camera,
    layout_height: f32,
    positions: &[Vec3],
    tails: &[Vec3],
    colors: &[Vec4],
    sizes: &[f32],
    size: f32,
    size_attenuation: bool,
    matrix: &Mat4,
    mut push_tri: impl FnMut(usize, [WVertex; 3], f32),
) {
    let (forward, right, up) = camera_basis(camera);
    let half_tan = (camera.fov_y_degrees.to_radians() * 0.5).tan();
    let ortho_scale = camera.ortho_height.map(|h| h / layout_height);
    let normal = -forward;
    for (index, &local_pos) in positions.iter().enumerate() {
        let point_size = sizes.get(index).copied().unwrap_or(size);
        if point_size <= 0.0 {
            continue;
        }
        let world_center = matrix.transform_point3(local_pos);
        let cam_depth = (world_center - camera.position).dot(forward);
        let half = if size_attenuation {
            point_size * 0.5
        } else if let Some(scale) = ortho_scale {
            0.5 * point_size * scale
        } else {
            if cam_depth <= 0.0 {
                continue;
            }
            point_size * cam_depth * half_tan / layout_height
        };
        let trail = tails.get(index).map_or(Vec3::ZERO, |&tail| world_center - matrix.transform_point3(tail));
        let trail = trail - forward * trail.dot(forward);
        let (rx, uy, middle) = match trail.try_normalize() {
            Some(along) => {
                (along * (half + trail.length() * 0.5), forward.cross(along) * -half, world_center - trail * 0.5)
            }
            None => (right * half, up * half, world_center),
        };
        let vertex_color = colors.get(index).copied().unwrap_or(Vec4::ONE);
        let make = |offset: Vec3, uv: Vec2| WVertex {
            world: middle + offset,
            normal,
            uv,
            uv1: Vec2::ZERO,
            color: vertex_color,
        };
        let bl = make(-rx - uy, Vec2::new(0.0, 1.0));
        let br = make(rx - uy, Vec2::new(1.0, 1.0));
        let tr = make(rx + uy, Vec2::new(1.0, 0.0));
        let tl = make(-rx + uy, Vec2::new(0.0, 0.0));
        let sort_key = cam_depth.abs() * cam_depth;
        push_tri(index, [bl, br, tr], sort_key);
        push_tri(index, [bl, tr, tl], sort_key);
    }
}

pub(crate) fn sprite_material(
    color: Vec4,
    blending: Blending,
    depth_test: bool,
    texture: &Option<Arc<Texture>>,
    soft: f32,
) -> Material {
    let mut material = Material {
        color,
        roughness: 1.0,
        double_sided: true,
        unlit: true,
        blending,
        alpha_mode: AlphaMode::Blend,
        texture: texture.clone(),
        depth_test,
        ..Material::default()
    };
    material.set_soft(soft);
    material
}

pub(crate) fn sprite_quad(
    camera: &Camera,
    layout_height: f32,
    position: Vec3,
    size: Vec2,
    center: Vec2,
    rotation: f32,
    size_attenuation: bool,
    axis_lock_y: bool,
    matrix: &Mat4,
    mut push_tri: impl FnMut([WVertex; 3], f32),
) {
    let (forward, cam_right, cam_up) = camera_basis(camera);
    let (right, up) =
        if axis_lock_y { (forward.cross(Vec3::Y).normalize_or(Vec3::X), Vec3::Y) } else { (cam_right, cam_up) };
    let half_tan = (camera.fov_y_degrees.to_radians() * 0.5).tan();
    let world_center = matrix.transform_point3(position);
    let cam_depth = (world_center - camera.position).dot(forward);
    let scale_xy = Vec2::new(matrix.x_axis.truncate().length(), matrix.y_axis.truncate().length());
    let effective_size = size * scale_xy;
    let world_size = if size_attenuation {
        effective_size
    } else if let Some(ortho_height) = camera.ortho_height {
        effective_size * (ortho_height / layout_height)
    } else {
        if cam_depth <= 0.0 {
            return;
        }
        effective_size * (2.0 * cam_depth * half_tan / layout_height)
    };
    let (sin_r, cos_r) = rotation.sin_cos();
    let axis_x = right * cos_r + up * sin_r;
    let axis_y = -right * sin_r + up * cos_r;
    let normal = -forward;
    let x0 = -center.x * world_size.x;
    let x1 = (1.0 - center.x) * world_size.x;
    let y0 = -center.y * world_size.y;
    let y1 = (1.0 - center.y) * world_size.y;
    let make = |lx: f32, ly: f32, uv: Vec2| WVertex {
        world: world_center + axis_x * lx + axis_y * ly,
        normal,
        uv,
        uv1: Vec2::ZERO,
        color: Vec4::ONE,
    };
    let bl = make(x0, y0, Vec2::new(0.0, 1.0));
    let br = make(x1, y0, Vec2::new(1.0, 1.0));
    let tr = make(x1, y1, Vec2::new(1.0, 0.0));
    let tl = make(x0, y1, Vec2::new(0.0, 0.0));
    let sort_key = cam_depth.abs() * cam_depth;
    push_tri([bl, br, tr], sort_key);
    push_tri([bl, tr, tl], sort_key);
}

const MITRE_MIN_COS: f32 = 0.2;

fn line_vertex(position: Vec3, eye: Vec3, uv: Vec2, color: Vec4) -> WVertex {
    WVertex { world: position, normal: (eye - position).normalize_or(Vec3::Z), uv, uv1: Vec2::ZERO, color }
}

pub(crate) fn line_material(color: Vec4) -> Material {
    Material { color, roughness: 1.0, unlit: true, double_sided: true, ..Material::default() }
}

fn check_line(name: &str, points: &[Vec3], colors: &[Vec4], width: f32, color: Vec4, matrix: &Mat4) -> Result<()> {
    if !matrix.is_finite() || points.iter().any(|point| !point.is_finite()) {
        return Err(Error::new(format!("{name}: a point or the transform is not finite")));
    }
    if !colors.is_empty() && colors.len() != points.len() {
        return Err(Error::new(format!(
            "{name}: colors length ({}) must match points length ({})",
            colors.len(),
            points.len()
        )));
    }
    if colors.iter().any(|c| !c.is_finite()) {
        return Err(Error::new(format!("{name}: colors must be finite numbers")));
    }
    if !(width.is_finite() && width > 0.0) {
        return Err(Error::new(format!("{name}: width must be a finite number above 0, not {width}")));
    }
    if !color.is_finite() {
        return Err(Error::new(format!("{name}: color must be finite numbers")));
    }
    Ok(())
}

pub(crate) fn line_quads(object: &Object, eye: Vec3, mut push: impl FnMut([WVertex; 3])) {
    let mut strip = |points: &[Vec3],
                     colors: &[Vec4],
                     closed: bool,
                     dash: Option<(f32, f32, f32, f32)>,
                     width: f32,
                     matrix: &Mat4| {
        if points.len() < 2 {
            return;
        }
        let mut world: Vec<Vec3> = points.iter().map(|point| matrix.transform_point3(*point)).collect();
        let mut vert_colors: Vec<Vec4> =
            (0..points.len()).map(|i| colors.get(i).copied().unwrap_or(Vec4::ONE)).collect();
        if closed && points.len() >= 3 {
            world.push(world[0]);
            vert_colors.push(vert_colors[0]);
        }
        let sides = polyline_sides(&world, eye, width * 0.5);
        if let Some((dash_size, gap_size, dash_scale, dash_offset)) = dash {
            let period = dash_size + gap_size;
            let scale = if dash_scale > 0.0 { dash_scale } else { 1.0 };
            let mut dist = 0.0f32;
            for ((ends, sides), cols) in world.windows(2).zip(sides.windows(2)).zip(vert_colors.windows(2)) {
                let seg_len = ends[0].distance(ends[1]);
                if seg_len <= 1e-6 {
                    continue;
                }
                let s_start = dist * scale + dash_offset;
                let s_end = (dist + seg_len) * scale + dash_offset;
                let span = s_end - s_start;
                let first_k = (s_start / period).floor() as i64;
                let last_k = (s_end / period).floor() as i64;
                for k in first_k..=last_k {
                    let dash_a = k as f32 * period;
                    let dash_b = dash_a + dash_size;
                    let a = dash_a.max(s_start);
                    let b = dash_b.min(s_end);
                    if b > a {
                        let t0 = ((a - s_start) / span).clamp(0.0, 1.0);
                        let t1 = ((b - s_start) / span).clamp(0.0, 1.0);
                        let p0 = ends[0].lerp(ends[1], t0);
                        let p1 = ends[0].lerp(ends[1], t1);
                        let side0 = sides[0].lerp(sides[1], t0);
                        let side1 = sides[0].lerp(sides[1], t1);
                        let c0 = cols[0].lerp(cols[1], t0);
                        let c1 = cols[0].lerp(cols[1], t1);
                        let quad = [
                            line_vertex(p0 - side0, eye, Vec2::new(t0, 0.0), c0),
                            line_vertex(p0 + side0, eye, Vec2::new(t0, 1.0), c0),
                            line_vertex(p1 + side1, eye, Vec2::new(t1, 1.0), c1),
                            line_vertex(p1 - side1, eye, Vec2::new(t1, 0.0), c1),
                        ];
                        push([quad[0], quad[1], quad[2]]);
                        push([quad[0], quad[2], quad[3]]);
                    }
                }
                dist += seg_len;
            }
            return;
        }
        for ((ends, sides), cols) in world.windows(2).zip(sides.windows(2)).zip(vert_colors.windows(2)) {
            let quad = [
                line_vertex(ends[0] - sides[0], eye, Vec2::new(0.0, 0.0), cols[0]),
                line_vertex(ends[0] + sides[0], eye, Vec2::new(0.0, 1.0), cols[0]),
                line_vertex(ends[1] + sides[1], eye, Vec2::new(1.0, 1.0), cols[1]),
                line_vertex(ends[1] - sides[1], eye, Vec2::new(1.0, 0.0), cols[1]),
            ];
            push([quad[0], quad[1], quad[2]]);
            push([quad[0], quad[2], quad[3]]);
        }
    };
    match object {
        Object::Line {
            points, width, matrix, closed, dash_size, gap_size, dash_scale, dash_offset, colors, ..
        } => {
            let dash =
                (*dash_size > 0.0 && *gap_size > 0.0).then_some((*dash_size, *gap_size, *dash_scale, *dash_offset));
            strip(points, colors, *closed, dash, *width, matrix);
        }
        Object::LineSegments {
            segments, width, matrix, dash_size, gap_size, dash_scale, dash_offset, colors, ..
        } => {
            let dash =
                (*dash_size > 0.0 && *gap_size > 0.0).then_some((*dash_size, *gap_size, *dash_scale, *dash_offset));
            for (index, segment) in segments.iter().enumerate() {
                let seg_colors = colors.get(index * 2..).unwrap_or(&[]);
                strip(segment, seg_colors, false, dash, *width, matrix);
            }
        }
        _ => {}
    }
}

fn polyline_sides(points: &[Vec3], eye: Vec3, half_width: f32) -> Vec<Vec3> {
    let direction = |from: Vec3, to: Vec3| Some((to - from).normalize_or_zero()).filter(|step| *step != Vec3::ZERO);
    (0..points.len())
        .map(|index| {
            let incoming = if index > 0 { direction(points[index - 1], points[index]) } else { None };
            let outgoing = if index + 1 < points.len() { direction(points[index], points[index + 1]) } else { None };
            let (tangent, stretch) = match (incoming, outgoing) {
                (Some(before), Some(after)) => {
                    let bisector = (before + after).normalize_or(before);
                    (bisector, 1.0 / bisector.dot(before).max(MITRE_MIN_COS))
                }
                (Some(only), None) | (None, Some(only)) => (only, 1.0),
                (None, None) => (Vec3::X, 1.0),
            };
            let toward_eye = (eye - points[index]).normalize_or(Vec3::Z);
            tangent.cross(toward_eye).normalize_or_zero() * (half_width * stretch)
        })
        .collect()
}

pub(crate) fn reflector_plane(matrix: &Mat4) -> (Vec3, Vec3, Vec4) {
    let origin = matrix.transform_point3(Vec3::ZERO);
    let normal_matrix = Mat3::from_mat4(*matrix).inverse().transpose();
    let normal = (normal_matrix * Vec3::Y).normalize_or(Vec3::Y);
    (origin, normal, normal.extend(-normal.dot(origin)))
}

pub(crate) fn reflection_matrix(normal: Vec3, origin: Vec3) -> Mat4 {
    let d = -normal.dot(origin);
    Mat4::from_cols(
        Vec4::new(1.0 - 2.0 * normal.x * normal.x, -2.0 * normal.y * normal.x, -2.0 * normal.z * normal.x, 0.0),
        Vec4::new(-2.0 * normal.x * normal.y, 1.0 - 2.0 * normal.y * normal.y, -2.0 * normal.z * normal.y, 0.0),
        Vec4::new(-2.0 * normal.x * normal.z, -2.0 * normal.y * normal.z, 1.0 - 2.0 * normal.z * normal.z, 0.0),
        Vec4::new(-2.0 * d * normal.x, -2.0 * d * normal.y, -2.0 * d * normal.z, 1.0),
    )
}

pub(crate) fn reflector_quad(width: f32, depth: f32, matrix: &Mat4, normal: Vec3) -> [[WVertex; 3]; 2] {
    let (hw, hd) = (width * 0.5, depth * 0.5);
    let make = |x: f32, z: f32, uv: Vec2| WVertex {
        world: matrix.transform_point3(Vec3::new(x, 0.0, z)),
        normal,
        uv,
        uv1: Vec2::ZERO,
        color: Vec4::ONE,
    };
    let bl = make(-hw, hd, Vec2::new(0.0, 1.0));
    let br = make(hw, hd, Vec2::new(1.0, 1.0));
    let tr = make(hw, -hd, Vec2::new(1.0, 0.0));
    let tl = make(-hw, -hd, Vec2::new(0.0, 0.0));
    if matrix.determinant() < 0.0 { [[bl, tr, br], [bl, tl, tr]] } else { [[bl, br, tr], [bl, tr, tl]] }
}

pub(crate) fn reflector_strength(reflectivity: f32, fresnel: f32, nv: f32) -> f32 {
    (reflectivity * (1.0 + fresnel * (1.0 - nv).powi(5))).clamp(0.0, 1.0)
}

pub(crate) fn face_normal(a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    (b - a).cross(c - a).normalize_or(Vec3::Y)
}

struct CachedLighting {
    key: [u8; 32],
    env_map: Option<Arc<EnvMap>>,
    gobos: Vec<Arc<Texture>>,
    lighting: Lighting,
}

impl CachedLighting {
    fn matches(&self, key: [u8; 32], env_map: &Option<Arc<EnvMap>>, gobos: &[Arc<Texture>]) -> bool {
        self.key == key && opt_arc_ptr_eq(&self.env_map, env_map) && arc_slice_ptr_eq(&self.gobos, gobos)
    }
}

fn opt_arc_ptr_eq<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

fn arc_slice_ptr_eq<T>(a: &[Arc<T>], b: &[Arc<T>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y))
}

thread_local! {
    static SHADOW_CACHE: RefCell<Option<CachedLighting>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    static SHADOW_CACHE_STATS: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

struct LightingGuard {
    entry: Option<CachedLighting>,
}

impl LightingGuard {
    fn lighting(&self) -> &Lighting {
        &self.entry.as_ref().expect("lighting guard holds entry").lighting
    }
}

impl Drop for LightingGuard {
    fn drop(&mut self) {
        if let Some(entry) = self.entry.take() {
            SHADOW_CACHE.with(|cell| {
                *cell.borrow_mut() = Some(entry);
            });
        }
    }
}

enum AcquiredLighting {
    Owned(Lighting),
    Cached(LightingGuard),
}

impl AcquiredLighting {
    fn get(&self) -> &Lighting {
        match self {
            Self::Owned(lighting) => lighting,
            Self::Cached(guard) => guard.lighting(),
        }
    }
}

fn hash_f32(hasher: &mut blake3::Hasher, value: f32) {
    hasher.update(&value.to_bits().to_le_bytes());
}

fn hash_vec3(hasher: &mut blake3::Hasher, v: Vec3) {
    hash_f32(hasher, v.x);
    hash_f32(hasher, v.y);
    hash_f32(hasher, v.z);
}

fn hash_vec4(hasher: &mut blake3::Hasher, v: Vec4) {
    hash_f32(hasher, v.x);
    hash_f32(hasher, v.y);
    hash_f32(hasher, v.z);
    hash_f32(hasher, v.w);
}

fn hash_opt_f32(hasher: &mut blake3::Hasher, value: Option<f32>) {
    match value {
        None => {
            hasher.update(&[0]);
        }
        Some(v) => {
            hasher.update(&[1]);
            hash_f32(hasher, v);
        }
    }
}

fn hash_opt_u32(hasher: &mut blake3::Hasher, value: Option<u32>) {
    match value {
        None => {
            hasher.update(&[0]);
        }
        Some(v) => {
            hasher.update(&[1]);
            hasher.update(&v.to_le_bytes());
        }
    }
}

fn hash_light(hasher: &mut blake3::Hasher, light: &Light) {
    let Light {
        kind,
        color,
        intensity,
        position,
        target,
        shadow_map_size,
        shadow_softness,
        shadow_strength,
        shadow_radius,
        shadow_bias,
        shadow_normal_bias,
        shadow_bounds,
        shadow_samples,
        shadow_blur_samples,
        shadow_cascades,
        penumbra,
        distance,
        cast_shadow,
        gobo,
    } = *light;
    match kind {
        LightKind::Directional => {
            hasher.update(&[0]);
        }
        LightKind::Point => {
            hasher.update(&[1]);
        }
        LightKind::Spot { cone_degrees } => {
            hasher.update(&[2]);
            hash_f32(hasher, cone_degrees);
        }
        LightKind::Ambient => {
            hasher.update(&[3]);
        }
        LightKind::Hemisphere { ground_color } => {
            hasher.update(&[4]);
            hash_vec3(hasher, ground_color);
        }
        LightKind::RectArea { width, height } => {
            hasher.update(&[5]);
            hash_f32(hasher, width);
            hash_f32(hasher, height);
        }
    }
    hash_vec3(hasher, color);
    hash_f32(hasher, intensity);
    hash_vec3(hasher, position);
    hash_vec3(hasher, target);
    hash_opt_u32(hasher, shadow_map_size);
    hash_f32(hasher, shadow_softness);
    hash_f32(hasher, shadow_strength);
    hash_f32(hasher, shadow_radius);
    hash_opt_f32(hasher, shadow_bias);
    hash_f32(hasher, shadow_normal_bias);
    hash_opt_f32(hasher, shadow_bounds);
    hasher.update(&shadow_samples.to_le_bytes());
    hasher.update(&shadow_blur_samples.to_le_bytes());
    hasher.update(&shadow_cascades.to_le_bytes());
    hash_opt_f32(hasher, penumbra);
    hash_opt_f32(hasher, distance);
    hasher.update(&[u8::from(cast_shadow)]);
    hash_opt_u32(hasher, gobo);
}

fn shadow_lighting_key(scene: &Scene, world: &World, materials: &[Material]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&(MAX_LIGHTS as u64).to_le_bytes());
    hasher.update(&[u8::from(scene.shadows)]);
    let map_tag: u8 = match scene.shadow_map_type {
        ShadowMapType::Basic => 0,
        ShadowMapType::Pcf => 1,
        ShadowMapType::PcfSoft => 2,
        ShadowMapType::Vsm => 3,
        ShadowMapType::Pcss => 4,
    };
    hasher.update(&[map_tag]);
    let env_tag: u8 = match scene.environment {
        Environment::Studio => 0,
        Environment::Sunset => 1,
        Environment::Night => 2,
        Environment::None => 3,
    };
    hasher.update(&[env_tag]);
    hash_f32(&mut hasher, scene.env_intensity);
    hash_f32(&mut hasher, scene.env_rotation);
    hash_f32(&mut hasher, scene.light_probe_intensity);
    match &scene.light_probe_sh {
        None => {
            hasher.update(&[0]);
        }
        Some(sh) => {
            hasher.update(&[1]);
            for &coeff in sh {
                hash_vec3(&mut hasher, coeff);
            }
        }
    }
    hasher.update(&(scene.clip_planes.len() as u64).to_le_bytes());
    for &plane in &scene.clip_planes {
        hash_vec4(&mut hasher, plane);
    }
    hasher.update(&(scene.lights.len() as u64).to_le_bytes());
    for light in &scene.lights {
        hash_light(&mut hasher, light);
    }
    let mut buf = [0u8; 3072];
    for part in &world.parts {
        let material = &materials[part.material as usize];
        let is_catcher = material.shadow_catcher.is_some();
        if !part.casts_shadow && !is_catcher {
            continue;
        }
        hasher.update(&[u8::from(part.casts_shadow), u8::from(is_catcher)]);
        hasher.update(&(part.corners.len() as u64).to_le_bytes());
        hash_vec3(&mut hasher, part.bounds[0]);
        hash_vec3(&mut hasher, part.bounds[1]);
        if part.casts_shadow {
            let planes: Vec<Vec4> = material.every_clip_plane().collect();
            hasher.update(&(planes.len() as u64).to_le_bytes());
            for plane in planes {
                hash_vec4(&mut hasher, plane);
            }
        }
        if part.corners.is_empty() {
            continue;
        }
        let faces = &world.corners[part.corners.clone()];
        let mut min_v = u32::MAX;
        let mut max_v = 0u32;
        for &[a, b, c] in faces {
            min_v = min_v.min(a).min(b).min(c);
            max_v = max_v.max(a).max(b).max(c);
        }
        let verts = &world.positions[min_v as usize..=max_v as usize];
        hasher.update(&(verts.len() as u64).to_le_bytes());
        let mut pos = 0usize;
        for &v in verts {
            if pos + 12 > buf.len() {
                hasher.update(&buf[..pos]);
                pos = 0;
            }
            buf[pos..pos + 4].copy_from_slice(&v.x.to_bits().to_le_bytes());
            buf[pos + 4..pos + 8].copy_from_slice(&v.y.to_bits().to_le_bytes());
            buf[pos + 8..pos + 12].copy_from_slice(&v.z.to_bits().to_le_bytes());
            pos += 12;
        }
        if pos > 0 {
            hasher.update(&buf[..pos]);
        }
        pos = 0;
        for &[a, b, c] in faces {
            if pos + 12 > buf.len() {
                hasher.update(&buf[..pos]);
                pos = 0;
            }
            buf[pos..pos + 4].copy_from_slice(&(a - min_v).to_le_bytes());
            buf[pos + 4..pos + 8].copy_from_slice(&(b - min_v).to_le_bytes());
            buf[pos + 8..pos + 12].copy_from_slice(&(c - min_v).to_le_bytes());
            pos += 12;
        }
        if pos > 0 {
            hasher.update(&buf[..pos]);
        }
    }
    *hasher.finalize().as_bytes()
}

fn acquire_lighting(scene: &Scene, world: &World, materials: &[Material], threads: usize) -> Result<AcquiredLighting> {
    let has_shadow = scene.shadows
        && world.parts.iter().any(|part| part.casts_shadow && !part.corners.is_empty())
        && scene.lights.iter().any(shadow::casts);
    if !has_shadow {
        let mut lighting = Lighting::new(
            &scene.lights,
            scene.environment,
            scene.env_map.clone(),
            scene.env_intensity,
            scene.env_rotation,
            Vec::new(),
            scene.gobos.clone(),
        )?;
        lighting.set_light_probe(scene.light_probe_sh, scene.light_probe_intensity);
        return Ok(AcquiredLighting::Owned(lighting));
    }
    let key = shadow_lighting_key(scene, world, materials);
    let previous = SHADOW_CACHE.with(|cell| cell.borrow_mut().take());
    if let Some(cached) = previous {
        if cached.matches(key, &scene.env_map, &scene.gobos) {
            #[cfg(test)]
            SHADOW_CACHE_STATS.with(|stats| {
                let (builds, hits) = stats.get();
                stats.set((builds, hits + 1));
            });
            return Ok(AcquiredLighting::Cached(LightingGuard { entry: Some(cached) }));
        }
        drop(cached);
    }
    let built_shadows = shadows(&scene.lights, world, materials, scene.shadow_map_type, threads)?;
    let mut lighting = Lighting::new(
        &scene.lights,
        scene.environment,
        scene.env_map.clone(),
        scene.env_intensity,
        scene.env_rotation,
        built_shadows,
        scene.gobos.clone(),
    )?;
    lighting.set_light_probe(scene.light_probe_sh, scene.light_probe_intensity);
    #[cfg(test)]
    SHADOW_CACHE_STATS.with(|stats| {
        let (builds, hits) = stats.get();
        stats.set((builds + 1, hits));
    });
    Ok(AcquiredLighting::Cached(LightingGuard {
        entry: Some(CachedLighting { key, env_map: scene.env_map.clone(), gobos: scene.gobos.clone(), lighting }),
    }))
}

fn shadows(
    lights: &[Light],
    world: &World,
    materials: &[Material],
    shadow_map_type: ShadowMapType,
    threads: usize,
) -> Result<Vec<LightShadow>> {
    let casting = world.parts.iter().any(|part| part.casts_shadow && !part.corners.is_empty());
    if !casting || !lights.iter().any(shadow::casts) {
        return Ok(Vec::new());
    }
    let (center, radius) =
        world.sphere(threads, |part| part.casts_shadow || materials[part.material as usize].shadow_catcher.is_some());
    let parts = world
        .parts
        .iter()
        .filter(|part| part.casts_shadow)
        .map(|part| CasterPart {
            corners: part.corners.clone(),
            bounds: part.bounds,
            clip_planes: materials[part.material as usize].every_clip_plane().collect(),
        })
        .collect();
    let casters = Casters { positions: &world.positions, corners: &world.corners, parts };
    Ok(shadow::plan(lights, center, radius, shadow_map_type)?
        .into_iter()
        .map(|plan| LightShadow::rasterize(plan, &casters, threads))
        .collect())
}

struct Painted {
    pixels: Vec<Vec<[f32; 4]>>,
    samples: Vec<TileSamples>,
    depths: Vec<Vec<f32>>,
    focus: Vec<Vec<[f32; 4]>>,
    sides: Vec<Vec<Vec<[f32; 4]>>>,
}

struct TileScratch {
    buffers: TileBuffers,
    list: Vec<(i32, u64, u32, u32)>,
    side: SideScratch,
}

#[derive(Default)]
struct SideScratch {
    buffers: TileBuffers,
    list: Vec<(i32, u64, u32, u32)>,
    colors: Vec<[f32; 4]>,
}

#[derive(Clone, Copy, Default)]
struct SideRequest<'a> {
    surfaces: &'a [Option<SideSurface>],
    outputs: &'a [SideOutput],
}

impl SideRequest<'_> {
    fn paint_tile(&self, drawing: &Drawing, index: usize, tile: Tile, scratch: &mut SideScratch) -> Vec<Vec<[f32; 4]>> {
        if self.outputs.is_empty() {
            return Vec::new();
        }
        let SideScratch { buffers, list, colors } = scratch;
        drawing.screen.gather_sides(index, self.surfaces, list);
        if list.is_empty() {
            return vec![vec![[0.0; 4]; tile.width as usize * tile.height as usize]; self.outputs.len()];
        }
        let mut resolved = vec![Vec::new(); self.outputs.len()];
        for samples in [1, 2, 4] {
            let group: Vec<usize> =
                (0..self.outputs.len()).filter(|&output| self.outputs[output].samples == samples).collect();
            if group.is_empty() {
                continue;
            }
            let count = (tile.width * samples) as usize * (tile.height * samples) as usize;
            if buffers.depth.len() < count {
                buffers.depth.resize(count, 0.0);
                buffers.sides.resize(count, SideSample::default());
            }
            let drawing = Drawing {
                screen: drawing.screen,
                pass: Pass::All,
                materials: drawing.materials,
                lighting: drawing.lighting,
                eye: drawing.eye,
                samples,
                fog: None,
                refraction: None,
                reflect_clip: None,
                clip_planes: drawing.clip_planes,
                reflectors: &[],
                contacts: &[],
                focus: None,
                soft_range: None,
                sides: Some(self.surfaces),
            };
            raster::draw_tile(&drawing, tile, list, buffers, None);
            for output in group {
                colors.clear();
                colors.extend(buffers.sides[..count].iter().map(|sample| self.outputs[output].color(sample)));
                resolved[output] = resolve_tile(tile, colors, samples as usize);
            }
        }
        resolved
    }

    fn paint_alone(
        &self,
        world: &World,
        materials: &[Material],
        view: View,
        clip_planes: &[Vec4],
        threads: usize,
    ) -> Result<Vec<Vec<[f32; 4]>>> {
        if self.outputs.is_empty() {
            return Ok(Vec::new());
        }
        let screen = Screen::project(world, materials, view, threads, |_| true);
        let lighting = Lighting::new(&[], Environment::None, None, 1.0, 0.0, Vec::new(), Vec::new())?;
        let drawing = Drawing {
            screen: &screen,
            pass: Pass::All,
            materials,
            lighting: &lighting,
            eye: view.eye,
            samples: 1,
            fog: None,
            refraction: None,
            reflect_clip: None,
            clip_planes,
            reflectors: &[],
            contacts: &[],
            focus: None,
            soft_range: None,
            sides: None,
        };
        let tiles = parallel::map_with(screen.tiles(), threads, SideScratch::default, |scratch, index| {
            let tile = tile_rect(index, view.size.0.div_ceil(TILE), view.size);
            self.paint_tile(&drawing, index, tile, scratch)
        });
        Ok(compose_sides(tiles, self.outputs.len(), view.size))
    }
}

fn compose_sides(tiles: Vec<Vec<Vec<[f32; 4]>>>, count: usize, size: (u32, u32)) -> Vec<Vec<[f32; 4]>> {
    let mut sides = vec![Vec::new(); count];
    for tile in tiles {
        for (side, pixels) in sides.iter_mut().zip(tile) {
            side.push(pixels);
        }
    }
    sides.iter().map(|tiles| compose_tiles(tiles, size)).collect()
}

fn paint(
    drawing: &Drawing,
    size: (u32, u32),
    threads: usize,
    prior: Option<&[TileSamples]>,
    retain: bool,
    capture_depth: bool,
    requested: SideRequest,
) -> Painted {
    let samples = drawing.samples as usize;
    let cells = (TILE as usize * samples).pow(2);
    let focused = if drawing.focus.is_some() { cells } else { 0 };
    let scratch = || TileScratch {
        buffers: TileBuffers {
            depth: vec![0.0; cells],
            color: vec![[0.0; 4]; cells],
            focus: vec![[0.0; 4]; focused],
            stencil: Vec::new(),
            opaque_depth: Vec::new(),
            sides: Vec::new(),
        },
        list: Vec::new(),
        side: SideScratch::default(),
    };
    let tiles = parallel::map_with(drawing.screen.tiles(), threads, scratch, |scratch, index| {
        let TileScratch { buffers, list, side } = scratch;
        let tile = tile_rect(index, size.0.div_ceil(TILE), size);
        let sides = requested.paint_tile(drawing, index, tile, side);
        drawing.screen.gather(index, drawing.pass, list);
        if list.is_empty() && prior.is_none() && !retain {
            let pixels = tile.width as usize * tile.height as usize;
            let depths = if capture_depth { vec![1.0; pixels] } else { Vec::new() };
            let clear = vec![[0.0; 4]; pixels];
            let unfocused = if drawing.focus.is_some() { clear.clone() } else { Vec::new() };
            return (clear, TileSamples::default(), depths, unfocused, sides);
        }
        raster::draw_tile(drawing, tile, list, buffers, prior.map(|prior| &prior[index]));
        let count = (tile.width as usize * samples) * (tile.height as usize * samples);
        let kept = if retain {
            TileSamples { depth: buffers.depth[..count].to_vec(), color: buffers.color[..count].to_vec() }
        } else {
            TileSamples::default()
        };
        let resolved_depth = if capture_depth { resolve_tile_depth(tile, &buffers.depth, samples) } else { Vec::new() };
        let resolved_focus =
            if drawing.focus.is_some() { resolve_tile(tile, &buffers.focus, samples) } else { Vec::new() };
        (resolve_tile(tile, &buffers.color, samples), kept, resolved_depth, resolved_focus, sides)
    });
    let mut painted =
        Painted { pixels: Vec::new(), samples: Vec::new(), depths: Vec::new(), focus: Vec::new(), sides: Vec::new() };
    for (pixels, kept, depths, focus, sides) in tiles {
        painted.pixels.push(pixels);
        painted.samples.push(kept);
        painted.depths.push(depths);
        painted.focus.push(focus);
        painted.sides.push(sides);
    }
    painted
}

fn tile_rect(index: usize, tiles_x: u32, size: (u32, u32)) -> Tile {
    let tx = index as u32 % tiles_x;
    let ty = index as u32 / tiles_x;
    let x = tx * TILE;
    let y = ty * TILE;
    Tile { x, y, width: TILE.min(size.0 - x), height: TILE.min(size.1 - y) }
}

fn resolve_tile(tile: Tile, color: &[[f32; 4]], samples: usize) -> Vec<[f32; 4]> {
    let stride = tile.width as usize * samples;
    let weight = 1.0 / (samples * samples) as f32;
    let mut pixels = Vec::with_capacity((tile.width * tile.height) as usize);
    for rows in color.chunks_exact(stride * samples).take(tile.height as usize) {
        for px in 0..tile.width as usize {
            let mut sum = Vec4::ZERO;
            for row in rows.chunks_exact(stride) {
                for value in &row[px * samples..(px + 1) * samples] {
                    sum += Vec4::from_array(*value);
                }
            }
            pixels.push(if sum.w <= 0.0 { [0.0; 4] } else { (sum * weight).to_array() });
        }
    }
    pixels
}

fn resolve_tile_depth(tile: Tile, depth: &[f32], samples: usize) -> Vec<f32> {
    let stride = tile.width as usize * samples;
    let mut pixels = Vec::with_capacity((tile.width * tile.height) as usize);
    for py in 0..tile.height as usize {
        for px in 0..tile.width as usize {
            let mut closest = 1.0f32;
            for sy in 0..samples {
                for sx in 0..samples {
                    let d = depth[(py * samples + sy) * stride + px * samples + sx];
                    if d < closest {
                        closest = d;
                    }
                }
            }
            pixels.push(closest.clamp(0.0, 1.0));
        }
    }
    pixels
}

type DofTap = (f32, f32, f32);

const DOF_GOLDEN_ANGLE: f32 = 2.399_963_2;

fn dof_spiral(samples: u32) -> Vec<DofTap> {
    (0..samples)
        .map(|i| {
            let r = ((i as f32 + 0.5) / samples as f32).sqrt();
            let (s, c) = (i as f32 * DOF_GOLDEN_ANGLE).sin_cos();
            (r * c, r * s, r)
        })
        .collect()
}

fn default_dof_taps() -> &'static [DofTap] {
    static TAPS: OnceLock<Vec<DofTap>> = OnceLock::new();
    TAPS.get_or_init(|| dof_spiral(DEFAULT_DOF_SAMPLES))
}

pub(crate) fn linearize_depth(d: f32, near: f32, far: f32, ortho: bool) -> f32 {
    let d = d.clamp(0.0, 1.0);
    if ortho { near + d * (far - near) } else { (near * far) / (far - d * (far - near)).max(1e-6) }
}

pub(crate) fn custom_dof_taps(dof: Dof) -> Option<Vec<DofTap>> {
    let round = dof.blades == 0 && dof.squeeze == 1.0;
    if round && dof.samples == DEFAULT_DOF_SAMPLES {
        return None;
    }
    let spiral = dof_spiral(dof.samples);
    Some(if round { spiral } else { spiral.into_iter().map(|tap| shaped_dof_tap(dof, tap)).collect() })
}

fn shaped_dof_tap(dof: Dof, (x, y, r): DofTap) -> DofTap {
    let mut reach = 1.0;
    if dof.blades > 0 {
        let side = TAU / dof.blades as f32;
        let along = ((-x).atan2(-y) - dof.blade_rotation).rem_euclid(side) - side * 0.5;
        reach = (side * 0.5).cos() / along.cos();
    }
    let tap = Vec2::new(-x * reach / dof.squeeze, -y * reach);
    (tap.x, tap.y, r * reach * Vec2::new(x / dof.squeeze, y).length() / Vec2::new(x, y).length())
}

pub(crate) fn compute_coc(linear_depth: f32, dof: Dof, max_blur_px: f32) -> f32 {
    ((linear_depth - dof.focus_distance).abs() * dof.aperture / linear_depth.max(1e-4)).clamp(0.0, 1.0) * max_blur_px
}

fn focus_map(lens: FocusLens, depth: &[f32], layers: &[[f32; 4]], most: f32, threads: usize) -> Vec<(f32, f32)> {
    let mut out = vec![(0.0f32, 0.0f32); depth.len()];
    let chunk_size = depth.len().div_ceil(threads.clamp(1, depth.len().max(1)));
    std::thread::scope(|scope| {
        for (band, slot) in out.chunks_mut(chunk_size.max(1)).enumerate() {
            let start = band * chunk_size.max(1);
            scope.spawn(move || {
                for (offset, cell) in slot.iter_mut().enumerate() {
                    let index = start + offset;
                    let distance = lens.distance(depth[index]);
                    let blur = lens.blur(distance, most);
                    let [blurs, nearness, count, alpha] = layers.get(index).copied().unwrap_or_default();
                    if alpha <= 0.0 || alpha > nearness * distance {
                        *cell = (distance, blur);
                        continue;
                    }
                    let covered = count.min(1.0);
                    let behind = 1.0 - (alpha / covered).min(1.0);
                    *cell = (1.0 / (nearness / covered + behind / distance), blurs / covered * most + behind * blur);
                }
            });
        }
    });
    out
}

fn sample_dof_tap(
    radiance: &[[f32; 4]],
    focus: &[(f32, f32)],
    width: usize,
    height: usize,
    px: f32,
    py: f32,
) -> (Vec4, (f32, f32)) {
    let x = px - 0.5;
    let y = py - 0.5;
    let x0f = x.floor();
    let y0f = y.floor();
    let fx = x - x0f;
    let fy = y - y0f;
    let max_x = width as i64 - 1;
    let max_y = height as i64 - 1;
    let x0 = (x0f as i64).clamp(0, max_x) as usize;
    let x1 = (x0f as i64 + 1).clamp(0, max_x) as usize;
    let y0 = (y0f as i64).clamp(0, max_y) as usize;
    let y1 = (y0f as i64 + 1).clamp(0, max_y) as usize;
    let load = |ix: usize, iy: usize| Vec4::from_array(radiance[iy * width + ix]);
    let top = load(x0, y0).lerp(load(x1, y0), fx);
    let bottom = load(x0, y1).lerp(load(x1, y1), fx);
    let nearest = [(x1, y0), (x0, y1), (x1, y1)]
        .map(|(x, y)| focus[y * width + x])
        .into_iter()
        .fold(focus[y0 * width + x0], |nearest, at| if at.0 < nearest.0 { at } else { nearest });
    (top.lerp(bottom, fy), nearest)
}

const HALF_EFFECT_MIN_RADIUS_PX: f32 = 4.0;
const HALF_DOF_RELATIVE: f32 = 0.05;
const HALF_DOF_ABSOLUTE: f32 = 0.01;

pub(crate) fn coarse_side(side: u32) -> u32 {
    side / 2 + 1
}

pub(crate) fn dof_use_half(dof: Dof, size: (u32, u32)) -> bool {
    size.0 >= 4 && size.1 >= 4 && dof.max_blur * size.1 as f32 > HALF_EFFECT_MIN_RADIUS_PX
}

pub(crate) fn ssao_use_half(ssao: Ssao, projection: Mat4, camera: &Camera, size: (u32, u32)) -> bool {
    if size.0 < 4 || size.1 < 4 {
        return false;
    }
    let p11 = projection.col(1).y.abs();
    let radius_px = if camera.ortho_height.is_some() {
        ssao.radius * p11 * size.1 as f32 * 0.5
    } else {
        let ref_z = (camera.position - camera.target).length().max(camera.near.max(1e-4));
        ssao.radius * p11 * size.1 as f32 * 0.5 / ref_z
    };
    radius_px > HALF_EFFECT_MIN_RADIUS_PX
}

fn dof_needs_full(corners: [[f32; 4]; 4]) -> bool {
    let [a, b, c, d] = corners.map(Vec4::from_array);
    let (low, high) = (a.min(b).min(c).min(d), a.max(b).max(c).max(d));
    (high - low).cmpgt(low * HALF_DOF_RELATIVE + Vec4::splat(HALF_DOF_ABSOLUTE)).any()
}

fn bilateral_dof_weight(center_z: f32, center_coc: f32, sample_z: f32, sample_coc: f32, wb: f32) -> f32 {
    let z_rel = (center_z - sample_z).abs() / center_z.max(sample_z).max(1e-4);
    let coc_rel = (center_coc - sample_coc).abs() / center_coc.max(sample_coc).max(1.0);
    let z_t = z_rel * 20.0;
    let c_t = coc_rel * 4.0;
    wb * (-(z_t * z_t)).exp() * (-(c_t * c_t)).exp()
}

fn gather_dof_pixel(
    radiance: &[[f32; 4]],
    focus: &[(f32, f32)],
    kernel: &[DofTap],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
) -> [f32; 4] {
    let index = y * width + x;
    let center_col = Vec4::from_array(radiance[index]);
    let (center_z, center_coc) = focus[index];
    if center_coc <= 1e-4 {
        return center_col.to_array();
    }
    let cx = x as f32 + 0.5;
    let cy = y as f32 + 0.5;
    let depth_edge = 0.05 * center_z.max(1e-4);
    let mut acc = center_col.max(Vec4::ZERO);
    let mut total_w = 1.0f32;
    for &(ox, oy, r) in kernel {
        let sx = cx + ox * center_coc;
        let sy = cy + oy * center_coc;
        let (sample_col, (sample_z, sample_coc)) = sample_dof_tap(radiance, focus, width, height, sx, sy);
        let sample_col = sample_col.max(Vec4::ZERO);
        let w = if sample_z < center_z {
            let depth_blend = smoothstep(0.0, depth_edge, center_z - sample_z);
            let dist = r * center_coc;
            let fg_w = smoothstep(0.0, 1.0, sample_coc / dist.max(1.0));
            1.0 + (fg_w - 1.0) * depth_blend
        } else {
            1.0
        };
        acc += sample_col * w;
        total_w += w;
    }
    (acc / total_w).to_array()
}

fn apply_dof_full(
    radiance: &[[f32; 4]],
    focus: &[(f32, f32)],
    dof: Dof,
    size: (u32, u32),
    threads: usize,
) -> Vec<[f32; 4]> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let custom = custom_dof_taps(dof);
    let kernel = match &custom {
        Some(taps) => taps.as_slice(),
        None => default_dof_taps(),
    };
    let mut out = vec![[0.0f32; 4]; radiance.len()];
    let rows = height.div_ceil(threads.clamp(1, height));
    std::thread::scope(|scope| {
        for (band, chunk) in out.chunks_mut(rows * width).enumerate() {
            scope.spawn(move || {
                for (offset, cell) in chunk.iter_mut().enumerate() {
                    let index = band * rows * width + offset;
                    *cell = gather_dof_pixel(radiance, focus, kernel, width, height, index % width, index / width);
                }
            });
        }
    });
    out
}

fn apply_dof_half(
    radiance: &[[f32; 4]],
    focus: &[(f32, f32)],
    dof: Dof,
    size: (u32, u32),
    threads: usize,
) -> Vec<[f32; 4]> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let custom = custom_dof_taps(dof);
    let kernel = match &custom {
        Some(taps) => taps.as_slice(),
        None => default_dof_taps(),
    };
    let gw = coarse_side(size.0) as usize;
    let gh = coarse_side(size.1) as usize;
    let mut coarse = vec![[0.0f32; 4]; gw * gh];
    let coarse_rows = gh.div_ceil(threads.clamp(1, gh));
    std::thread::scope(|scope| {
        for (band, chunk) in coarse.chunks_mut(coarse_rows * gw).enumerate() {
            scope.spawn(move || {
                let start_gy = band * coarse_rows;
                for (offset, cell) in chunk.iter_mut().enumerate() {
                    let gy = start_gy + offset / gw;
                    let gx = offset % gw;
                    let sx = (gx * 2).min(width - 1);
                    let sy = (gy * 2).min(height - 1);
                    *cell = gather_dof_pixel(radiance, focus, kernel, width, height, sx, sy);
                }
            });
        }
    });
    let coarse_ref = &coarse;
    let mut out = vec![[0.0f32; 4]; radiance.len()];
    let rows = height.div_ceil(threads.clamp(1, height));
    std::thread::scope(|scope| {
        for (band, chunk) in out.chunks_mut(rows * width).enumerate() {
            scope.spawn(move || {
                for (offset, cell) in chunk.iter_mut().enumerate() {
                    let index = band * rows * width + offset;
                    let (x, y) = (index % width, index / width);
                    let (center_z, center_coc) = focus[index];
                    if center_coc <= 1e-4 {
                        *cell = radiance[index];
                        continue;
                    }
                    let g0x = x / 2;
                    let g0y = y / 2;
                    let g1x = (g0x + 1).min(gw - 1);
                    let g1y = (g0y + 1).min(gh - 1);
                    let x0 = (g0x * 2).min(width - 1);
                    let x1 = (g1x * 2).min(width - 1);
                    let y0 = (g0y * 2).min(height - 1);
                    let y1 = (g1y * 2).min(height - 1);
                    if (x == x0 || x == x1) && (y == y0 || y == y1) {
                        let gx = if x == x0 { g0x } else { g1x };
                        let gy = if y == y0 { g0y } else { g1y };
                        *cell = coarse_ref[gy * gw + gx];
                        continue;
                    }
                    if center_coc <= HALF_EFFECT_MIN_RADIUS_PX {
                        *cell = gather_dof_pixel(radiance, focus, kernel, width, height, x, y);
                        continue;
                    }
                    let tx = if x1 > x0 { (x - x0) as f32 / (x1 - x0) as f32 } else { 0.0 };
                    let ty = if y1 > y0 { (y - y0) as f32 / (y1 - y0) as f32 } else { 0.0 };
                    let (z00, c00) = focus[y0 * width + x0];
                    let (z10, c10) = focus[y0 * width + x1];
                    let (z01, c01) = focus[y1 * width + x0];
                    let (z11, c11) = focus[y1 * width + x1];
                    let w00 = bilateral_dof_weight(center_z, center_coc, z00, c00, (1.0 - tx) * (1.0 - ty));
                    let w10 = bilateral_dof_weight(center_z, center_coc, z10, c10, tx * (1.0 - ty));
                    let w01 = bilateral_dof_weight(center_z, center_coc, z01, c01, (1.0 - tx) * ty);
                    let w11 = bilateral_dof_weight(center_z, center_coc, z11, c11, tx * ty);
                    let wsum = w00 + w10 + w01 + w11;
                    let corners =
                        [g0y * gw + g0x, g0y * gw + g1x, g1y * gw + g0x, g1y * gw + g1x].map(|at| coarse_ref[at]);
                    if wsum < 0.05 || dof_needs_full(corners) {
                        *cell = gather_dof_pixel(radiance, focus, kernel, width, height, x, y);
                    } else {
                        let [c00, c10, c01, c11] = corners.map(Vec4::from_array);
                        let acc = c00 * w00 + c10 * w10 + c01 * w01 + c11 * w11;
                        *cell = (acc / wsum).to_array();
                    }
                }
            });
        }
    });
    out
}

fn apply_dof(radiance: &[[f32; 4]], focus: &[(f32, f32)], dof: Dof, size: (u32, u32), threads: usize) -> Vec<[f32; 4]> {
    if dof_use_half(dof, size) {
        apply_dof_half(radiance, focus, dof, size, threads)
    } else {
        apply_dof_full(radiance, focus, dof, size, threads)
    }
}

struct Look {
    tone: ToneMapping,
    exposure: f32,
    color_space: OutputColorSpace,
    background: Option<Vec4>,
    sky: Option<SkyBackdrop>,
}

pub(crate) const MAX_BLOOM_REACH: usize = 16;
const MAX_BLOOM_LEVEL: u32 = (MAX_SIDE / MAX_BLOOM_REACH as u32).ilog2();
const BLOOM_SPILL_TEXELS: f32 = 4.0;

pub(crate) struct BloomKernel {
    pub(crate) weights: [f32; MAX_BLOOM_REACH + 1],
    pub(crate) reach: usize,
}

impl BloomKernel {
    pub(crate) fn new(radius_px: f32) -> Self {
        let mut weights = [0.0f32; MAX_BLOOM_REACH + 1];
        if radius_px <= 0.0 {
            weights[0] = 1.0;
            return Self { weights, reach: 0 };
        }
        let reach = (radius_px.ceil() as usize).clamp(1, MAX_BLOOM_REACH);
        let mut total = 0.0f32;
        for (distance, weight) in weights.iter_mut().take(reach + 1).enumerate() {
            let x = distance as f32 / radius_px;
            *weight = (-4.5 * x * x).exp();
            total += if distance == 0 { *weight } else { *weight * 2.0 };
        }
        let inv_total = 1.0 / total;
        Self { weights: weights.map(|weight| weight * inv_total), reach }
    }
}

pub(crate) fn bloom_level(radius_px: f32) -> u32 {
    (0..MAX_BLOOM_LEVEL)
        .find(|&level| radius_px / (1u32 << level) as f32 <= MAX_BLOOM_REACH as f32)
        .unwrap_or(MAX_BLOOM_LEVEL)
}

pub(crate) fn halved((width, height): (u32, u32)) -> (u32, u32) {
    (width.div_ceil(2), height.div_ceil(2))
}

fn halving(at: usize, side: usize) -> [(usize, f32); 3] {
    let weights = if side.is_multiple_of(2) {
        [0.0, 0.5, 0.5]
    } else {
        let half = side.div_ceil(2);
        [at, half, half - 1 - at].map(|share| share as f32 / side as f32)
    };
    let first = 2 * at;
    [(first.saturating_sub(1), weights[0]), (first, weights[1]), ((first + 1).min(side - 1), weights[2])]
}

fn halve(source: &[Vec3], size: (u32, u32), threads: usize) -> (Vec<Vec3>, (u32, u32)) {
    let half = halved(size);
    let (width, height) = (size.0 as usize, size.1 as usize);
    let rows = parallel::map(half.1 as usize, threads, |y| {
        let rows = halving(y, height);
        (0..half.0 as usize)
            .map(|x| {
                let columns = halving(x, width);
                let across = |row: usize| {
                    columns.iter().fold(Vec3::ZERO, |sum, &(at, weight)| sum + source[row * width + at] * weight)
                };
                rows.iter().fold(Vec3::ZERO, |sum, &(at, weight)| sum + across(at) * weight)
            })
            .collect::<Vec<_>>()
    });
    (rows.concat(), half)
}

fn enlarge(source: &[Vec3], from: (u32, u32), size: (u32, u32), threads: usize) -> Vec<Vec3> {
    let width = from.0 as usize;
    let between = |at: usize, side: u32, wide: u32| {
        let last = side as usize - 1;
        let place = ((at as f32 + 0.5) * (side as f32 / wide as f32) - 0.5).clamp(0.0, last as f32);
        (place as usize, (place as usize + 1).min(last), place.fract())
    };
    parallel::map(size.1 as usize, threads, |y| {
        let (top, bottom, down) = between(y, from.1, size.1);
        (0..size.0 as usize)
            .map(|x| {
                let (left, right, along) = between(x, from.0, size.0);
                let across = |row: usize| source[row * width + left].lerp(source[row * width + right], along);
                across(top).lerp(across(bottom), down)
            })
            .collect::<Vec<_>>()
    })
    .concat()
}

fn bright(pixel: [f32; 4], exposure: f32, threshold: f32) -> Vec3 {
    if pixel[3] <= 0.0 {
        return Vec3::ZERO;
    }
    let straight = Vec3::new(pixel[0], pixel[1], pixel[2]) * exposure / pixel[3];
    let brightness = straight.max_element();
    let knee = (threshold * 0.25).max(1e-4);
    let soft_raw = (brightness - threshold + knee).clamp(0.0, 2.0 * knee);
    let soft = soft_raw * soft_raw / (4.0 * knee);
    let contribution = soft.max(brightness - threshold) / brightness.max(1e-4);
    straight * contribution.max(0.0) * pixel[3]
}

fn blur_pass(source: &[Vec3], size: (u32, u32), kernel: &BloomKernel, horizontal: bool, threads: usize) -> Vec<Vec3> {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let (center, sides) = (kernel.weights[0], &kernel.weights[1..=kernel.reach]);
    let mut out = vec![Vec3::ZERO; source.len()];
    let rows = height.div_ceil(threads.clamp(1, height));
    std::thread::scope(|scope| {
        for (band, chunk) in out.chunks_mut(rows * width).enumerate() {
            scope.spawn(move || {
                for (offset, cell) in chunk.iter_mut().enumerate() {
                    let (x, y) = ((band * rows * width + offset) % width, (band * rows * width + offset) / width);
                    let (along, limit) = if horizontal { (x, width) } else { (y, height) };
                    let fetch = |at: i64| {
                        if at < 0 || at >= limit as i64 {
                            return Vec3::ZERO;
                        }
                        let at = at as usize;
                        if horizontal { source[y * width + at] } else { source[at * width + x] }
                    };
                    let along = along as i64;
                    let mut sum = fetch(along) * center;
                    for (weight, distance) in sides.iter().zip(1i64..) {
                        sum += (fetch(along - distance) + fetch(along + distance)) * *weight;
                    }
                    *cell = sum;
                }
            });
        }
    });
    out
}

fn glow(radiance: &[[f32; 4]], size: (u32, u32), exposure: f32, bloom: Bloom, threads: usize) -> Vec<Vec3> {
    let mut light: Vec<Vec3> = radiance.iter().map(|pixel| bright(*pixel, exposure, bloom.threshold)).collect();
    let radius_px = bloom.radius * size.1 as f32;
    let level = bloom_level(radius_px);
    let mut small = size;
    for _ in 0..level {
        (light, small) = halve(&light, small, threads);
    }
    let kernel = BloomKernel::new(radius_px / (1u32 << level) as f32);
    let across = blur_pass(&light, small, &kernel, true, threads);
    let blurred = blur_pass(&across, small, &kernel, false, threads);
    if level == 0 { blurred } else { enlarge(&blurred, small, size, threads) }
}

fn finish(radiance: &[[f32; 4]], size: (u32, u32), look: Look, bloom: Option<Bloom>, threads: usize) -> Image {
    let glow = bloom.map(|bloom| (glow(radiance, size, look.exposure, bloom, threads), bloom.intensity));
    let (width, height) = (size.0 as usize, size.1 as usize);
    let mut rgba = vec![0u8; radiance.len() * 4];
    let rows = height.div_ceil(threads.clamp(1, height));
    let glow_ref = glow.as_ref();
    let look_ref = &look;
    let plain = glow.is_none() && look.sky.is_none();
    std::thread::scope(|scope| {
        for (band, chunk) in rgba.chunks_mut(rows * width * 4).enumerate() {
            scope.spawn(move || {
                let start_y = band * rows;
                for (row_offset, dst_row) in chunk.chunks_exact_mut(width * 4).enumerate() {
                    let y = start_y + row_offset;
                    let row_start = y * width;
                    let mut last = ([f32::NAN; 4], [0u8; 4]);
                    for (x, out) in dst_row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let index = row_start + x;
                        let pixel = radiance[index];
                        if plain && pixel == last.0 {
                            *out = last.1;
                            continue;
                        }
                        let mut rgb = Vec3::new(pixel[0], pixel[1], pixel[2]) * look_ref.exposure;
                        let mut alpha = pixel[3];
                        if let Some((glow_buf, intensity)) = glow_ref {
                            let light = glow_buf[index] * *intensity;
                            rgb += light;
                            alpha = (alpha + light.max_element() * (1.0 - alpha)).clamp(0.0, 1.0);
                        }
                        let sky = look_ref
                            .sky
                            .as_ref()
                            .map(|sky| if alpha < 1.0 { sky.radiance(x as u32, y as u32, size) } else { Vec3::ZERO });
                        *out = encode_pixel(rgb, alpha, look_ref, sky);
                        last = (pixel, *out);
                    }
                }
            });
        }
    });
    Image { width: size.0, height: size.1, rgba }
}

fn grain_hash(px: u32, py: u32, seed: u32) -> f32 {
    let mut h = px.wrapping_mul(0x9E37_79B1) ^ py.wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^= h >> 16;
    (h >> 8) as f32 * (2.0 / 16_777_215.0) - 1.0
}

fn sample_post_channel(rgba: &[u8], width: usize, height: usize, uv: Vec2, channel: usize) -> f32 {
    let fx = uv.x * width as f32 - 0.5;
    let fy = uv.y * height as f32 - 0.5;
    let x0 = fx.floor() as i32;
    let y0 = fy.floor() as i32;
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let max_x = width as i32 - 1;
    let max_y = height as i32 - 1;
    let fetch = |x: i32, y: i32| {
        let cx = x.clamp(0, max_x) as usize;
        let cy = y.clamp(0, max_y) as usize;
        f32::from(rgba[(cy * width + cx) * 4 + channel]) / 255.0
    };
    let c00 = fetch(x0, y0);
    let c10 = fetch(x0 + 1, y0);
    let c01 = fetch(x0, y0 + 1);
    let c11 = fetch(x0 + 1, y0 + 1);
    let top = c00 + (c10 - c00) * tx;
    let bottom = c01 + (c11 - c01) * tx;
    top + (bottom - top) * ty
}

pub(crate) fn halation_steps((width, height): (u32, u32)) -> (i32, i32) {
    let radius = (0.015 * width.min(height) as f32).round().max(1.0);
    (radius as i32, (radius * std::f32::consts::FRAC_1_SQRT_2).round() as i32)
}

fn apply_post(image: &Image, post: &PostFx, threads: usize) -> Image {
    let (width, height) = (image.width as usize, image.height as usize);
    let max_x = width as i32 - 1;
    let max_y = height as i32 - 1;
    let inv_size = Vec2::new(1.0 / width as f32, 1.0 / height as f32);
    let rows = height.div_ceil(threads.clamp(1, height));
    let has_pre = post.glitch > 0.0 || post.fxaa || post.smaa || post.sharpen > 0.0;
    let pre_buf: Option<Vec<u8>> = has_pre.then(|| {
        let raw = &image.rgba;
        let mut mid = vec![0u8; raw.len()];
        std::thread::scope(|scope| {
            for (band, chunk) in mid.chunks_mut(rows * width * 4).enumerate() {
                scope.spawn(move || {
                    let start_y = band * rows;
                    let load_rgb = |x: i32, y: i32| {
                        let cx = x.clamp(0, max_x) as usize;
                        let cy = y.clamp(0, max_y) as usize;
                        let si = (cy * width + cx) * 4;
                        Vec3::new(
                            f32::from(raw[si]) / 255.0,
                            f32::from(raw[si + 1]) / 255.0,
                            f32::from(raw[si + 2]) / 255.0,
                        )
                    };
                    let luma = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
                    for (row_offset, dst_row) in chunk.chunks_exact_mut(width * 4).enumerate() {
                        let py = start_y + row_offset;
                        for (px, dst) in dst_row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                            let idx = (py * width + px) * 4;
                            let uv = Vec2::new(px as f32 + 0.5, py as f32 + 0.5) * inv_size;
                            let mut rgb = load_rgb(px as i32, py as i32);
                            if post.glitch > 0.0 {
                                let slice = (uv.y * 24.0).floor();
                                let h = ((slice + post.glitch_seed * 17.0) * 127.1 + 311.7).sin() * 43_758.547;
                                let h = h.fract().rem_euclid(1.0);
                                let shift = if (h - 0.5).abs() > (0.5 - 0.35 * post.glitch.min(1.0)) {
                                    (h - 0.5) * 0.08 * post.glitch
                                } else {
                                    0.0
                                };
                                let split = post.glitch * 0.015;
                                let uv_r = Vec2::new((uv.x + shift + split).clamp(0.0, 1.0), uv.y);
                                let uv_g = Vec2::new((uv.x + shift).clamp(0.0, 1.0), uv.y);
                                let uv_b = Vec2::new((uv.x + shift - split).clamp(0.0, 1.0), uv.y);
                                rgb = Vec3::new(
                                    sample_post_channel(raw, width, height, uv_r, 0),
                                    sample_post_channel(raw, width, height, uv_g, 1),
                                    sample_post_channel(raw, width, height, uv_b, 2),
                                );
                            }
                            if post.fxaa {
                                let n = load_rgb(px as i32, py as i32 - 1);
                                let s = load_rgb(px as i32, py as i32 + 1);
                                let e = load_rgb(px as i32 + 1, py as i32);
                                let w = load_rgb(px as i32 - 1, py as i32);
                                let (lc, ln, ls, le, lw) = (luma(rgb), luma(n), luma(s), luma(e), luma(w));
                                let l_min = lc.min(ln.min(ls).min(le.min(lw)));
                                let l_max = lc.max(ln.max(ls).max(le.max(lw)));
                                if l_max - l_min > 0.0312f32.max(l_max * 0.125) {
                                    let dir = Vec2::new(-(ln - ls), le - lw);
                                    let dir_len = (dir.x.abs() + dir.y.abs()).max(1e-4);
                                    let off = (dir / dir_len).clamp(Vec2::splat(-1.0), Vec2::splat(1.0)) * inv_size;
                                    let a_uv = (uv - off * 0.5).clamp(Vec2::ZERO, Vec2::ONE);
                                    let b_uv = (uv + off * 0.5).clamp(Vec2::ZERO, Vec2::ONE);
                                    let a = Vec3::new(
                                        sample_post_channel(raw, width, height, a_uv, 0),
                                        sample_post_channel(raw, width, height, a_uv, 1),
                                        sample_post_channel(raw, width, height, a_uv, 2),
                                    );
                                    let b = Vec3::new(
                                        sample_post_channel(raw, width, height, b_uv, 0),
                                        sample_post_channel(raw, width, height, b_uv, 1),
                                        sample_post_channel(raw, width, height, b_uv, 2),
                                    );
                                    rgb = rgb.lerp((a + b) * 0.5, 0.75);
                                }
                            }
                            if post.smaa {
                                let threshold = 0.05f32;
                                let n = load_rgb(px as i32, py as i32 - 1);
                                let s = load_rgb(px as i32, py as i32 + 1);
                                let e = load_rgb(px as i32 + 1, py as i32);
                                let w = load_rgb(px as i32 - 1, py as i32);
                                let lc = luma(rgb);
                                let (top, bottom) = ((lc - luma(n)).abs(), (lc - luma(s)).abs());
                                let (left, right) = ((lc - luma(w)).abs(), (lc - luma(e)).abs());
                                let (max_h, max_v) = (top.max(bottom), left.max(right));
                                if max_h.max(max_v) >= threshold {
                                    let (step_along, step_across, neighbor) = if max_h >= max_v {
                                        if top >= bottom { ((1, 0), (0, -1), n) } else { ((1, 0), (0, 1), s) }
                                    } else if left >= right {
                                        ((0, 1), (-1, 0), w)
                                    } else {
                                        ((0, 1), (1, 0), e)
                                    };
                                    let (mut d_neg, mut end_neg) = (0.0f32, 0.0f32);
                                    for i in 1..=8 {
                                        let (qx, qy) = (px as i32 - step_along.0 * i, py as i32 - step_along.1 * i);
                                        let la = luma(load_rgb(qx, qy));
                                        let lb = luma(load_rgb(qx + step_across.0, qy + step_across.1));
                                        if (la - lb).abs() < threshold {
                                            let lc_end = luma(load_rgb(qx + step_along.0, qy + step_along.1));
                                            if (lc_end - la).abs() >= threshold {
                                                end_neg = 1.0;
                                            }
                                            break;
                                        }
                                        d_neg = i as f32;
                                    }
                                    let (mut d_pos, mut end_pos) = (0.0f32, 0.0f32);
                                    for i in 1..=8 {
                                        let (qx, qy) = (px as i32 + step_along.0 * i, py as i32 + step_along.1 * i);
                                        let la = luma(load_rgb(qx, qy));
                                        let lb = luma(load_rgb(qx + step_across.0, qy + step_across.1));
                                        if (la - lb).abs() < threshold {
                                            let lc_end = luma(load_rgb(qx - step_along.0, qy - step_along.1));
                                            if (lc_end - la).abs() >= threshold {
                                                end_pos = 1.0;
                                            }
                                            break;
                                        }
                                        d_pos = i as f32;
                                    }
                                    let span = d_neg + d_pos + 1.0;
                                    let dist_nearest = d_neg.min(d_pos);
                                    let near_cross = if d_neg <= d_pos { end_neg } else { end_pos };
                                    let area = (0.5 - (dist_nearest + 0.5) / span.max(1.0)).clamp(0.0, 0.5);
                                    let weight = area * (0.5 + 0.5 * near_cross);
                                    rgb = rgb.lerp(neighbor, weight);
                                }
                            }
                            if post.sharpen > 0.0 {
                                let blur = (load_rgb(px as i32, py as i32 - 1)
                                    + load_rgb(px as i32, py as i32 + 1)
                                    + load_rgb(px as i32 + 1, py as i32)
                                    + load_rgb(px as i32 - 1, py as i32))
                                    * 0.25;
                                rgb = (rgb + (rgb - blur) * post.sharpen).clamp(Vec3::ZERO, Vec3::ONE);
                            }
                            dst[0] = (rgb.x * 255.0).round() as u8;
                            dst[1] = (rgb.y * 255.0).round() as u8;
                            dst[2] = (rgb.z * 255.0).round() as u8;
                            dst[3] = raw[idx + 3];
                        }
                    }
                });
            }
        });
        mid
    });
    let src = pre_buf.as_deref().unwrap_or(&image.rgba);
    let mut out = vec![0u8; src.len()];
    let sqrt2 = std::f32::consts::SQRT_2;
    let (s, d) = halation_steps((image.width, image.height));
    let halation_taps = [(s, 0), (d, d), (0, s), (-d, d), (-s, 0), (-d, -d), (0, -s), (d, -d)];
    let srgb_lut = crate::scene::srgb_u8_to_linear_lut();
    let lut = post.lut.as_deref().filter(|_| post.lut_intensity > 0.0);
    std::thread::scope(|scope| {
        for (band, chunk) in out.chunks_mut(rows * width * 4).enumerate() {
            scope.spawn(move || {
                let start_y = band * rows;
                for (row_offset, dst_row) in chunk.chunks_exact_mut(width * 4).enumerate() {
                    let py = start_y + row_offset;
                    for (px, dst) in dst_row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let idx = (py * width + px) * 4;
                        let center_r = f32::from(src[idx]) / 255.0;
                        let center_g = f32::from(src[idx + 1]) / 255.0;
                        let center_b = f32::from(src[idx + 2]) / 255.0;
                        let uv = Vec2::new(px as f32 + 0.5, py as f32 + 0.5) * inv_size;
                        let mut rgb = if post.chromatic_aberration > 0.0 {
                            let dir = uv - Vec2::splat(0.5);
                            let uv_r = (uv + dir * post.chromatic_aberration).clamp(Vec2::ZERO, Vec2::ONE);
                            let uv_b = (uv - dir * post.chromatic_aberration).clamp(Vec2::ZERO, Vec2::ONE);
                            Vec3::new(
                                sample_post_channel(src, width, height, uv_r, 0),
                                center_g,
                                sample_post_channel(src, width, height, uv_b, 2),
                            )
                        } else {
                            Vec3::new(center_r, center_g, center_b)
                        };
                        if post.halation > 0.0 {
                            let mut excess_sum = 0.0f32;
                            for &(ox, oy) in &halation_taps {
                                let sx = (px as i32 + ox).clamp(0, max_x) as usize;
                                let sy = (py as i32 + oy).clamp(0, max_y) as usize;
                                let sidx = (sy * width + sx) * 4;
                                let c = Vec3::new(
                                    srgb_lut[usize::from(src[sidx])],
                                    srgb_lut[usize::from(src[sidx + 1])],
                                    srgb_lut[usize::from(src[sidx + 2])],
                                );
                                let lum = c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
                                excess_sum += (lum - post.halation_threshold).max(0.0);
                            }
                            let avg_excess = excess_sum * 0.125;
                            rgb = (rgb + Vec3::new(1.0, 0.35, 0.12) * (avg_excess * post.halation))
                                .clamp(Vec3::ZERO, Vec3::ONE);
                        }
                        if post.anamorphic_intensity > 0.0 && post.anamorphic_length > 0.0 {
                            let raw_t = post.anamorphic_threshold.max(0.0);
                            let ldr_t = raw_t / (1.0 + raw_t);
                            let inv_headroom = 1.0 / (1.0 - ldr_t).max(0.1);
                            let mut streak = 0.0f32;
                            let mut weight_sum = 0.0f32;
                            for i in -8..=8 {
                                let t = i as f32 * 0.125;
                                let w = 1.0 - t.abs() * 0.75;
                                let suv = Vec2::new((uv.x + t * post.anamorphic_length).clamp(0.0, 1.0), uv.y);
                                let s = Vec3::new(
                                    crate::scene::srgb_to_linear(sample_post_channel(src, width, height, suv, 0)),
                                    crate::scene::srgb_to_linear(sample_post_channel(src, width, height, suv, 1)),
                                    crate::scene::srgb_to_linear(sample_post_channel(src, width, height, suv, 2)),
                                );
                                let lum = s.dot(Vec3::new(0.2126, 0.7152, 0.0722));
                                streak += (lum - ldr_t).max(0.0) * inv_headroom * w;
                                weight_sum += w;
                            }
                            streak /= weight_sum.max(1e-4);
                            rgb = (rgb + post.anamorphic_color * (streak * post.anamorphic_intensity))
                                .clamp(Vec3::ZERO, Vec3::ONE);
                        }
                        if post.tilt_shift_blur > 0.0 {
                            let dist = (uv.y - post.tilt_shift_focus).abs();
                            let half_range = post.tilt_shift_range.max(0.01) * 0.5;
                            let blend = smoothstep(half_range, half_range + 0.25, dist);
                            if blend > 0.0 {
                                let radius = (post.tilt_shift_blur * blend * 4.0).round() as i32;
                                if radius > 0 {
                                    let mut sum = Vec3::ZERO;
                                    let mut count = 0.0f32;
                                    for oy in -1..=1 {
                                        for ox in -1..=1 {
                                            let sx = (px as i32 + ox * radius).clamp(0, max_x) as usize;
                                            let sy = (py as i32 + oy * radius).clamp(0, max_y) as usize;
                                            let si = (sy * width + sx) * 4;
                                            sum += Vec3::new(
                                                f32::from(src[si]) / 255.0,
                                                f32::from(src[si + 1]) / 255.0,
                                                f32::from(src[si + 2]) / 255.0,
                                            );
                                            count += 1.0;
                                        }
                                    }
                                    rgb = rgb.lerp(sum / count, blend);
                                }
                            }
                        }
                        if post.contrast != 1.0 {
                            rgb = ((rgb - Vec3::splat(0.5)) * post.contrast + Vec3::splat(0.5))
                                .clamp(Vec3::ZERO, Vec3::ONE);
                        }
                        if post.saturation != 1.0 {
                            let luma = rgb.dot(Vec3::new(0.2126, 0.7152, 0.0722));
                            rgb = (Vec3::splat(luma) + (rgb - Vec3::splat(luma)) * post.saturation)
                                .clamp(Vec3::ZERO, Vec3::ONE);
                        }
                        if let Some(lut) = lut {
                            let graded = lut.sample(rgb).clamp(Vec3::ZERO, Vec3::ONE);
                            rgb = rgb.lerp(graded, post.lut_intensity);
                        }
                        if post.outline_thickness > 0.0 {
                            let r = post.outline_thickness.round_ties_even().max(1.0) as i32;
                            let lum_at = |x: i32, y: i32| {
                                let cx = x.clamp(0, max_x) as usize;
                                let cy = y.clamp(0, max_y) as usize;
                                let si = (cy * width + cx) * 4;
                                (f32::from(src[si]) * 0.2126
                                    + f32::from(src[si + 1]) * 0.7152
                                    + f32::from(src[si + 2]) * 0.0722)
                                    / 255.0
                            };
                            let (x, y) = (px as i32, py as i32);
                            let across = |row: i32| lum_at(x + r, row) - lum_at(x - r, row);
                            let down = |column: i32| lum_at(column, y + r) - lum_at(column, y - r);
                            let gx = across(y - r) + 2.0 * across(y) + across(y + r);
                            let gy = down(x - r) + 2.0 * down(x) + down(x + r);
                            let edge = (gx * gx + gy * gy).sqrt();
                            let ink = ((edge - post.outline_threshold) * 4.0).clamp(0.0, 1.0);
                            rgb = rgb.lerp(post.outline_color, ink);
                        }
                        if post.halftone_scale > 0.0 {
                            let cell = post.halftone_scale.max(2.0);
                            let (sin_a, cos_a) = post.halftone_angle.sin_cos();
                            let rx = (px as f32 * cos_a - py as f32 * sin_a) / cell;
                            let ry = (px as f32 * sin_a + py as f32 * cos_a) / cell;
                            let gx = rx.fract() - 0.5;
                            let gy = ry.fract() - 0.5;
                            let dist = (gx * gx + gy * gy).sqrt() * 2.0;
                            let lum = rgb.dot(Vec3::new(0.2126, 0.7152, 0.0722));
                            let radius = (1.0 - lum).max(0.0).sqrt() * post.halftone_dot_size.max(0.1);
                            let dot = smoothstep(radius - 0.1, radius + 0.1, dist);
                            rgb = rgb.lerp(rgb * dot, 0.5);
                        }
                        if post.vignette > 0.0 {
                            let radius = (uv * 2.0 - Vec2::ONE).length() / sqrt2;
                            let factor = 1.0 - post.vignette * smoothstep(0.35, 1.0, radius);
                            rgb *= factor;
                        }
                        if post.grain > 0.0 {
                            let noise = grain_hash(px as u32, py as u32, post.grain_seed) * post.grain;
                            rgb = (rgb + Vec3::splat(noise)).clamp(Vec3::ZERO, Vec3::ONE);
                        }
                        dst[0] = (rgb.x * 255.0).round() as u8;
                        dst[1] = (rgb.y * 255.0).round() as u8;
                        dst[2] = (rgb.z * 255.0).round() as u8;
                        dst[3] = src[idx + 3];
                    }
                }
            });
        }
    });
    Image { width: image.width, height: image.height, rgba: out }
}

const SRGB_STEPS: usize = 1 << 15;

fn srgb_curve() -> &'static [u8] {
    static CURVE: OnceLock<Vec<u8>> = OnceLock::new();
    CURVE.get_or_init(|| {
        (0..=SRGB_STEPS).map(|step| (linear_to_srgb(step as f32 / SRGB_STEPS as f32) * 255.0).round() as u8).collect()
    })
}

fn encode_pixel(premultiplied: Vec3, alpha: f32, look: &Look, sky: Option<Vec3>) -> [u8; 4] {
    let scene = if alpha > 0.0 { tone_map(look.tone, premultiplied / alpha) * alpha } else { Vec3::ZERO };
    let (rgb, alpha) = match sky {
        Some(radiance) => (scene + tone_map(look.tone, radiance * look.exposure) * (1.0 - alpha), 1.0),
        None => match look.background {
            Some(backdrop) => {
                let behind = 1.0 - alpha;
                (scene + backdrop.truncate() * backdrop.w * behind, alpha + backdrop.w * behind)
            }
            None => (scene, alpha),
        },
    };
    let straight = if alpha > 0.0 { rgb / alpha } else { Vec3::ZERO };
    let mapped = linear_srgb_to_output(straight, look.color_space);
    let curve = srgb_curve();
    let encode = |channel: f32| curve[(channel.clamp(0.0, 1.0) * SRGB_STEPS as f32 + 0.5) as usize];
    [encode(mapped.x), encode(mapped.y), encode(mapped.z), (alpha.clamp(0.0, 1.0) * 255.0).round() as u8]
}

fn linear_srgb_to_output(color: Vec3, space: OutputColorSpace) -> Vec3 {
    match space {
        OutputColorSpace::Srgb => color,
        OutputColorSpace::DisplayP3 => {
            let m = Mat3::from_cols(
                Vec3::new(0.822_462_1, 0.033_194_1, 0.017_082_7),
                Vec3::new(0.177_538, 0.966_805_8, 0.072_397_4),
                Vec3::new(0.0, 0.0, 0.910_519_9),
            );
            (m * color).clamp(Vec3::ZERO, Vec3::ONE)
        }
        OutputColorSpace::Rec2020 => {
            let m = Mat3::from_cols(
                Vec3::new(0.627_404, 0.069_097, 0.016_391_6),
                Vec3::new(0.329_282, 0.919_540, 0.088_013_2),
                Vec3::new(0.043_313_6, 0.011_361_2, 0.895_595),
            );
            (m * color).clamp(Vec3::ZERO, Vec3::ONE)
        }
    }
}

fn compose_tiles<T: Copy + Default>(tiles: &[Vec<T>], size: (u32, u32)) -> Vec<T> {
    let tiles_x = size.0.div_ceil(TILE);
    let mut out = vec![T::default(); size.0 as usize * size.1 as usize];
    for (index, pixels) in tiles.iter().enumerate() {
        let tile = tile_rect(index, tiles_x, size);
        for py in 0..tile.height {
            for px in 0..tile.width {
                let offset = (tile.y + py) as usize * size.0 as usize + (tile.x + px) as usize;
                out[offset] = pixels[(py * tile.width + px) as usize];
            }
        }
    }
    out
}

const SSAO_KERNEL: [Vec3; 16] = [
    Vec3::new(0.0230965, 0.0000000, 0.0981993),
    Vec3::new(-0.0311263, 0.0285143, 0.0993111),
    Vec3::new(0.0053103, -0.0605076, 0.1057732),
    Vec3::new(0.0505550, 0.0659401, 0.116465),
    Vec3::new(-0.1093754, -0.0193470, 0.130266),
    Vec3::new(0.1229892, -0.0782357, 0.1460555),
    Vec3::new(-0.0487712, 0.1814266, 0.1627129),
    Vec3::new(-0.1096283, -0.2110827, 0.1791176),
    Vec3::new(0.2780533, 0.1015446, 0.194149),
    Vec3::new(-0.3350769, 0.1383149, 0.2066866),
    Vec3::new(0.1853637, -0.3961114, 0.2156096),
    Vec3::new(0.1557564, 0.4965761, 0.2197975),
    Vec3::new(-0.5291467, -0.3066513, 0.2181297),
    Vec3::new(0.6939113, -0.1525545, 0.2094856),
    Vec3::new(-0.4697224, 0.6681318, 0.1927446),
    Vec3::new(-0.1194877, -0.9220786, 0.166786),
];

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

const SSAO_SPATIAL_WEIGHTS: [f32; 4] = [1.0, 0.778_800_8, 0.367_879_45, 0.105_399_22];

fn apply_ssao(
    radiance: &mut [[f32; 4]],
    depth: &[f32],
    size: (u32, u32),
    projection: Mat4,
    ssao: Ssao,
    gtao: bool,
    ortho: bool,
    half: bool,
    threads: usize,
) {
    let (width, height) = (size.0 as usize, size.1 as usize);
    let p00 = projection.col(0).x;
    let p11 = projection.col(1).y;
    let p22 = projection.col(2).z;
    let p32 = projection.col(3).z;
    let inv_p00 = 1.0 / p00;
    let inv_p11 = 1.0 / p11;

    let view_z = |d: f32| if ortho { (d - p32) / p22 } else { -p32 / (d + p22) };
    let view_pos = |px: usize, py: usize, d: f32| {
        let u = (px as f32 + 0.5) / width as f32;
        let v = (py as f32 + 0.5) / height as f32;
        let ndc_x = u * 2.0 - 1.0;
        let ndc_y = 1.0 - v * 2.0;
        let vz = view_z(d);
        if ortho {
            Vec3::new(ndc_x * inv_p00, ndc_y * inv_p11, vz)
        } else {
            Vec3::new(ndc_x * inv_p00 * (-vz), ndc_y * inv_p11 * (-vz), vz)
        }
    };
    let project_uv = |p: Vec3| {
        let (ndc_x, ndc_y) = if ortho { (p.x * p00, p.y * p11) } else { (p.x * p00 / (-p.z), p.y * p11 / (-p.z)) };
        Vec2::new(ndc_x * 0.5 + 0.5, 0.5 - ndc_y * 0.5)
    };
    let load = |px: usize, py: usize| depth[py * width + px];
    let eval_occ = |px: usize, py: usize| -> f32 {
        let dc = load(px, py);
        if dc >= 1.0 {
            return 0.0;
        }
        let p = view_pos(px, py, dc);
        let ok_l = px > 0 && load(px - 1, py) < 1.0;
        let ok_r = px + 1 < width && load(px + 1, py) < 1.0;
        let dp_dx = match (ok_l, ok_r) {
            (true, true) => {
                let dl = load(px - 1, py);
                let dr = load(px + 1, py);
                if (dr - dc).abs() < (dc - dl).abs() {
                    view_pos(px + 1, py, dr) - p
                } else {
                    p - view_pos(px - 1, py, dl)
                }
            }
            (false, true) => view_pos(px + 1, py, load(px + 1, py)) - p,
            (true, false) => p - view_pos(px - 1, py, load(px - 1, py)),
            (false, false) => Vec3::new(1e-4, 0.0, 0.0),
        };
        let ok_u = py > 0 && load(px, py - 1) < 1.0;
        let ok_d = py + 1 < height && load(px, py + 1) < 1.0;
        let dp_dy = match (ok_u, ok_d) {
            (true, true) => {
                let du = load(px, py - 1);
                let dd = load(px, py + 1);
                if (du - dc).abs() < (dc - dd).abs() {
                    view_pos(px, py - 1, du) - p
                } else {
                    p - view_pos(px, py + 1, dd)
                }
            }
            (false, true) => p - view_pos(px, py + 1, load(px, py + 1)),
            (true, false) => view_pos(px, py - 1, load(px, py - 1)) - p,
            (false, false) => Vec3::new(0.0, 1e-4, 0.0),
        };
        let normal = dp_dx.cross(dp_dy).normalize_or(Vec3::Z);
        let noise = (52.982918 * (0.06711056 * px as f32 + 0.00583715 * py as f32).fract()).fract();
        if gtao {
            let view_dir = if ortho { Vec3::Z } else { (-p).normalize_or(Vec3::Z) };
            let proj_scale =
                if ortho { p11 * height as f32 * 0.5 } else { p11 * height as f32 * 0.5 / (-p.z).max(1e-4) };
            let screen_radius = (ssao.radius * proj_scale).clamp(2.0, 64.0);
            let max_dist = (ssao.radius * 2.0).max(1e-4);
            let mut vis_sum = 0.0f32;
            for s in 0..4u32 {
                let phi = (noise + s as f32 * 0.25) * std::f32::consts::PI;
                let (sin_p, cos_p) = phi.sin_cos();
                let slice_n = Vec3::new(cos_p, -sin_p, 0.0).cross(view_dir).normalize_or(Vec3::Y);
                let proj_n = normal - slice_n * normal.dot(slice_n);
                let proj_n_len = proj_n.length();
                if proj_n_len < 1e-5 {
                    vis_sum += 1.0;
                    continue;
                }
                let ortho_dir = view_dir.cross(slice_n).normalize_or(Vec3::X);
                let cos_n = (proj_n.dot(view_dir) / proj_n_len).clamp(-1.0, 1.0);
                let sign = if proj_n.dot(ortho_dir) >= 0.0 { 1.0 } else { -1.0 };
                let n_angle = sign * cos_n.acos();
                let (mut h1, mut h2) = (-1.0f32, -1.0f32);
                for step in 1..=4u32 {
                    let step_px = (step as f32 * (screen_radius * 0.25)).max(1.0);
                    let ox = (cos_p * step_px).round() as isize;
                    let oy = (sin_p * step_px).round() as isize;
                    for (dx, dy, slot) in [(ox, oy, &mut h1), (-ox, -oy, &mut h2)] {
                        let sx = px as isize + dx;
                        let sy = py as isize + dy;
                        if sx >= 0 && sx < width as isize && sy >= 0 && sy < height as isize {
                            let sd = load(sx as usize, sy as usize);
                            if sd < 1.0 {
                                let v = view_pos(sx as usize, sy as usize, sd) - p;
                                let dist = v.length();
                                if dist > 1e-4 && dist < max_dist {
                                    let ratio = dist / max_dist;
                                    let falloff = (1.0 - ratio * ratio).clamp(0.0, 1.0);
                                    let hcos = (v / dist).dot(view_dir) - ssao.bias;
                                    *slot = (*slot).max(-1.0 + (hcos + 1.0) * falloff);
                                }
                            }
                        }
                    }
                }
                let a1 = n_angle + (-h2.clamp(-1.0, 1.0).acos() - n_angle).max(-std::f32::consts::FRAC_PI_2);
                let a2 = n_angle + (h1.clamp(-1.0, 1.0).acos() - n_angle).min(std::f32::consts::FRAC_PI_2);
                let sin_n = n_angle.sin();
                let vis1 = 0.25 * (-(2.0 * a1 - n_angle).cos() + cos_n + 2.0 * a1 * sin_n);
                let vis2 = 0.25 * (-(2.0 * a2 - n_angle).cos() + cos_n + 2.0 * a2 * sin_n);
                vis_sum += proj_n_len * (vis1 + vis2).clamp(0.0, 1.0);
            }
            return (1.0 - (vis_sum * 0.25).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        }
        let (sin_a, cos_a) = (noise * TAU).sin_cos();
        let rvec = Vec3::new(cos_a, sin_a, 0.0);
        let mut tangent = rvec - normal * normal.dot(rvec);
        if tangent.length_squared() < 1e-8 {
            let fallback = if normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            tangent = fallback - normal * normal.dot(fallback);
        }
        let tangent = tangent.normalize_or(Vec3::X);
        let bitangent = normal.cross(tangent);
        let mut occlusion = 0.0f32;
        for k in SSAO_KERNEL {
            let sample_pos = p + (tangent * k.x + bitangent * k.y + normal * k.z) * ssao.radius;
            if !ortho && sample_pos.z >= -1e-4 {
                continue;
            }
            let suv = project_uv(sample_pos);
            if suv.x < 0.0 || suv.x >= 1.0 || suv.y < 0.0 || suv.y >= 1.0 {
                continue;
            }
            let sx = (suv.x * width as f32).floor().clamp(0.0, (width - 1) as f32) as usize;
            let sy = (suv.y * height as f32).floor().clamp(0.0, (height - 1) as f32) as usize;
            let sd = load(sx, sy);
            if sd >= 1.0 {
                continue;
            }
            let sz = view_z(sd);
            if sz >= sample_pos.z + ssao.bias {
                let range_check = smoothstep(0.0, 1.0, ssao.radius / (p.z - sz).abs().max(1e-4));
                occlusion += range_check;
            }
        }
        (occlusion / 16.0).clamp(0.0, 1.0)
    };

    let rows = height.div_ceil(threads.clamp(1, height));
    let inv_scale = 1.0 / (ssao.radius * 0.5).max(1e-4);
    let eval_ref = &eval_occ;
    if !half {
        let mut occ = vec![0.0f32; radiance.len()];
        std::thread::scope(|scope| {
            for (band, chunk) in occ.chunks_mut(rows * width).enumerate() {
                scope.spawn(move || {
                    for (offset, cell) in chunk.iter_mut().enumerate() {
                        let index = band * rows * width + offset;
                        *cell = eval_ref(index % width, index / width);
                    }
                });
            }
        });
        let occ_ref = &occ;
        std::thread::scope(|scope| {
            for (band, chunk) in radiance.chunks_mut(rows * width).enumerate() {
                scope.spawn(move || {
                    for (offset, pixel) in chunk.iter_mut().enumerate() {
                        let index = band * rows * width + offset;
                        let (px, py) = (index % width, index / width);
                        let dc = load(px, py);
                        if dc >= 1.0 {
                            continue;
                        }
                        let vzc = view_z(dc);
                        let mut sum = 0.0f32;
                        let mut wsum = 0.0f32;
                        for dy in -1..=1isize {
                            let ny = (py as isize + dy).clamp(0, height as isize - 1) as usize;
                            for dx in -1..=1isize {
                                let nx = (px as isize + dx).clamp(0, width as isize - 1) as usize;
                                let dn = load(nx, ny);
                                if dn < 1.0 {
                                    let vzn = view_z(dn);
                                    let diff = (vzc - vzn).abs() * inv_scale;
                                    let weight = (-2.0 * diff * diff).exp();
                                    sum += occ_ref[ny * width + nx] * weight;
                                    wsum += weight;
                                }
                            }
                        }
                        let blurred = sum / wsum.max(1e-4);
                        let ao = (1.0 - blurred * ssao.intensity).clamp(0.0, 1.0);
                        pixel[0] *= ao;
                        pixel[1] *= ao;
                        pixel[2] *= ao;
                    }
                });
            }
        });
        return;
    }

    let gw = coarse_side(size.0) as usize;
    let gh = coarse_side(size.1) as usize;
    let mut coarse = vec![(0.0f32, f32::NAN); gw * gh];
    let coarse_rows = gh.div_ceil(threads.clamp(1, gh));
    std::thread::scope(|scope| {
        for (band, chunk) in coarse.chunks_mut(coarse_rows * gw).enumerate() {
            scope.spawn(move || {
                let start_gy = band * coarse_rows;
                for (offset, cell) in chunk.iter_mut().enumerate() {
                    let gy = start_gy + offset / gw;
                    let gx = offset % gw;
                    let sx = (gx * 2).min(width - 1);
                    let sy = (gy * 2).min(height - 1);
                    let dc = load(sx, sy);
                    if dc < 1.0 {
                        *cell = (eval_ref(sx, sy), view_z(dc));
                    }
                }
            });
        }
    });
    let coarse_ref = &coarse;
    std::thread::scope(|scope| {
        for (band, chunk) in radiance.chunks_mut(rows * width).enumerate() {
            scope.spawn(move || {
                for (offset, pixel) in chunk.iter_mut().enumerate() {
                    let index = band * rows * width + offset;
                    let (px, py) = (index % width, index / width);
                    let dc = load(px, py);
                    if dc >= 1.0 {
                        continue;
                    }
                    let vzc = view_z(dc);
                    let gx0 = (px / 2) as isize;
                    let gy0 = (py / 2) as isize;
                    let dx_hi = if px & 1 != 0 { 2isize } else { 1 };
                    let dy_hi = if py & 1 != 0 { 2isize } else { 1 };
                    let mut sum = 0.0f32;
                    let mut wsum = 0.0f32;
                    let mut nearest = (f32::INFINITY, 0.0f32);
                    for dy in -1..=dy_hi {
                        let gy = gy0 + dy;
                        if gy < 0 || gy >= gh as isize {
                            continue;
                        }
                        let gyu = gy as usize;
                        let sy = (gyu * 2).min(height - 1);
                        let wy = SSAO_SPATIAL_WEIGHTS[sy.abs_diff(py).min(3)];
                        let row = gyu * gw;
                        for dx in -1..=dx_hi {
                            let gx = gx0 + dx;
                            if gx < 0 || gx >= gw as isize {
                                continue;
                            }
                            let gxu = gx as usize;
                            let (occ_val, vzn) = coarse_ref[row + gxu];
                            if !vzn.is_nan() {
                                let sx = (gxu * 2).min(width - 1);
                                let diff = (vzc - vzn).abs() * inv_scale;
                                let weight =
                                    (-2.0 * diff * diff).exp() * wy * SSAO_SPATIAL_WEIGHTS[sx.abs_diff(px).min(3)];
                                sum += occ_val * weight;
                                wsum += weight;
                                if diff < nearest.0 {
                                    nearest = (diff, occ_val);
                                }
                            }
                        }
                    }
                    // why: on far ground one row to the next is further than the radius, and no weight is left.
                    let blurred = if wsum < 1e-4 { nearest.1 } else { sum / wsum };
                    let ao = (1.0 - blurred * ssao.intensity).clamp(0.0, 1.0);
                    pixel[0] *= ao;
                    pixel[1] *= ao;
                    pixel[2] *= ao;
                }
            });
        }
    });
}

fn apply_ssr(
    radiance: &[[f32; 4]],
    depth: &[f32],
    size: (u32, u32),
    projection: Mat4,
    strength: f32,
    max_distance: f32,
    ortho: bool,
    threads: usize,
) -> Vec<[f32; 4]> {
    let strength = strength.clamp(0.0, 1.0);
    if strength <= 0.0 {
        return radiance.to_vec();
    }
    let (width, height) = (size.0 as usize, size.1 as usize);
    let p00 = projection.col(0).x;
    let p11 = projection.col(1).y;
    let p22 = projection.col(2).z;
    let p32 = projection.col(3).z;
    let inv_p00 = 1.0 / p00;
    let inv_p11 = 1.0 / p11;
    let view_z = |d: f32| if ortho { (d - p32) / p22 } else { -p32 / (d + p22) };
    let view_pos = |px: usize, py: usize, d: f32| {
        let u = (px as f32 + 0.5) / width as f32;
        let v = (py as f32 + 0.5) / height as f32;
        let ndc_x = u * 2.0 - 1.0;
        let ndc_y = 1.0 - v * 2.0;
        let vz = view_z(d);
        if ortho {
            Vec3::new(ndc_x * inv_p00, ndc_y * inv_p11, vz)
        } else {
            Vec3::new(ndc_x * inv_p00 * (-vz), ndc_y * inv_p11 * (-vz), vz)
        }
    };
    let project_uv = |p: Vec3| {
        let (ndc_x, ndc_y) = if ortho { (p.x * p00, p.y * p11) } else { (p.x * p00 / (-p.z), p.y * p11 / (-p.z)) };
        Vec2::new(ndc_x * 0.5 + 0.5, 0.5 - ndc_y * 0.5)
    };
    let load = |px: usize, py: usize| depth[py * width + px];
    let max_dist = max_distance.max(0.1);
    let step_len = max_dist / 32.0;
    let rows = height.div_ceil(threads.clamp(1, height));
    let mut out = radiance.to_vec();
    std::thread::scope(|scope| {
        for (band, chunk) in out.chunks_mut(rows * width).enumerate() {
            scope.spawn(move || {
                for (offset, cell) in chunk.iter_mut().enumerate() {
                    let index = band * rows * width + offset;
                    let (px, py) = (index % width, index / width);
                    let center = radiance[index];
                    let dc = load(px, py);
                    if dc >= 1.0 || center[3] <= 0.0 {
                        continue;
                    }
                    let p = view_pos(px, py, dc);
                    let ok_l = px > 0 && load(px - 1, py) < 1.0;
                    let ok_r = px + 1 < width && load(px + 1, py) < 1.0;
                    let dp_dx = match (ok_l, ok_r) {
                        (true, true) => {
                            let dl = load(px - 1, py);
                            let dr = load(px + 1, py);
                            if (dr - dc).abs() < (dc - dl).abs() {
                                view_pos(px + 1, py, dr) - p
                            } else {
                                p - view_pos(px - 1, py, dl)
                            }
                        }
                        (false, true) => view_pos(px + 1, py, load(px + 1, py)) - p,
                        (true, false) => p - view_pos(px - 1, py, load(px - 1, py)),
                        (false, false) => Vec3::new(1e-4, 0.0, 0.0),
                    };
                    let ok_u = py > 0 && load(px, py - 1) < 1.0;
                    let ok_d = py + 1 < height && load(px, py + 1) < 1.0;
                    let dp_dy = match (ok_u, ok_d) {
                        (true, true) => {
                            let du = load(px, py - 1);
                            let dd = load(px, py + 1);
                            if (du - dc).abs() < (dc - dd).abs() {
                                view_pos(px, py - 1, du) - p
                            } else {
                                p - view_pos(px, py + 1, dd)
                            }
                        }
                        (false, true) => p - view_pos(px, py + 1, load(px, py + 1)),
                        (true, false) => view_pos(px, py - 1, load(px, py - 1)) - p,
                        (false, false) => Vec3::new(0.0, 1e-4, 0.0),
                    };
                    let view_dir = if ortho { Vec3::Z } else { (-p).normalize_or(Vec3::Z) };
                    let raw_n = dp_dx.cross(dp_dy).normalize_or(Vec3::Z);
                    let n = if raw_n.dot(view_dir) < 0.0 { -raw_n } else { raw_n };
                    let refl = (-view_dir - 2.0 * (-view_dir).dot(n) * n).normalize_or(n);
                    let thickness = (step_len * 1.5).max(p.z.abs() * 0.03);
                    let origin = p + n * (p.z.abs() * 0.01).max(0.01);
                    let jitter = (52.982918 * (0.06711056 * px as f32 + 0.00583715 * py as f32).fract()).fract();
                    let mut prev_p = origin;
                    let mut hit = None;
                    for i in 1..=32u32 {
                        let dist = step_len * (i as f32 - 0.5 + 0.5 * jitter);
                        let ray_p = origin + refl * dist;
                        if !ortho && ray_p.z >= -0.01 {
                            break;
                        }
                        let suv = project_uv(ray_p);
                        if suv.x < 0.0 || suv.x >= 1.0 || suv.y < 0.0 || suv.y >= 1.0 {
                            break;
                        }
                        let sx = (suv.x * width as f32).floor().clamp(0.0, (width - 1) as f32) as usize;
                        let sy = (suv.y * height as f32).floor().clamp(0.0, (height - 1) as f32) as usize;
                        if sx != px || sy != py {
                            let sd = load(sx, sy);
                            if sd < 1.0 {
                                let diff = view_z(sd) - ray_p.z;
                                if diff > 0.0 && diff < thickness {
                                    let (mut lo, mut hi) = (prev_p, ray_p);
                                    let (mut hx, mut hy, mut huv, mut hdist) = (sx, sy, suv, dist);
                                    for _ in 0..4 {
                                        let mid = (lo + hi) * 0.5;
                                        let muv = project_uv(mid);
                                        if muv.x >= 0.0 && muv.x < 1.0 && muv.y >= 0.0 && muv.y < 1.0 {
                                            let mx =
                                                (muv.x * width as f32).floor().clamp(0.0, (width - 1) as f32) as usize;
                                            let my = (muv.y * height as f32).floor().clamp(0.0, (height - 1) as f32)
                                                as usize;
                                            let md = load(mx, my);
                                            if md < 1.0 && view_z(md) > mid.z {
                                                hi = mid;
                                                hx = mx;
                                                hy = my;
                                                huv = muv;
                                                hdist = (mid - origin).length();
                                            } else {
                                                lo = mid;
                                            }
                                        } else {
                                            lo = mid;
                                        }
                                    }
                                    hit = Some((hx, hy, huv, hdist));
                                    break;
                                }
                            }
                        }
                        prev_p = ray_p;
                    }
                    if let Some((hx, hy, huv, hdist)) = hit {
                        let hit_rad = radiance[hy * width + hx];
                        if hit_rad[3] > 0.0 {
                            let edge = huv.x.min(1.0 - huv.x).min(huv.y.min(1.0 - huv.y));
                            let edge_fade = smoothstep(0.0, 0.1, edge);
                            let dist_fade = 1.0 - (hdist / max_dist).clamp(0.0, 1.0);
                            let fresnel = 0.35 + 0.65 * (1.0 - n.dot(view_dir).clamp(0.0, 1.0)).powi(3);
                            let weight = (strength * fresnel * edge_fade * dist_fade).clamp(0.0, 1.0);
                            let base_col = Vec3::new(center[0], center[1], center[2]) / center[3];
                            let hit_col = Vec3::new(hit_rad[0], hit_rad[1], hit_rad[2]) / hit_rad[3];
                            let blended = base_col.lerp(hit_col, weight) * center[3];
                            *cell = [blended.x, blended.y, blended.z, center[3]];
                        }
                    }
                }
            });
        }
    });
    out
}

fn aces(color: Vec3) -> Vec3 {
    let input = Mat3::from_cols(
        Vec3::new(0.59719, 0.07600, 0.02840),
        Vec3::new(0.35458, 0.90834, 0.13383),
        Vec3::new(0.04823, 0.01566, 0.83777),
    );
    let output = Mat3::from_cols(
        Vec3::new(1.60475, -0.10208, -0.00327),
        Vec3::new(-0.53108, 1.10813, -0.07276),
        Vec3::new(-0.07367, -0.00605, 1.07602),
    );
    let v = input * color.max(Vec3::ZERO);
    let a = v * (v + Vec3::splat(0.0245786)) - Vec3::splat(0.000090537);
    let b = v * (0.983729 * v + Vec3::splat(0.432951)) + Vec3::splat(0.238081);
    (output * (a / b)).clamp(Vec3::ZERO, Vec3::ONE)
}

#[inline]
pub fn map_tone(tone: ToneMapping, color: [f32; 3]) -> [f32; 3] {
    tone_map(tone, Vec3::from_array(color)).to_array()
}

fn tone_map(tone: ToneMapping, color: Vec3) -> Vec3 {
    match tone {
        ToneMapping::Aces => aces(color),
        ToneMapping::Linear => color.clamp(Vec3::ZERO, Vec3::ONE),
        ToneMapping::Neutral => neutral(color.max(Vec3::ZERO)),
        ToneMapping::AgX => agx(color.max(Vec3::ZERO)),
        ToneMapping::Reinhard => {
            let c = color.max(Vec3::ZERO);
            c / (Vec3::ONE + c)
        }
        ToneMapping::Cineon => cineon(color.max(Vec3::ZERO)),
    }
}

fn cineon(color: Vec3) -> Vec3 {
    let x = (color - Vec3::splat(0.004)).max(Vec3::ZERO);
    let num = x * (6.2 * x + Vec3::splat(0.5));
    let den = x * (6.2 * x + Vec3::splat(1.7)) + Vec3::splat(0.06);
    (num / den).clamp(Vec3::ZERO, Vec3::ONE)
}

// AgX tone mapping adapted from three.js r188, Copyright © 2010-2026 three.js authors, MIT License (see NOTICE.md).
fn agx(color: Vec3) -> Vec3 {
    const MIN_EV: f32 = -12.47393;
    const MAX_EV: f32 = 4.026069;
    let to_rec2020 = Mat3::from_cols(
        Vec3::new(0.6274, 0.0691, 0.0164),
        Vec3::new(0.3293, 0.9195, 0.0880),
        Vec3::new(0.0433, 0.0113, 0.8956),
    );
    let from_rec2020 = Mat3::from_cols(
        Vec3::new(1.6605, -0.1246, -0.0182),
        Vec3::new(-0.5876, 1.1329, -0.1006),
        Vec3::new(-0.0728, -0.0083, 1.1187),
    );
    let inset = Mat3::from_cols(
        Vec3::new(0.856_627_15, 0.137_318_97, 0.111_898_21),
        Vec3::new(0.095_121_24, 0.761_242, 0.076_799_42),
        Vec3::new(0.048_251_607, 0.101_439_04, 0.811_302_36),
    );
    let outset = Mat3::from_cols(
        Vec3::new(1.127_100_6, -0.141_329_76, -0.141_329_76),
        Vec3::new(-0.110_606_64, 1.157_823_7, -0.110_606_64),
        Vec3::new(-0.016_493_94, -0.016_493_94, 1.251_936_4),
    );
    let linear = inset * (to_rec2020 * color);
    let ev = Vec3::new(linear.x.max(1e-10).log2(), linear.y.max(1e-10).log2(), linear.z.max(1e-10).log2());
    let x = ((ev - MIN_EV) / (MAX_EV - MIN_EV)).clamp(Vec3::ZERO, Vec3::ONE);
    let x2 = x * x;
    let x4 = x2 * x2;
    let curved =
        15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - Vec3::splat(0.00232);
    let graded = (outset * curved).max(Vec3::ZERO);
    let decoded = Vec3::new(graded.x.powf(2.2), graded.y.powf(2.2), graded.z.powf(2.2));
    (from_rec2020 * decoded).clamp(Vec3::ZERO, Vec3::ONE)
}

// why: Khronos PBR Neutral keeps hue and saturation below 0.76 so brand colours survive; constants are its spec's.
fn neutral(color: Vec3) -> Vec3 {
    const START: f32 = 0.8 - 0.04;
    const DESATURATION: f32 = 0.15;
    let low = color.min_element();
    let offset = if low < 0.08 { low - 6.25 * low * low } else { 0.04 };
    let color = color - Vec3::splat(offset);
    let peak = color.max_element();
    if peak < START {
        return color.clamp(Vec3::ZERO, Vec3::ONE);
    }
    let room = 1.0 - START;
    let new_peak = 1.0 - room * room / (peak + room - START);
    let color = color * (new_peak / peak);
    let fade = 1.0 - 1.0 / (DESATURATION * (peak - new_peak) + 1.0);
    color.lerp(Vec3::splat(new_peak), fade).clamp(Vec3::ZERO, Vec3::ONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAMES: [(u32, u32); 2] = [(961, 541), (960, 540)];

    fn spark((width, height): (u32, u32), (x, y): (u32, u32)) -> Vec<[f32; 4]> {
        let mut radiance = vec![[0.0, 0.0, 0.0, 1.0]; (width * height) as usize];
        radiance[(y * width + x) as usize] = [9000.0, 6000.0, 3000.0, 1.0];
        radiance
    }

    fn wide(radius: f32) -> Bloom {
        Bloom { radius, ..Bloom::default() }
    }

    fn rises<'a>(lights: impl Iterator<Item = &'a Vec3>, level_step: f32) -> bool {
        let mut least = f32::INFINITY;
        for light in lights {
            if light.x > least + level_step {
                return true;
            }
            least = least.min(light.x);
        }
        false
    }

    #[test]
    fn a_wide_glow_only_falls_on_the_way_out() {
        for size in FRAMES {
            for place in [(480, 270), (477, 268)] {
                for radius in [0.02, 0.04, 0.06, 0.12, 0.3, 0.5] {
                    let light = glow(&spark(size, place), size, 1.0, wide(radius), 4);
                    let row = &light[(place.1 * size.0) as usize..][..size.0 as usize];
                    let level_step = row.iter().map(|light| light.x).fold(0.0, f32::max) / 255.0;
                    let texel = 1usize << bloom_level(radius * size.1 as f32);
                    let center = place.0 as usize;
                    assert!(
                        !rises(row[center + texel..].iter(), level_step),
                        "{size:?} {place:?} radius {radius}, right"
                    );
                    assert!(
                        !rises(row[..=center - texel].iter().rev(), level_step),
                        "{size:?} {place:?} radius {radius}, left"
                    );
                }
            }
        }
    }

    #[test]
    fn a_glow_keeps_the_light_it_spreads() {
        for size in FRAMES {
            let place = (477, 268);
            let radiance = spark(size, place);
            let source = bright(radiance[(place.1 * size.0 + place.0) as usize], 1.0, Bloom::default().threshold);
            for radius in [0.01, 0.02, 0.06, 0.12, 0.3, 0.5] {
                let total = glow(&radiance, size, 1.0, wide(radius), 4)
                    .iter()
                    .fold([0.0f64; 3], |sum, light| std::array::from_fn(|at| sum[at] + f64::from(light[at])));
                for (at, total) in total.into_iter().enumerate() {
                    let kept = total / f64::from(source[at]);
                    assert!((kept - 1.0).abs() < 0.02, "{size:?} radius {radius}, channel {at}: {kept}");
                }
            }
        }
    }

    #[test]
    fn any_number_of_threads_spreads_the_same_glow() {
        for size in FRAMES {
            let radiance = spark(size, (477, 268));
            for radius in [0.02, 0.12, 0.5] {
                let one = glow(&radiance, size, 1.0, wide(radius), 1);
                for threads in [3, 8] {
                    assert!(glow(&radiance, size, 1.0, wide(radius), threads) == one, "{size:?} {radius} {threads}");
                }
            }
        }
    }

    #[test]
    fn more_dof_samples_come_closer_to_a_smooth_disc() {
        let size = (200u32, 160u32);
        let mut radiance = vec![[0.0, 0.0, 0.0, 1.0]; (size.0 * size.1) as usize];
        for (left, top) in [(50, 80), (125, 80)] {
            for (x, y) in (0..16).map(|at| (left + at % 4, top + at / 4)) {
                radiance[y * size.0 as usize + x] = [8.0, 8.0, 8.0, 1.0];
            }
        }
        let focus = vec![(10.0, 24.0); radiance.len()];
        let blurred = |samples: u32| apply_dof(&radiance, &focus, Dof { samples, ..Dof::default() }, size, 4);
        let smooth = blurred(1024);
        let decibels = |samples: u32| {
            let squared: f32 = blurred(samples)
                .iter()
                .zip(&smooth)
                .map(|(seen, wanted)| (seen[0].min(1.0) - wanted[0].min(1.0)).powi(2))
                .sum();
            -10.0 * (squared / smooth.len() as f32).log10()
        };
        let (few, many) = (decibels(32), decibels(128));
        assert!(many > few + 8.0, "32 samples {few} dB, 128 samples {many} dB");
    }

    #[test]
    fn half_size_dof_keeps_the_dots_of_small_lights() {
        let size = (200u32, 160u32);
        let mut radiance = vec![[0.0, 0.0, 0.0, 1.0]; (size.0 * size.1) as usize];
        for (left, top) in [(50, 80), (125, 81)] {
            for (x, y) in (0..4).map(|at| (left + at % 2, top + at / 2)) {
                radiance[y * size.0 as usize + x] = [8.0, 8.0, 8.0, 1.0];
            }
        }
        let focus = vec![(10.0, 12.0); radiance.len()];
        let dof = Dof { max_blur: 0.075, ..Dof::default() };
        assert!(dof_use_half(dof, size));
        let full = apply_dof_full(&radiance, &focus, dof, size, 1);
        let half = apply_dof(&radiance, &focus, dof, size, 4);
        assert_eq!(half, apply_dof(&radiance, &focus, dof, size, 1), "1 and 4 threads agree");
        let db = psnr_linear(&full, &half);
        assert!(db >= 50.0, "{db:.2} dB");
    }

    fn psnr_linear(a: &[[f32; 4]], b: &[[f32; 4]]) -> f64 {
        let mut mse = 0.0f64;
        for (pa, pb) in a.iter().zip(b) {
            for c in 0..3 {
                let d = f64::from(pa[c].clamp(0.0, 1.0) - pb[c].clamp(0.0, 1.0));
                mse += d * d;
            }
        }
        mse /= (a.len() * 3) as f64;
        if mse <= 1e-15 { 120.0 } else { -10.0 * mse.log10() }
    }

    fn reset_shadow_cache() {
        SHADOW_CACHE.with(|cell| {
            *cell.borrow_mut() = None;
        });
        SHADOW_CACHE_STATS.with(|stats| stats.set((0, 0)));
    }

    fn shadow_cache_stats() -> (u64, u64) {
        SHADOW_CACHE_STATS.with(Cell::get)
    }

    #[test]
    fn cpu_shadow_cache_hits_on_camera_move_and_invalidates_on_caster_clip_or_light_change() {
        reset_shadow_cache();
        let floor = Arc::new(crate::geometry::primitive("box", &[6.0, 0.2, 6.0]).expect("floor"));
        let pillar = Arc::new(crate::geometry::primitive("box", &[0.8, 1.6, 0.8]).expect("pillar"));
        let make_scene = |cam_pos: Vec3, pillar_x: f32, clip: Option<Vec4>, light_x: f32| {
            let mut scene = Scene { shadows: true, antialias: 1, ..Scene::default() };
            scene.camera.position = cam_pos;
            scene.camera.target = Vec3::ZERO;
            scene.lights = vec![Light {
                position: Vec3::new(light_x, 5.0, 3.0),
                target: Vec3::ZERO,
                shadow_map_size: Some(256),
                ..Light::default()
            }];
            let mut pillar_mat = Material { color: Vec4::new(0.8, 0.3, 0.2, 1.0), ..Material::default() };
            if let Some(plane) = clip {
                pillar_mat.set_clip_planes(vec![plane]);
            }
            scene.objects = vec![
                Object::Sprite {
                    position: Vec3::new(-1.5, 1.0, 0.0),
                    size: Vec2::splat(0.4),
                    center: Vec2::splat(0.5),
                    rotation: 0.0,
                    color: Vec4::new(0.9, 0.9, 0.5, 0.5),
                    size_attenuation: true,
                    blending: Blending::Normal,
                    depth_test: true,
                    axis_lock_y: false,
                    texture: None,
                    matrix: Mat4::IDENTITY,
                    soft: 0.0,
                },
                Object::Mesh {
                    mesh: floor.clone(),
                    matrix: Mat4::from_translation(Vec3::new(0.0, -0.1, 0.0)),
                    material: Material {
                        color: Vec4::new(0.7, 0.7, 0.7, 1.0),
                        cast_shadow: false,
                        ..Material::default()
                    },
                },
                Object::Mesh {
                    mesh: pillar.clone(),
                    matrix: Mat4::from_translation(Vec3::new(pillar_x, 0.8, 0.0)),
                    material: pillar_mat,
                },
            ];
            scene
        };

        let frame_a = make_scene(Vec3::new(0.0, 3.0, 5.0), 0.0, None, 3.0);
        let img_a_1t = render(&frame_a, 64, 64, 1).expect("frame a 1t");
        assert_eq!(shadow_cache_stats(), (1, 0));

        let frame_b = make_scene(Vec3::new(2.0, 3.5, 4.5), 0.0, None, 3.0);
        let img_b_cached = render(&frame_b, 64, 64, 4).expect("frame b cached");
        assert_eq!(shadow_cache_stats(), (1, 1), "camera move hits shadow cache even with a sprite");

        reset_shadow_cache();
        let img_b_fresh = render(&frame_b, 64, 64, 1).expect("frame b fresh");
        assert_eq!(img_b_cached.rgba, img_b_fresh.rgba, "cached 4T matches fresh 1T byte-for-byte");
        assert_eq!(render(&frame_a, 64, 64, 4).expect("frame a 4t").rgba, img_a_1t.rgba);
        assert_eq!(shadow_cache_stats(), (1, 1));

        let moved_caster = make_scene(Vec3::new(0.0, 3.0, 5.0), 1.0, None, 3.0);
        let _ = render(&moved_caster, 64, 64, 2).expect("moved caster");
        assert_eq!(shadow_cache_stats().0, 2, "moving a caster invalidates shadow cache");

        let clipped_caster = make_scene(Vec3::new(0.0, 3.0, 5.0), 1.0, Some(Vec4::new(0.0, -1.0, 0.0, 0.5)), 3.0);
        let _ = render(&clipped_caster, 64, 64, 2).expect("clipped caster");
        assert_eq!(shadow_cache_stats().0, 3, "material clipPlanes invalidates shadow cache");

        let mut scene_clipped = clipped_caster.clone();
        scene_clipped.clip_planes = vec![Vec4::new(1.0, 0.0, 0.0, 0.0)];
        let _ = render(&scene_clipped, 64, 64, 2).expect("scene clip");
        assert_eq!(shadow_cache_stats().0, 4, "scene clipPlanes invalidates shadow cache");

        let moved_light = make_scene(Vec3::new(0.0, 3.0, 5.0), 1.0, None, -3.0);
        let _ = render(&moved_light, 64, 64, 2).expect("moved light");
        assert_eq!(shadow_cache_stats().0, 5, "moving a light invalidates shadow cache");
    }

    #[test]
    fn half_size_dof_matches_full_size_above_50_db_and_preserves_small_blur() {
        let size = (160u32, 120u32);
        let (w, h) = (size.0 as usize, size.1 as usize);
        let mut radiance = vec![[0.08, 0.10, 0.14, 1.0]; w * h];
        let mut focus_small = vec![(5.0f32, 0.0f32); w * h];
        let mut focus_large = vec![(12.0f32, 10.0f32); w * h];
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                let u = x as f32 / w as f32;
                let v = y as f32 / h as f32;
                let bg = [0.15 + 0.35 * u, 0.2 + 0.25 * v, 0.3 + 0.2 * (1.0 - u), 1.0];
                let fg = (45..100).contains(&x) && (30..90).contains(&y);
                radiance[idx] = if fg { [0.85, 0.45, 0.25, 1.0] } else { bg };
                focus_small[idx] = if fg { (5.0, 0.0) } else { (8.0, 3.0) };
                focus_large[idx] = if fg { (5.0, 0.0) } else { (14.0, 9.6) };
            }
        }
        let small_dof = Dof { focus_distance: 5.0, aperture: 1.0, max_blur: 0.025, ..Dof::default() };
        assert!(!dof_use_half(small_dof, size));
        assert_eq!(
            apply_dof(&radiance, &focus_small, small_dof, size, 2),
            apply_dof_full(&radiance, &focus_small, small_dof, size, 2)
        );

        let large_dof = Dof { focus_distance: 5.0, aperture: 1.5, max_blur: 0.08, ..Dof::default() };
        assert!(dof_use_half(large_dof, size));
        let full = apply_dof_full(&radiance, &focus_large, large_dof, size, 1);
        let half_1t = apply_dof(&radiance, &focus_large, large_dof, size, 1);
        let half_4t = apply_dof(&radiance, &focus_large, large_dof, size, 4);
        assert_eq!(half_1t, half_4t, "half-size DOF 1T == 4T");
        let db = psnr_linear(&full, &half_1t);
        assert!(db >= 50.0, "half-size DOF PSNR {db:.2} dB < 50 dB");
    }

    #[test]
    fn half_size_ssao_and_gtao_match_full_size_above_50_db_and_preserve_small_radius() {
        let size = (160u32, 120u32);
        let (w, h) = (size.0 as usize, size.1 as usize);
        let camera = Camera { position: Vec3::new(0.0, 1.5, 4.0), target: Vec3::ZERO, ..Camera::default() };
        let proj = camera.projection(size.0 as f32 / size.1 as f32);
        let base = vec![[0.6, 0.55, 0.5, 1.0]; w * h];
        let mut depth = vec![1.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                let u = (x as f32 + 0.5) / w as f32;
                let v = (y as f32 + 0.5) / h as f32;
                if v > 0.25 {
                    let floor_d = 0.955 + 0.025 * (1.0 - v);
                    let box_hit = (0.35..0.65).contains(&u) && (0.35..0.72).contains(&v);
                    depth[idx] = if box_hit { 0.945 } else { floor_d };
                }
            }
        }
        let small = Ssao { radius: 0.05, intensity: 1.0, bias: 0.025 };
        assert!(!ssao_use_half(small, proj, &camera, size));
        let large = Ssao { radius: 0.6, intensity: 1.0, bias: 0.025 };
        assert!(ssao_use_half(large, proj, &camera, size));

        for gtao in [false, true] {
            let mut full = base.clone();
            apply_ssao(&mut full, &depth, size, proj, large, gtao, false, false, 1);
            let mut half_1t = base.clone();
            apply_ssao(&mut half_1t, &depth, size, proj, large, gtao, false, true, 1);
            let mut half_4t = base.clone();
            apply_ssao(&mut half_4t, &depth, size, proj, large, gtao, false, true, 4);
            assert_eq!(half_1t, half_4t, "half-size ssao(gtao={gtao}) 1T == 4T");
            let db = psnr_linear(&full, &half_1t);
            assert!(db >= 49.0, "half-size ssao(gtao={gtao}) PSNR {db:.2} dB < 49 dB");
        }
    }

    #[test]
    fn half_size_occlusion_does_not_stripe_a_distant_floor() {
        let size = (120u32, 160u32);
        let camera =
            Camera { position: Vec3::new(0.0, 1.6, 0.0), target: Vec3::new(0.0, 1.6, -1.0), ..Camera::default() };
        let proj = camera.projection(size.0 as f32 / size.1 as f32);
        let ray = proj.inverse();
        let depth: Vec<f32> = (0..size.0 * size.1)
            .map(|index| {
                let up = 1.0 - ((index / size.0) as f32 + 0.5) / size.1 as f32 * 2.0;
                let toward = ray.project_point3(Vec3::new(0.0, up, 0.5)).normalize();
                if toward.y >= -1e-3 {
                    return 1.0;
                }
                proj.project_point3(toward * (-1.6 / toward.y)).z
            })
            .collect();
        let look = Ssao { radius: 0.6, intensity: 1.0, bias: 0.025 };
        assert!(ssao_use_half(look, proj, &camera, size));
        for gtao in [false, true] {
            let mut lit = vec![[0.6, 0.6, 0.6, 1.0]; depth.len()];
            apply_ssao(&mut lit, &depth, size, proj, look, gtao, false, true, 1);
            let row = |y: usize| lit[y * size.0 as usize + size.0 as usize / 2][0];
            let off: Vec<_> = (86..158)
                .map(|y| (y, row(y) - (row(y - 1) + row(y + 1)) / 2.0))
                .filter(|(_, step)| step.abs() > 0.03)
                .collect();
            assert!(off.is_empty(), "gtao={gtao} rows that differ from the ones above and below: {off:?}");
        }
    }

    #[test]
    fn check_material_rejects_mismatched_and_non_finite_line_colors() {
        let line = Object::Line {
            points: vec![Vec3::ZERO, Vec3::X],
            width: 0.1,
            color: Vec4::ONE,
            matrix: Mat4::IDENTITY,
            closed: false,
            dash_size: 0.0,
            gap_size: 0.0,
            dash_scale: 1.0,
            dash_offset: 0.0,
            colors: vec![Vec4::ONE],
        };
        let err = check_material(&line).expect_err("line mismatch").to_string();
        assert!(err.contains("Line3D: colors length (1) must match points length (2)"), "{err}");

        let segments = Object::LineSegments {
            segments: vec![[Vec3::ZERO, Vec3::X]],
            width: 0.1,
            color: Vec4::ONE,
            matrix: Mat4::IDENTITY,
            dash_size: 0.0,
            gap_size: 0.0,
            dash_scale: 1.0,
            dash_offset: 0.0,
            colors: vec![Vec4::new(f32::NAN, 0.0, 0.0, 1.0), Vec4::ONE],
        };
        let err = check_material(&segments).expect_err("non-finite color").to_string();
        assert!(err.contains("LineSegments3D: colors must be finite numbers"), "{err}");
    }
}
