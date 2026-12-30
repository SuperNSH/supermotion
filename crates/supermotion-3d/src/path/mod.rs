pub(crate) mod bvh;
mod denoise;
mod photons;

use std::f32::consts::{PI, TAU};
use std::sync::{Mutex, PoisonError};

use glam::{Vec2, Vec3};

use bvh::{Bvh, Hit, Ray};
use denoise::{Guide, Pixel, Seen};
use photons::Photons;

use crate::error::{Error, Result};
use crate::raster::{WVertex, perturb_normal, sample_texture};
use crate::refraction::attenuation;
use crate::render::{Window, camera_basis, face_normal};
use crate::scene::{
    AlphaMode, Blending, Camera, Dof, Light, LightKind, MAX_PATH_BOUNCES, Material, Object, PathTrace, Scene,
};
use crate::shade::{Lighting, RectArea, charlie_d, env_brdf, ggx, sheen_vis, smith_with_nv_root};
use crate::surface_maps::SurfaceMap;
use crate::world::World;

pub(crate) type Backdrop<'a> = &'a (dyn Fn(Vec3) -> Option<(Vec3, f32)> + Sync);

type Leg = (Ray, f32, f32);

fn refuse(what: &str) -> Result<()> {
    Err(Error::new(format!("Scene3D: path mode does not draw {what}")))
}

pub(crate) fn check(scene: &Scene, settings: PathTrace) -> Result<()> {
    settings.check()?;
    if scene.fog.is_some_and(|fog| fog.is_active()) {
        return refuse("fog");
    }
    check_common(scene, settings)?;
    check_objects(&scene.objects, None)
}

#[cfg(feature = "gpu")]
pub(crate) fn check_gpu(scene: &Scene, settings: PathTrace) -> Result<()> {
    settings.check()?;
    check_common(scene, settings)?;
    check_mesh_materials(&scene.objects)
}

pub(crate) fn caustics_with_masked_light() -> Error {
    Error::new("Scene3D: caustics does not support a Light with only or except")
}

fn check_common(scene: &Scene, settings: PathTrace) -> Result<()> {
    if scene.god_rays.is_some_and(|rays| rays.intensity > 0.0) {
        return refuse("godRays");
    }
    if scene.dof.is_some_and(|dof| dof.is_active() && dof.blades > 0) {
        return refuse("dof blades");
    }
    if scene.dof.is_some_and(|dof| dof.is_active() && dof.squeeze != 1.0) {
        return refuse("dof squeeze");
    }
    if scene.ssao.is_some_and(|ssao| ssao.intensity > 0.0) {
        return refuse("ssao; it traces its own contact shading");
    }
    if !scene.clip_planes.is_empty() {
        return refuse("scene clipPlanes");
    }
    let masked = |object: &Object| match object {
        Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } => material.light_mask() != u128::MAX,
        _ => false,
    };
    if settings.caustics && scene.objects.iter().any(masked) {
        return Err(caustics_with_masked_light());
    }
    Ok(())
}

#[cfg(feature = "gpu")]
fn check_mesh_materials(objects: &[Object]) -> Result<()> {
    for object in objects {
        let material = match object {
            Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } => material,
            Object::Line { .. } | Object::LineSegments { .. } | Object::Sprite { .. } => continue,
            Object::Points { .. } => return refuse("Points3D"),
            Object::Reflector { .. } => return refuse("Reflector3D; use a metal plane"),
            Object::ContactShadows { .. } => return refuse("ContactShadows3D"),
            Object::Volume(_) => return refuse("Volume3D"),
        };
        check_material_flags(material)?;
    }
    Ok(())
}

fn check_material_flags(material: &Material) -> Result<()> {
    let shader = material.shader.as_ref().map(|shader| shader.surface);
    for (name, present) in [
        ("surfaceMaterial", shader == Some(true)),
        ("shaderMaterial", shader == Some(false)),
        ("matcap", material.matcap.is_some()),
        ("subsurface", material.subsurface > 0.0),
        ("triplanar projection", material.triplanar.is_some()),
        ("toonSteps", material.toon_steps >= 2),
        ("wireframe", material.wireframe),
        ("shadowCatcher", material.shadow_catcher.is_some()),
        ("additive blending", material.blending == Blending::Additive),
        ("multiply blending", material.blending == Blending::Multiply),
        ("fur", material.fur),
        ("stencil", material.stencil().is_some()),
        ("colorWrite=false", !material.color_write()),
        ("polygonOffset", material.polygon_offset()),
        ("clipPlanes", !material.clip_planes().is_empty()),
        ("lightMap", material.light_map().is_some()),
        ("gradientMap", material.gradient_map().is_some()),
        ("material.soft", material.soft() > 0.0),
    ] {
        if present {
            return refuse(name);
        }
    }
    Ok(())
}

pub(crate) fn check_objects(objects: &[Object], component: Option<&str>) -> Result<()> {
    for object in objects {
        let material = match object {
            Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } => material,
            Object::Line { .. } => return refuse(component.unwrap_or("Line3D")),
            Object::LineSegments { .. } => return refuse(component.unwrap_or("LineSegments3D")),
            Object::Points { .. } => return refuse(component.unwrap_or("Points3D")),
            Object::Sprite { .. } => return refuse(component.unwrap_or("Sprite3D")),
            Object::Reflector { .. } => return refuse("Reflector3D; use a metal plane"),
            Object::ContactShadows { .. } => return refuse("ContactShadows3D"),
            Object::Volume(_) => return refuse("Volume3D"),
        };
        check_material_flags(material)?;
    }
    Ok(())
}

pub(crate) struct Tracer<'a> {
    world: &'a World,
    materials: &'a [Material],
    lighting: &'a Lighting,
    faces: Vec<([u32; 3], u32)>,
    bvh: Bvh,
    casts: Vec<bool>,
    rect_lights: Vec<(usize, RectArea, bool)>,
    has_stochastic_alpha: bool,
    has_non_opaque_shadow: bool,
    opaque_blocker: Vec<bool>,
    backdrop: Backdrop<'a>,
    photons: Option<Photons>,
}

impl<'a> Tracer<'a> {
    pub(crate) fn new(
        world: &'a World,
        materials: &'a [Material],
        lighting: &'a Lighting,
        lights: &[Light],
        backdrop: Backdrop<'a>,
    ) -> Self {
        let faces: Vec<([u32; 3], u32)> = world
            .parts
            .iter()
            .flat_map(|part| world.corners[part.corners.clone()].iter().map(|&corners| (corners, part.material)))
            .collect();
        let bvh =
            Bvh::new(faces.iter().map(|(corners, _)| corners.map(|index| world.positions[index as usize])).collect());
        bvh.warm();
        let casts: Vec<bool> = lights
            .iter()
            .filter(|light| !matches!(light.kind, LightKind::Ambient | LightKind::Hemisphere { .. }))
            .map(|light| light.cast_shadow)
            .collect();
        let rect_lights: Vec<(usize, RectArea, bool)> = casts
            .iter()
            .enumerate()
            .filter_map(|(index, &cast)| {
                let rect = lighting.rect_light(index)?;
                (rect.radiance != Vec3::ZERO).then_some((index, rect, cast))
            })
            .collect();
        let mut has_stochastic_alpha = false;
        let mut has_non_opaque_shadow = false;
        let mut opaque_blocker = vec![true; materials.len()];
        for part in &world.parts {
            let index = part.material as usize;
            let material = &materials[index];
            let may_fade = material.color.w != 1.0
                || material.texture.is_some()
                || world.corners[part.corners.clone()]
                    .iter()
                    .flatten()
                    .any(|&corner| world.attributes[corner as usize].color.w != 1.0);
            let stochastic = matches!(material.alpha_mode, AlphaMode::Auto | AlphaMode::Blend) && may_fade;
            let non_opaque = material.transmission > 0.0
                || material.surface_map(SurfaceMap::Transmission).is_some()
                || matches!(material.alpha_mode, AlphaMode::Mask { .. })
                || stochastic
                || material.clip_plane.is_some();
            has_stochastic_alpha |= stochastic;
            has_non_opaque_shadow |= non_opaque;
            opaque_blocker[index] &= !non_opaque;
        }
        Self {
            world,
            materials,
            lighting,
            faces,
            bvh,
            casts,
            rect_lights,
            has_stochastic_alpha,
            has_non_opaque_shadow,
            opaque_blocker,
            backdrop,
            photons: None,
        }
    }

    pub(crate) fn render(
        &mut self,
        lens: &Lens,
        size: (u32, u32),
        window: Option<Window>,
        settings: PathTrace,
        threads: usize,
    ) -> Vec<[f32; 4]> {
        self.photons = if settings.caustics { Photons::trace(self, settings.seed, threads) } else { None };
        let weight = 1.0 / settings.samples as f32;
        let whole = Window { x: 0, y: 0, width: size.0, height: size.1 };
        let reach = if settings.denoise { denoise::REACH } else { 0 };
        let area = window.map_or(whole, |window| window.grown(reach, size));
        let width = area.width as usize;
        let height = area.height as usize;
        let colors: Vec<[f32; 4]> = if settings.denoise {
            let mut pixels = vec![Pixel::default(); width * height];
            fill_rows(&mut pixels, width, threads, |row, line| {
                let y = area.y as usize + row;
                for (dx, slot) in line.iter_mut().enumerate() {
                    let x = area.x + dx as u32;
                    let pixel = y as u32 * size.0 + x;
                    let mut sum = [0.0f32; 4];
                    let mut guide = Guide::default();
                    for sample in 0..settings.samples {
                        let mut random = Random::new(settings.seed, pixel, sample);
                        let at = Vec2::new(x as f32 + random.next(), y as f32 + random.next());
                        let ndc = Vec2::new(at.x / size.0 as f32 * 2.0 - 1.0, 1.0 - at.y / size.1 as f32 * 2.0);
                        let legs = lens.legs(ndc, &mut random).into_iter().flatten();
                        let traced = self.path(legs, settings.bounces, Some(&mut guide), &mut random);
                        if let Some((light, coverage)) = traced {
                            guide.observe(light, coverage);
                            sum = [sum[0] + light.x, sum[1] + light.y, sum[2] + light.z, sum[3] + coverage];
                        }
                    }
                    *slot = Pixel { color: sum.map(|channel| channel * weight), guide };
                }
            });
            denoise::filter(&pixels, (area.width, area.height), settings.samples, threads)
        } else {
            let mut colors = vec![[0.0f32; 4]; width * height];
            fill_rows(&mut colors, width, threads, |row, line| {
                let y = area.y as usize + row;
                for (dx, slot) in line.iter_mut().enumerate() {
                    let x = area.x + dx as u32;
                    let pixel = y as u32 * size.0 + x;
                    let mut sum = [0.0f32; 4];
                    for sample in 0..settings.samples {
                        let mut random = Random::new(settings.seed, pixel, sample);
                        let at = Vec2::new(x as f32 + random.next(), y as f32 + random.next());
                        let ndc = Vec2::new(at.x / size.0 as f32 * 2.0 - 1.0, 1.0 - at.y / size.1 as f32 * 2.0);
                        let legs = lens.legs(ndc, &mut random).into_iter().flatten();
                        let traced = self.path(legs, settings.bounces, None, &mut random);
                        if let Some((light, coverage)) = traced {
                            sum = [sum[0] + light.x, sum[1] + light.y, sum[2] + light.z, sum[3] + coverage];
                        }
                    }
                    *slot = sum.map(|channel| channel * weight);
                }
            });
            colors
        };
        if area == whole {
            return colors;
        }
        let mut picture = vec![[0.0; 4]; size.0 as usize * size.1 as usize];
        for (row, line) in colors.chunks_exact(area.width as usize).enumerate() {
            let at = (area.y as usize + row) * size.0 as usize + area.x as usize;
            picture[at..at + line.len()].copy_from_slice(line);
        }
        picture
    }

    fn path(
        &self,
        mut legs: impl Iterator<Item = Leg>,
        bounces: u32,
        mut guide: Option<&mut Guide>,
        random: &mut Random,
    ) -> Option<(Vec3, f32)> {
        let (mut ray, mut near, mut reach) = legs.next()?;
        let mut light = Vec3::ZERO;
        let mut throughput = Vec3::ONE;
        let mut fill = Vec3::ZERO;
        let mut arrival = Arrival::Camera;
        let (mut fill_mask, mut lamp_mask) = (u128::MAX, u128::MAX);
        let (mut scattered, mut interfaces) = (0, 0);
        let mut primary = true;
        let mut transmitted = true;
        let (mut focused, mut travelled) = (false, 0.0);
        let (mut veil, mut frosted) = (None, false);
        loop {
            let need_veil = guide.is_some() && veil.is_none() && primary;
            let hit = self.nearest(&ray, near, reach, primary, need_veil, random);
            let far = hit.as_ref().map_or(reach, |point| point.t);
            light +=
                throughput * self.rect_lights(&ray, near, far, (arrival, lamp_mask), focused && self.photons.is_some());
            let Some(point) = hit else {
                if primary && let Some(next) = legs.next() {
                    (ray, near, reach) = next;
                    continue;
                }
                let behind = if transmitted && interfaces > 0 { (self.backdrop)(ray.direction) } else { None };
                if transmitted
                    && let Some(veil) = veil
                    && let Some(guide) = guide.as_deref_mut()
                {
                    guide.veil(veil, behind, frosted);
                }
                if let Some((color, coverage)) = behind {
                    return Some((light + throughput * color, coverage));
                }
                if transmitted {
                    return (light != Vec3::ZERO).then_some((light, 1.0));
                }
                light += throughput * self.lighting.sky_radiance(ray.direction);
                light += fill * self.lighting.matte_fill(ray.direction, fill_mask);
                return Some((light, 1.0));
            };
            if point.faded || (point.transmission > 0.0 && transmitted) {
                if guide.is_some() {
                    veil.get_or_insert_with(|| Seen::new(&point, travelled + point.t));
                }
                frosted |= !point.faded && point.frost > 0.0;
            }
            if point.faded {
                near = point.t;
                continue;
            }
            if point.back && point.solid {
                let absorbed = attenuation(point.material, point.t);
                throughput *= absorbed;
                fill *= absorbed;
            }
            light += throughput * point.emissive;
            if point.transmission > 0.0 && random.next() < point.transmission {
                if interfaces == MAX_PATH_BOUNCES {
                    return Some((light, 1.0));
                }
                interfaces += 1;
                match point.refract(&ray, random) {
                    Pass::Straight(tint) => {
                        throughput *= tint;
                        fill *= tint;
                        near = point.t;
                        continue;
                    }
                    Pass::Scattered(next, tint) => {
                        throughput *= tint;
                        fill *= tint;
                        if matches!(arrival, Arrival::Scatter(..)) {
                            arrival = Arrival::Bent;
                        }
                        travelled += point.t;
                        legs.by_ref().for_each(drop);
                        ray = next;
                        (near, reach) = (0.0, f32::INFINITY);
                        continue;
                    }
                    Pass::Turned(next, tint, crossed) => {
                        throughput *= tint;
                        fill *= tint;
                        arrival = match arrival {
                            Arrival::Scatter(..) | Arrival::Bent if crossed => Arrival::Bent,
                            _ => Arrival::Mirror,
                        };
                        if !crossed {
                            lamp_mask = point.material.light_mask();
                        }
                        travelled += point.t;
                        ray = next;
                        focused |= crossed && point.solid && scattered > 0;
                        transmitted &= crossed || (point.solid && point.back);
                    }
                }
            } else {
                if scattered == 0
                    && let Some(guide) = guide.as_deref_mut()
                {
                    guide.solid(Seen::new(&point, travelled + point.t));
                }
                focused = false;
                if scattered == bounces {
                    return Some((light, 1.0));
                }
                scattered += 1;
                transmitted = false;
                let brdf = point.brdf_cache();
                light += throughput * self.direct(&point, &brdf, random);
                if let Some(photons) = &self.photons {
                    light += throughput * photons.gather(&point, &brdf);
                }
                let Some(bounce) = point.bounce(&brdf, random) else { return Some((light, 1.0)) };
                fill = throughput * bounce.matte;
                throughput *= bounce.weight;
                arrival = Arrival::Scatter(point.position, bounce.density);
                fill_mask = point.material.light_mask();
                lamp_mask = fill_mask;
                ray = bounce.ray;
            }
            (near, reach, primary) = (0.0, f32::INFINITY, false);
        }
    }

    fn rect_lights(
        &self,
        ray: &Ray,
        near: f32,
        far: f32,
        (arrival, light_mask): (Arrival, u128),
        photographed: bool,
    ) -> Vec3 {
        if self.rect_lights.is_empty() || matches!(arrival, Arrival::Camera | Arrival::Bent) {
            return Vec3::ZERO;
        }
        let mut sum = Vec3::ZERO;
        for &(index, rect, casts) in &self.rect_lights {
            if (photographed && casts) || !self.lighting.reaches(index, light_mask) {
                continue;
            }
            let facing = -ray.direction.dot(rect.forward);
            if facing <= 0.0 {
                continue;
            }
            let t = (ray.origin - rect.position).dot(rect.forward) / facing;
            if t <= near || t >= far {
                continue;
            }
            let hit_point = ray.origin + ray.direction * t;
            let offset = hit_point - rect.position;
            if offset.dot(rect.right).abs() > rect.half_width || offset.dot(rect.up).abs() > rect.half_height {
                continue;
            }
            let weight = match arrival {
                Arrival::Scatter(from, density) => {
                    let distance2 = hit_point.distance_squared(from);
                    power(density, solid_angle_density(&rect, distance2, facing))
                }
                _ => 1.0,
            };
            sum += rect.radiance * weight;
        }
        sum
    }

    fn direct(&self, point: &Point, brdf: &BrdfCache, random: &mut Random) -> Vec3 {
        let mut sum = Vec3::ZERO;
        let light_mask = point.material.light_mask();
        let lifted = point.lifted();
        for (index, &casts) in self.casts.iter().enumerate() {
            if !self.lighting.reaches(index, light_mask) {
                continue;
            }
            let (to_light, reach, radiance, rect_density) = match self.lighting.rect_light(index) {
                Some(rect) => {
                    let across = rect.right * ((random.next() * 2.0 - 1.0) * rect.half_width);
                    let along = rect.up * ((random.next() * 2.0 - 1.0) * rect.half_height);
                    let offset = rect.position + across + along - point.position;
                    let distance2 = offset.length_squared().max(1e-8);
                    let distance = distance2.sqrt();
                    let to_light = offset / distance;
                    let facing = -to_light.dot(rect.forward);
                    if facing <= 0.0 {
                        continue;
                    }
                    let density = solid_angle_density(&rect, distance2, facing);
                    (to_light, distance, rect.radiance / density, Some(density))
                }
                None => match self.lighting.delta_light(index, point.position) {
                    Some((to_light, reach, radiance)) => (to_light, reach, radiance, None),
                    None => continue,
                },
            };
            let cosine = point.normal.dot(to_light);
            if cosine <= 0.0 || point.geometric.dot(to_light) <= 0.0 {
                continue;
            }
            let through = if casts {
                self.transmittance(&Ray { origin: lifted, direction: to_light }, reach, random)
            } else {
                Vec3::ONE
            };
            if through == Vec3::ZERO {
                continue;
            }
            let reflected = point.reflected_cached(brdf, to_light);
            let weight = rect_density.map_or(1.0, |density| power(density, reflected.density));
            sum += (reflected.specular + reflected.diffuse) * radiance * through * (cosine * weight);
        }
        sum
    }

    fn transmittance(&self, ray: &Ray, far: f32, random: &mut Random) -> Vec3 {
        if !self.has_stochastic_alpha {
            if !self.has_non_opaque_shadow {
                return if self.bvh.any_hit(ray, 0.0, far) { Vec3::ZERO } else { Vec3::ONE };
            }
            if self.bvh.any_hit_matching(ray, 0.0, far, |tri| self.opaque_blocker[self.faces[tri as usize].1 as usize])
            {
                return Vec3::ZERO;
            }
        }
        self.transmittance_closest(ray, far, random)
    }

    fn transmittance_closest(&self, ray: &Ray, far: f32, random: &mut Random) -> Vec3 {
        let mut through = Vec3::ONE;
        let mut near = 0.0;
        while through != Vec3::ZERO {
            let Some(point) = self.visible(ray, near, far, false, random) else { break };
            through *= if point.solid && self.photons.is_some() { Vec3::ZERO } else { point.shadow_tint(ray) };
            near = point.t;
        }
        through
    }

    fn visible(&self, ray: &Ray, mut near: f32, far: f32, primary: bool, random: &mut Random) -> Option<Point<'a>> {
        loop {
            let point = self.nearest(ray, near, far, primary, false, random)?;
            if !point.faded {
                return Some(point);
            }
            near = point.t;
        }
    }

    fn nearest(
        &self,
        ray: &Ray,
        mut near: f32,
        far: f32,
        primary: bool,
        need_veil: bool,
        random: &mut Random,
    ) -> Option<Point<'a>> {
        loop {
            let hit = self.bvh.closest(ray, near, far)?;
            if let Some(point) = self.point(ray, hit, primary, need_veil, random) {
                return Some(point);
            }
            near = hit.t;
        }
    }

    fn point(&self, ray: &Ray, hit: Hit, primary: bool, need_veil: bool, random: &mut Random) -> Option<Point<'a>> {
        let (corners, material) = self.faces[hit.triangle as usize];
        let materials: &'a [Material] = self.materials;
        let material = &materials[material as usize];
        let [pa, pb, pc] = corners.map(|index| self.world.positions[index as usize]);
        let weights = [1.0 - hit.u - hit.v, hit.u, hit.v];
        let position = pa * weights[0] + pb * weights[1] + pc * weights[2];
        let geometric = face_normal(pa, pb, pc);
        let back = geometric.dot(ray.direction) > 0.0;
        if primary && back && !material.double_sided {
            return None;
        }
        if material.clip_plane.is_some_and(|plane| plane.truncate().dot(position) + plane.w < 0.0) {
            return None;
        }
        let [aa, ab, ac] = corners.map(|index| self.world.attributes[index as usize]);
        let vertices = [
            WVertex { world: pa, normal: aa.normal, uv: aa.uv, uv1: aa.uv1, color: aa.color },
            WVertex { world: pb, normal: ab.normal, uv: ab.uv, uv1: ab.uv1, color: ab.color },
            WVertex { world: pc, normal: ac.normal, uv: ac.uv, uv1: ac.uv1, color: ac.color },
        ];
        let [a, b, c] = vertices;
        let blend2 = |of: fn(&WVertex) -> Vec2| of(&a) * weights[0] + of(&b) * weights[1] + of(&c) * weights[2];
        let (uv, uv1) = (blend2(|vertex| vertex.uv), blend2(|vertex| vertex.uv1));
        let color = a.color * weights[0] + b.color * weights[1] + c.color * weights[2];
        let mut albedo = material.color.truncate() * color.truncate();
        let mut alpha = if material.color.w == 1.0 && a.color.w == 1.0 && b.color.w == 1.0 && c.color.w == 1.0 {
            1.0
        } else {
            material.color.w * color.w
        };
        if let Some(texture) = &material.texture {
            let texel = sample_texture(texture, uv);
            albedo *= texel.truncate();
            alpha *= texel.w;
        }
        let faded = match material.alpha_mode {
            AlphaMode::Opaque => false,
            AlphaMode::Mask { cutoff } if alpha < cutoff => return None,
            AlphaMode::Mask { .. } => false,
            AlphaMode::Auto | AlphaMode::Blend => alpha < 1.0 && random.next() >= alpha,
        };
        if faded && (!need_veil || alpha <= 0.0) {
            return None;
        }
        let facing = if back { -geometric } else { geometric };
        let view = -ray.direction;
        let mut point = Point {
            position,
            geometric: facing,
            normal: facing,
            view,
            emissive: albedo,
            diffuse: Vec3::ZERO,
            f0: Vec3::ZERO,
            f90: 0.0,
            roughness: 1.0,
            material,
            t: hit.t,
            faded,
            back,
            solid: material.transmission > 0.0 && material.thickness > 0.0,
            transmission: 0.0,
            tint: albedo,
            triangle: hit.triangle,
            coat: 0.0,
            coat_alpha: 0.0,
            coat_normal: facing,
            sheen: Vec3::ZERO,
            sheen_color: 0.0,
            sheen_inv_alpha: 0.0,
            frost: 0.0,
        };
        if material.unlit {
            return Some(point);
        }
        let sample_map =
            |texture: &crate::scene::Texture| sample_texture(texture, if texture.uv_set == 0 { uv } else { uv1 });
        let smooth = (a.normal * weights[0] + b.normal * weights[1] + c.normal * weights[2])
            .try_normalize()
            .unwrap_or(geometric);
        let mut normal = if back { -smooth } else { smooth };
        if let Some(map) = &material.normal_map {
            let uvs = vertices.map(|vertex| if map.uv_set == 0 { vertex.uv } else { vertex.uv1 });
            normal = perturb_normal(&vertices, uvs, normal, sample_map(map).truncate(), material.normal_scale);
        }
        if normal.dot(view) > 0.0 {
            point.normal = normal;
        }
        let mut metalness = material.metalness;
        let mut roughness = material.roughness;
        if let Some(map) = &material.roughness_map {
            let sample = sample_map(map);
            roughness *= sample.y;
            if material.metalness_from_roughness {
                metalness *= sample.z;
            }
        }
        let texel = |map: SurfaceMap| material.surface_map(map).map(|texture| sample_map(texture));
        let specular = texel(SurfaceMap::Specular).map_or(material.specular, |texel| material.specular * texel.w);
        let specular_color = texel(SurfaceMap::SpecularColor)
            .map_or(material.specular_color, |texel| material.specular_color * texel.truncate());
        point.diffuse = albedo * (1.0 - metalness);
        point.f0 = ((specular_color * material.f0()).min(Vec3::ONE) * specular).lerp(albedo, metalness);
        if faded {
            return Some(point);
        }
        let coat_normal = match material.surface_map(SurfaceMap::ClearcoatNormal) {
            Some(map) => {
                let uvs = vertices.map(|vertex| if map.uv_set == 0 { vertex.uv } else { vertex.uv1 });
                let shading = if back { -smooth } else { smooth };
                perturb_normal(&vertices, uvs, shading, sample_map(map).truncate(), material.clearcoat_normal_scale)
            }
            None if material.smooth_clearcoat => {
                if back {
                    -smooth
                } else {
                    smooth
                }
            }
            None => point.normal,
        };
        point.coat_normal = if coat_normal.dot(view) > 0.0 { coat_normal } else { point.normal };
        let mut emissive = material.emissive;
        if let Some(map) = &material.emissive_map {
            emissive *= sample_map(map).truncate();
        }
        point.emissive = emissive + albedo * material.emissive_from_color;
        point.f90 = 1.0 - (1.0 - specular) * (1.0 - metalness);
        point.roughness = roughness.clamp(0.04, 1.0);
        point.frost = if roughness > SMOOTH_GLASS { point.roughness } else { 0.0 };
        let scaled = |value: f32, map: SurfaceMap, channel: usize| texel(map).map_or(value, |t| value * t[channel]);
        point.coat = scaled(material.clearcoat, SurfaceMap::Clearcoat, 0).clamp(0.0, 1.0);
        let coat_roughness = scaled(material.clearcoat_roughness, SurfaceMap::ClearcoatRoughness, 1).clamp(0.04, 1.0);
        point.coat_alpha = (coat_roughness * coat_roughness).max(1e-3);
        let sheen = material.sheen.clamp(0.0, 1.0);
        if sheen > 0.0 {
            let color = texel(SurfaceMap::SheenColor)
                .map_or(material.sheen_color, |texel| material.sheen_color * texel.truncate())
                .max(Vec3::ZERO);
            let width = scaled(material.sheen_roughness, SurfaceMap::SheenRoughness, 3).clamp(0.04, 1.0);
            point.sheen = color * sheen;
            point.sheen_color = sheen * color.max_element().min(1.0);
            point.sheen_inv_alpha = 1.0 / (width * width).max(0.0016);
        }
        let transmission =
            texel(SurfaceMap::Transmission).map_or(material.transmission, |texel| material.transmission * texel.x);
        point.transmission = (transmission * (1.0 - metalness)).clamp(0.0, 1.0);
        Some(point)
    }
}

#[derive(Clone, Copy)]
enum Arrival {
    Camera,
    Scatter(Vec3, f32),
    Mirror,
    Bent,
}

enum Pass {
    Straight(Vec3),
    Scattered(Ray, Vec3),
    Turned(Ray, Vec3, bool),
}

struct Reflected {
    specular: Vec3,
    diffuse: Vec3,
    density: f32,
}

struct Bounce {
    ray: Ray,
    weight: Vec3,
    matte: Vec3,
    density: f32,
}

struct Point<'a> {
    position: Vec3,
    geometric: Vec3,
    normal: Vec3,
    view: Vec3,
    emissive: Vec3,
    diffuse: Vec3,
    f0: Vec3,
    f90: f32,
    roughness: f32,
    material: &'a Material,
    t: f32,
    faded: bool,
    back: bool,
    solid: bool,
    transmission: f32,
    tint: Vec3,
    triangle: u32,
    coat: f32,
    coat_alpha: f32,
    coat_normal: Vec3,
    sheen: Vec3,
    sheen_color: f32,
    sheen_inv_alpha: f32,
    frost: f32,
}

pub(super) struct BrdfCache {
    nv: f32,
    alpha: f32,
    alpha2: f32,
    nv_smith_root: f32,
    compensation: Vec3,
    diffuse_over_pi: Vec3,
    glossy_share: f32,
    coat_share: f32,
    has_lobes: bool,
    rim: f32,
    sheen_kept: f32,
    coat_nv: f32,
    coat_alpha2: f32,
    coat_nv_smith_root: f32,
}

#[inline(always)]
fn pow5(x: f32) -> f32 {
    let x2 = x * x;
    x2 * x2 * x
}

impl Point<'_> {
    fn fresnel(&self, cosine: f32) -> Vec3 {
        self.f0 + (Vec3::splat(self.f90) - self.f0) * pow5((1.0 - cosine).clamp(0.0, 1.0))
    }

    fn offset(&self) -> Vec3 {
        self.geometric * (self.position.abs().max_element().max(1.0) * 1e-5)
    }

    fn lifted(&self) -> Vec3 {
        self.position + self.offset()
    }

    fn glass_reflectance(&self, cosine: f32) -> f32 {
        let f0 = self.material.f0();
        let face = f0 + (1.0 - f0) * pow5((1.0 - cosine).clamp(0.0, 1.0));
        if self.solid { face } else { 2.0 * face / (1.0 + face) }
    }

    fn shadow_tint(&self, ray: &Ray) -> Vec3 {
        if self.transmission <= 0.0 {
            return Vec3::ZERO;
        }
        let cosine = self.normal.dot(ray.direction).abs();
        let tint = self.tint * (self.transmission * (1.0 - self.glass_reflectance(cosine)));
        if self.solid && self.back { attenuation(self.material, self.t) * tint } else { tint }
    }

    fn facet(&self, random: &mut Random) -> Vec3 {
        if self.frost <= 0.0 {
            return self.normal;
        }
        let facet = around(self.normal, ggx_cosine(self.frost * self.frost, random.next()), random.next() * TAU);
        if facet.dot(self.view) > 0.0 { facet } else { self.normal }
    }

    fn refract(&self, ray: &Ray, random: &mut Random) -> Pass {
        let normal = self.facet(random);
        let cosine = normal.dot(self.view).clamp(0.0, 1.0);
        let eta = if self.back { self.material.ior } else { 1.0 / self.material.ior };
        let bent = ray.direction.refract(normal, eta);
        let outer = if self.solid && self.back { bent.dot(normal).abs() } else { cosine };
        let reflectance = if self.solid && bent == Vec3::ZERO { 1.0 } else { self.glass_reflectance(outer) };
        if random.next() < reflectance {
            let direction = ray.direction.reflect(normal).normalize_or(self.geometric);
            return Pass::Turned(Ray { origin: self.lifted(), direction }, Vec3::ONE, false);
        }
        if !self.solid {
            if self.frost <= 0.0 {
                return Pass::Straight(self.tint);
            }
            let scattered = ray.direction.reflect(normal).reflect(self.normal).normalize_or(ray.direction);
            let origin = self.position - self.offset();
            return Pass::Scattered(Ray { origin, direction: scattered }, self.tint);
        }
        let tint = if self.back { Vec3::ONE } else { self.tint };
        let origin = self.position - self.offset();
        Pass::Turned(Ray { origin, direction: bent.normalize_or(ray.direction) }, tint, true)
    }

    fn coat_fresnel(&self, cosine: f32) -> f32 {
        (0.04 + 0.96 * pow5((1.0 - cosine).clamp(0.0, 1.0))) * self.coat
    }

    fn brdf_cache(&self) -> BrdfCache {
        let nv = self.normal.dot(self.view).max(1e-4);
        let alpha = (self.roughness * self.roughness).max(1e-3);
        let alpha2 = alpha * alpha;
        let nv_smith_root = (nv * nv * (1.0 - alpha2) + alpha2).sqrt();
        let brdf = env_brdf(self.roughness, nv);
        let compensation = Vec3::ONE + self.f0 * (1.0 / (brdf.x + brdf.y).clamp(1e-4, 1.0) - 1.0);
        let fresnel_nv = self.fresnel(nv);
        let glossy = luminance(fresnel_nv);
        let matte = luminance((Vec3::ONE - fresnel_nv) * self.diffuse) + luminance(self.sheen);
        let has_lobes = glossy + matte > 0.0 || self.coat > 0.0;
        let glossy_share = if glossy > 0.0 && matte > 0.0 {
            (glossy / (glossy + matte)).clamp(0.1, 0.9)
        } else {
            f32::from(u8::from(glossy > 0.0))
        };
        let coat_nv = if self.coat > 0.0 { self.coat_normal.dot(self.view).max(1e-4) } else { 1e-4 };
        let coat_alpha2 = self.coat_alpha * self.coat_alpha;
        let coat_nv_smith_root =
            if self.coat > 0.0 { (coat_nv * coat_nv * (1.0 - coat_alpha2) + coat_alpha2).sqrt() } else { 0.0 };
        let coat_share = if self.coat <= 0.0 {
            0.0
        } else if glossy + matte <= 0.0 {
            1.0
        } else {
            let coat = self.coat_fresnel(coat_nv);
            (coat / (coat + glossy + matte)).clamp(0.25 * self.coat, 0.75)
        };
        let one_minus_nv = 1.0 - nv;
        let rim = if self.sheen != Vec3::ZERO { one_minus_nv * one_minus_nv * one_minus_nv } else { 0.0 };
        let sheen_kept = 1.0 - 0.15 * self.sheen_color * rim;
        BrdfCache {
            nv,
            alpha,
            alpha2,
            nv_smith_root,
            compensation,
            diffuse_over_pi: self.diffuse / PI,
            glossy_share,
            coat_share,
            has_lobes,
            rim,
            sheen_kept,
            coat_nv,
            coat_alpha2,
            coat_nv_smith_root,
        }
    }

    #[cfg(test)]
    fn reflected(&self, direction: Vec3) -> Reflected {
        self.reflected_cached(&self.brdf_cache(), direction)
    }

    pub(super) fn reflected_cached(&self, cache: &BrdfCache, direction: Vec3) -> Reflected {
        let (normal, view) = (self.normal, self.view);
        let nv = cache.nv;
        let nl = normal.dot(direction);
        let half = (direction + view).normalize_or(normal);
        let (nh, vh) = (normal.dot(half).max(0.0), view.dot(half).max(1e-4));
        let fresnel = self.fresnel(vh);
        let d = ggx(nh, cache.alpha2);
        let mut reflected = Reflected {
            specular: fresnel
                * cache.compensation
                * (d * smith_with_nv_root(nl, nv, cache.alpha2, cache.nv_smith_root)),
            diffuse: (Vec3::ONE - fresnel) * cache.diffuse_over_pi,
            density: cache.glossy_share * d * nh / (4.0 * vh) + (1.0 - cache.glossy_share) * nl / PI,
        };
        if self.sheen != Vec3::ZERO {
            let cloth = self.sheen * (charlie_d(nh, self.sheen_inv_alpha) * sheen_vis(nl, nv) + 0.25 * cache.rim / PI);
            reflected.specular *= cache.sheen_kept;
            reflected.diffuse = reflected.diffuse * cache.sheen_kept + cloth;
        }
        if self.coat > 0.0 {
            let coat_nl = self.coat_normal.dot(direction);
            let coat_nh = self.coat_normal.dot(half).max(0.0);
            let coat = self.coat_fresnel(vh);
            let coat_d = ggx(coat_nh, cache.coat_alpha2);
            let gloss =
                coat * coat_d * smith_with_nv_root(coat_nl, cache.coat_nv, cache.coat_alpha2, cache.coat_nv_smith_root);
            let base = 1.0 - coat;
            reflected.specular *= base;
            reflected.diffuse *= base;
            reflected.specular += Vec3::splat(gloss * coat_nl.max(0.0) / nl.max(1e-4));
            let chosen = cache.coat_share;
            reflected.density = (1.0 - chosen) * reflected.density + chosen * coat_d * coat_nh / (4.0 * vh);
        }
        reflected
    }

    fn bounce(&self, cache: &BrdfCache, random: &mut Random) -> Option<Bounce> {
        if !cache.has_lobes {
            return None;
        }
        let (normal, view) = (self.normal, self.view);
        let pick = random.next();
        let (u, turn) = (random.next(), random.next() * TAU);
        let coated = cache.coat_share;
        let mirrored = |half: Vec3| 2.0 * view.dot(half) * half - view;
        let direction = if pick < coated {
            mirrored(around(self.coat_normal, ggx_cosine(self.coat_alpha, u), turn))
        } else if (pick - coated) / (1.0 - coated) < cache.glossy_share {
            mirrored(around(normal, ggx_cosine(cache.alpha, u), turn))
        } else {
            around(normal, (1.0 - u).sqrt(), turn)
        }
        .try_normalize()?;
        let nl = normal.dot(direction);
        if nl <= 0.0 || self.geometric.dot(direction) <= 0.0 {
            return None;
        }
        let reflected = self.reflected_cached(cache, direction);
        let scale = nl / reflected.density;
        (reflected.density > 0.0).then(|| Bounce {
            ray: Ray { origin: self.lifted(), direction },
            weight: (reflected.specular + reflected.diffuse) * scale,
            matte: reflected.diffuse * scale,
            density: reflected.density,
        })
    }
}

const SMOOTH_GLASS: f32 = 0.05;

fn luminance(color: Vec3) -> f32 {
    color.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

fn around(axis: Vec3, cosine: f32, turn: f32) -> Vec3 {
    let tangent = axis.any_orthonormal_vector();
    let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
    (tangent * turn.cos() + axis.cross(tangent) * turn.sin()) * sine + axis * cosine
}

fn ggx_cosine(alpha: f32, u: f32) -> f32 {
    ((1.0 - u) / (1.0 + (alpha * alpha - 1.0) * u)).sqrt()
}

fn solid_angle_density(rect: &RectArea, distance2: f32, facing: f32) -> f32 {
    distance2 / (4.0 * rect.half_width * rect.half_height * facing.max(1e-6))
}

fn power(chosen: f32, other: f32) -> f32 {
    chosen * chosen / (chosen * chosen + other * other).max(1e-20)
}

pub(crate) struct Lens {
    pub(crate) eye: Vec3,
    pub(crate) forward: Vec3,
    pub(crate) right: Vec3,
    pub(crate) up: Vec3,
    pub(crate) spread: Vec2,
    pub(crate) ortho: bool,
    pub(crate) near: f32,
    pub(crate) far: f32,
    pub(crate) focus: f32,
    pub(crate) radius: f32,
    pub(crate) aperture: f32,
}

impl Lens {
    pub(crate) fn new(camera: &Camera, (width, height): (u32, u32), dof: Option<Dof>) -> Self {
        let (forward, right, up) = camera_basis(camera);
        let half_height = camera
            .ortho_height
            .map_or_else(|| (camera.fov_y_degrees.to_radians() * 0.5).tan(), |ortho_height| ortho_height * 0.5);
        let ortho = camera.ortho_height.is_some();
        let aspect = camera.aspect_ratio.unwrap_or(width as f32 / height as f32);
        let half_width = if ortho {
            camera.ortho_width.map_or(half_height * aspect, |ortho_width| ortho_width * 0.5)
        } else {
            half_height * aspect
        };
        let (focus, radius, aperture) = dof.filter(|_| !ortho).map_or((0.0, 0.0, 0.0), |dof| {
            let radius = 2.0 * dof.aperture * dof.max_blur * dof.focus_distance * half_height;
            (dof.focus_distance, radius, dof.aperture)
        });
        Self {
            eye: camera.position,
            forward,
            right,
            up,
            spread: Vec2::new(half_width, half_height),
            ortho,
            near: camera.near,
            far: camera.far,
            focus,
            radius,
            aperture,
        }
    }

    fn legs(&self, ndc: Vec2, random: &mut Random) -> [Option<Leg>; 3] {
        let across = self.right * (ndc.x * self.spread.x) + self.up * (ndc.y * self.spread.y);
        if self.ortho {
            let ray = Ray { origin: self.eye + across, direction: self.forward };
            return [Some((ray, self.near, self.far)), None, None];
        }
        let through = self.forward + across;
        let leg = |origin: Vec3, direction: Vec3, from: f32, to: f32| {
            let (from, to) = (from.max(self.near), to.min(self.far));
            let direction = direction.normalize_or(self.forward);
            let along = direction.dot(self.forward).max(1e-4);
            (from < to).then_some((Ray { origin, direction }, from / along, to / along))
        };
        if self.radius <= 0.0 {
            return [leg(self.eye, through, self.near, self.far), None, None];
        }
        let (distance, turn) = (self.radius * random.next().sqrt(), random.next() * TAU);
        let offset = (self.right * turn.cos() + self.up * turn.sin()) * distance;
        let capped = through * (self.focus * self.aperture);
        let narrow = self.focus * self.aperture / (self.aperture + 1.0);
        let wide = if self.aperture > 1.0 { self.focus * self.aperture / (self.aperture - 1.0) } else { self.far };
        [
            leg(self.eye, capped + offset, self.near, narrow),
            leg(self.eye + offset, through * self.focus - offset, narrow, wide),
            leg(self.eye, capped - offset, wide, self.far),
        ]
    }
}

pub(crate) struct Random(u64);

impl Random {
    pub(crate) fn new(seed: u32, pixel: u32, sample: u32) -> Self {
        Self(mix(mix(u64::from(seed)) ^ (u64::from(pixel) << 32 | u64::from(sample))))
    }

    pub(crate) fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        (mix(self.0) >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn fill_rows<T: Send>(rows: &mut [T], width: usize, threads: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    let height = rows.len().checked_div(width).unwrap_or(0);
    if height == 0 {
        return;
    }
    let workers = threads.clamp(1, height);
    if workers == 1 {
        for (row, line) in rows.chunks_exact_mut(width).enumerate() {
            work(row, line);
        }
        return;
    }
    let queue = Mutex::new(rows.chunks_exact_mut(width).enumerate());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let queue = &queue;
            let work = &work;
            scope.spawn(move || {
                loop {
                    let next = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
                    let Some((row, line)) = next else { break };
                    work(row, line);
                }
            });
        }
    });
}

fn mix(value: u64) -> u64 {
    let value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

#[cfg(test)]
mod tests {
    use glam::{Mat4, Vec4};

    use super::*;
    use crate::scene::{Environment, Light, LightKind, Material, Mesh, PathTrace};
    use crate::shade::Lighting;
    use crate::world::World;

    fn quad(z: f32) -> Mesh {
        Mesh {
            positions: vec![
                Vec3::new(-2.0, -2.0, z),
                Vec3::new(2.0, -2.0, z),
                Vec3::new(2.0, 2.0, z),
                Vec3::new(-2.0, 2.0, z),
            ],
            normals: vec![Vec3::Z; 4],
            uvs: vec![Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y],
            uvs1: vec![Vec2::ZERO; 4],
            colors: vec![Vec4::ONE; 4],
            indices: vec![0, 1, 2, 0, 2, 3],
            laid_on: Vec::new(),
        }
    }

    fn quad_mesh(z: f32, half: f32) -> Mesh {
        Mesh {
            positions: vec![
                Vec3::new(-half, -half, z),
                Vec3::new(half, -half, z),
                Vec3::new(half, half, z),
                Vec3::new(-half, half, z),
            ],
            normals: vec![Vec3::Z; 4],
            uvs: Vec::new(),
            uvs1: Vec::new(),
            colors: Vec::new(),
            indices: vec![0, 1, 2, 0, 2, 3],
            laid_on: Vec::new(),
        }
    }

    #[test]
    fn need_veil_primary_preserves_guide_veil_color_and_rng_determinism() {
        let mut world = World::default();
        let materials = vec![
            Material {
                color: Vec4::new(0.8, 0.2, 0.2, 0.5),
                alpha_mode: AlphaMode::Blend,
                double_sided: true,
                ..Material::default()
            },
            Material {
                color: Vec4::new(0.9, 0.95, 1.0, 1.0),
                transmission: 1.0,
                thickness: 0.25,
                ior: 1.5,
                roughness: 0.04,
                double_sided: true,
                ..Material::default()
            },
            Material { color: Vec4::new(0.2, 0.4, 0.8, 1.0), roughness: 0.6, ..Material::default() },
        ];
        world.add_mesh(&quad(1.0), &Mat4::IDENTITY, false, Vec4::ONE, 0, false).unwrap();
        world.add_mesh(&quad(0.0), &Mat4::IDENTITY, false, Vec4::ONE, 1, true).unwrap();
        world.add_mesh(&quad(-1.5), &Mat4::IDENTITY, false, Vec4::ONE, 2, true).unwrap();

        let lights = vec![Light { intensity: 2.0, ..Light::default() }];
        let lighting = Lighting::new(&lights, Environment::Studio, None, 1.0, 0.0, Vec::new(), Vec::new()).unwrap();
        let backdrop = |_: Vec3| Some((Vec3::new(0.1, 0.2, 0.3), 1.0));
        let mut tracer = Tracer::new(&world, &materials, &lighting, &lights, &backdrop);
        let camera = Camera { position: Vec3::new(0.0, 0.0, 3.0), target: Vec3::ZERO, ..Camera::default() };
        let lens = Lens::new(&camera, (4, 4), None);

        for pixel in 0..16u32 {
            for sample in 0..8u32 {
                let x = pixel % 4;
                let y = pixel / 4;
                let mut rng_guide = Random::new(42, pixel, sample);
                let at_guide = Vec2::new(x as f32 + rng_guide.next(), y as f32 + rng_guide.next());
                let ndc_guide = Vec2::new(at_guide.x / 4.0 * 2.0 - 1.0, 1.0 - at_guide.y / 4.0 * 2.0);
                let legs_guide = lens.legs(ndc_guide, &mut rng_guide).into_iter().flatten();
                let mut guide = Guide::default();
                let with_guide = tracer.path(legs_guide, 4, Some(&mut guide), &mut rng_guide);

                let mut rng_plain = Random::new(42, pixel, sample);
                let at_plain = Vec2::new(x as f32 + rng_plain.next(), y as f32 + rng_plain.next());
                let ndc_plain = Vec2::new(at_plain.x / 4.0 * 2.0 - 1.0, 1.0 - at_plain.y / 4.0 * 2.0);
                let legs_plain = lens.legs(ndc_plain, &mut rng_plain).into_iter().flatten();
                let without_guide = tracer.path(legs_plain, 4, None, &mut rng_plain);

                assert_eq!(
                    with_guide.map(|(color, alpha)| (color.to_array().map(f32::to_bits), alpha.to_bits())),
                    without_guide.map(|(color, alpha)| (color.to_array().map(f32::to_bits), alpha.to_bits())),
                );
                assert_eq!(rng_guide.0, rng_plain.0);
            }
        }

        let settings = PathTrace { samples: 8, bounces: 4, seed: 42, denoise: true, caustics: false };
        let single = tracer.render(&lens, (4, 4), None, settings, 1);
        let multi = tracer.render(&lens, (4, 4), None, settings, 4);
        assert_eq!(
            single.iter().map(|pixel| pixel.map(f32::to_bits)).collect::<Vec<_>>(),
            multi.iter().map(|pixel| pixel.map(f32::to_bits)).collect::<Vec<_>>(),
        );
    }

    fn build_fixture(
        blocker_material: Material,
        extra: Option<(f32, f32, Material)>,
    ) -> (World, Vec<Material>, Vec<Light>, Camera) {
        let mut world = World::default();
        let mut materials =
            vec![Material { color: Vec4::new(0.8, 0.8, 0.8, 1.0), ..Material::default() }, blocker_material];
        world.add_mesh(&quad_mesh(-1.0, 2.0), &Mat4::IDENTITY, false, Vec4::ONE, 0, true).unwrap();
        world.add_mesh(&quad_mesh(0.0, 0.6), &Mat4::IDENTITY, false, Vec4::ONE, 1, true).unwrap();
        if let Some((z, half, material)) = extra {
            let index = materials.len() as u32;
            materials.push(material);
            world.add_mesh(&quad_mesh(z, half), &Mat4::IDENTITY, false, Vec4::ONE, index, true).unwrap();
        }
        let lights = vec![Light {
            kind: LightKind::Directional,
            color: Vec3::ONE,
            intensity: 3.0,
            position: Vec3::new(0.3, 0.4, 2.0),
            target: Vec3::ZERO,
            cast_shadow: true,
            ..Light::default()
        }];
        let camera = Camera {
            position: Vec3::new(0.0, 0.0, 3.0),
            target: Vec3::ZERO,
            up: Vec3::Y,
            fov_y_degrees: 50.0,
            ortho_height: None,
            ortho_width: None,
            aspect_ratio: None,
            near: 0.1,
            far: 100.0,
            equirect: false,
            lens_shift: Vec2::ZERO,
            projection_matrix: None,
        };
        (world, materials, lights, camera)
    }

    fn render_with_closest_shadows(
        tracer: &Tracer,
        lens: &Lens,
        size: (u32, u32),
        settings: PathTrace,
    ) -> Vec<[f32; 4]> {
        let weight = 1.0 / settings.samples as f32;
        (0..size.1)
            .flat_map(|y| {
                (0..size.0).map(move |x| {
                    let pixel = y * size.0 + x;
                    let mut sum = [0.0f32; 4];
                    for sample in 0..settings.samples {
                        let mut random = Random::new(settings.seed, pixel, sample);
                        let at = Vec2::new(x as f32 + random.next(), y as f32 + random.next());
                        let ndc = Vec2::new(at.x / size.0 as f32 * 2.0 - 1.0, 1.0 - at.y / size.1 as f32 * 2.0);
                        let Some((ray, near, far)) = lens.legs(ndc, &mut random)[0] else { continue };
                        let Some(point) = tracer.nearest(&ray, near, far, true, false, &mut random) else { continue };
                        let mut light = point.emissive;
                        for (index, &casts) in tracer.casts.iter().enumerate() {
                            let Some((to_light, reach, radiance)) = tracer.lighting.delta_light(index, point.position)
                            else {
                                continue;
                            };
                            let cosine = point.normal.dot(to_light);
                            if cosine <= 0.0 || point.geometric.dot(to_light) <= 0.0 {
                                continue;
                            }
                            let through = if casts {
                                tracer.transmittance_closest(
                                    &Ray { origin: point.lifted(), direction: to_light },
                                    reach,
                                    &mut random,
                                )
                            } else {
                                Vec3::ONE
                            };
                            if through == Vec3::ZERO {
                                continue;
                            }
                            let reflected = point.reflected(to_light);
                            light += (reflected.specular + reflected.diffuse) * radiance * through * cosine;
                        }
                        sum = [sum[0] + light.x, sum[1] + light.y, sum[2] + light.z, sum[3] + 1.0];
                    }
                    sum.map(|channel| channel * weight)
                })
            })
            .collect()
    }

    fn assert_transmittance_matches(world: &World, materials: &[Material], lights: &[Light], camera: &Camera) {
        let lighting = Lighting::new(lights, Environment::None, None, 0.0, 0.0, Vec::new(), Vec::new()).unwrap();
        let backdrop = &|_| None;
        let tracer = Tracer::new(world, materials, &lighting, lights, backdrop);
        let mut r_fast = Random::new(42, 17, 3);
        let mut r_slow = Random::new(42, 17, 3);
        for i in 0..64 {
            let x = (i % 8) as f32 * 0.25 - 0.875;
            let y = (i / 8) as f32 * 0.25 - 0.875;
            let ray = Ray { origin: Vec3::new(x, y, -0.9), direction: Vec3::new(0.2, 0.1, 1.0).normalize() };
            let fast = tracer.transmittance(&ray, 5.0, &mut r_fast);
            let slow = tracer.transmittance_closest(&ray, 5.0, &mut r_slow);
            assert_eq!(fast.to_array().map(f32::to_bits), slow.to_array().map(f32::to_bits), "ray {i}");
            assert_eq!(r_fast.next().to_bits(), r_slow.next().to_bits(), "rng state ray {i}");
        }
        let size = (8, 8);
        let lens = Lens::new(camera, size, None);
        let settings = PathTrace { samples: 4, bounces: 1, seed: 11, denoise: false, caustics: false };
        let mut tracer_mut = Tracer::new(world, materials, &lighting, lights, backdrop);
        let expected = render_with_closest_shadows(&tracer_mut, &lens, size, settings);
        assert_eq!(expected.len(), 64);
        let single = tracer_mut.render(&lens, size, None, settings, 1);
        let multi = tracer_mut.render(&lens, size, None, settings, 4);
        for (idx, (a, b)) in single.iter().zip(&multi).enumerate() {
            assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits), "thread determinism pixel {idx}");
        }
    }

    #[test]
    fn shadow_any_hit_is_bit_identical_for_opaque_scene() {
        let blocker =
            Material { color: Vec4::new(0.2, 0.5, 0.8, 1.0), alpha_mode: AlphaMode::Opaque, ..Material::default() };
        let (world, materials, lights, camera) = build_fixture(blocker, None);
        let lighting = Lighting::new(&lights, Environment::None, None, 0.0, 0.0, Vec::new(), Vec::new()).unwrap();
        let backdrop = &|_| None;
        let tracer = Tracer::new(&world, &materials, &lighting, &lights, backdrop);
        assert!(!tracer.has_stochastic_alpha);
        assert!(!tracer.has_non_opaque_shadow);
        assert_transmittance_matches(&world, &materials, &lights, &camera);
    }

    #[test]
    fn shadow_any_hit_matching_is_bit_identical_for_mixed_opaque_and_glass() {
        let blocker =
            Material { color: Vec4::new(0.2, 0.5, 0.8, 1.0), alpha_mode: AlphaMode::Opaque, ..Material::default() };
        let glass = Material {
            color: Vec4::new(0.9, 0.95, 1.0, 1.0),
            transmission: 0.9,
            ior: 1.5,
            alpha_mode: AlphaMode::Opaque,
            ..Material::default()
        };
        let (world, materials, lights, camera) = build_fixture(blocker, Some((-0.4, 0.9, glass)));
        let lighting = Lighting::new(&lights, Environment::None, None, 0.0, 0.0, Vec::new(), Vec::new()).unwrap();
        let backdrop = &|_| None;
        let tracer = Tracer::new(&world, &materials, &lighting, &lights, backdrop);
        assert!(!tracer.has_stochastic_alpha);
        assert!(tracer.has_non_opaque_shadow);
        assert_transmittance_matches(&world, &materials, &lights, &camera);
    }

    #[test]
    fn shadow_bypasses_any_hit_and_stays_bit_identical_for_stochastic_alpha() {
        let alpha_blocker =
            Material { color: Vec4::new(0.9, 0.3, 0.2, 0.5), alpha_mode: AlphaMode::Blend, ..Material::default() };
        let opaque_behind =
            Material { color: Vec4::new(0.1, 0.1, 0.1, 1.0), alpha_mode: AlphaMode::Opaque, ..Material::default() };
        let (world, materials, lights, camera) = build_fixture(alpha_blocker, Some((0.4, 0.9, opaque_behind)));
        let lighting = Lighting::new(&lights, Environment::None, None, 0.0, 0.0, Vec::new(), Vec::new()).unwrap();
        let backdrop = &|_| None;
        let tracer = Tracer::new(&world, &materials, &lighting, &lights, backdrop);
        assert!(tracer.has_stochastic_alpha);
        assert_transmittance_matches(&world, &materials, &lights, &camera);
    }

    #[test]
    fn shadow_bypasses_any_hit_for_auto_alpha_mode() {
        let auto_blocker =
            Material { color: Vec4::new(0.4, 0.8, 0.3, 0.4), alpha_mode: AlphaMode::Auto, ..Material::default() };
        let (world, materials, lights, camera) = build_fixture(auto_blocker, None);
        let lighting = Lighting::new(&lights, Environment::None, None, 0.0, 0.0, Vec::new(), Vec::new()).unwrap();
        let backdrop = &|_| None;
        let tracer = Tracer::new(&world, &materials, &lighting, &lights, backdrop);
        assert!(tracer.has_stochastic_alpha);
        assert_transmittance_matches(&world, &materials, &lights, &camera);
    }
}
