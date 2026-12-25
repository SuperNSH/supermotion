mod bvh;

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};

use bvh::{Bvh, Hit, Ray};

use crate::error::{Error, Result};
use crate::parallel;
use crate::raster::{WVertex, perturb_normal, sample_texture};
use crate::render::{camera_basis, face_normal};
use crate::scene::{AlphaMode, Blending, Camera, Dof, Material, Object, PathTrace, Scene};
use crate::shade::{Lighting, env_brdf, ggx, smith};
use crate::surface_maps::SurfaceMap;
use crate::world::World;

pub(crate) fn check(scene: &Scene, settings: PathTrace) -> Result<()> {
    settings.check()?;
    let refuse = |what: &str| Err(Error::new(format!("Scene3D: path mode does not draw {what}")));
    if scene.fog.is_some_and(|fog| fog.is_active()) {
        return refuse("fog");
    }
    if scene.ssao.is_some_and(|ssao| ssao.intensity > 0.0) {
        return refuse("ssao; it traces its own contact shading");
    }
    if !scene.lights.is_empty() {
        return refuse("a Light yet; light the scene with the environment and emissive materials");
    }
    for object in &scene.objects {
        let material = match object {
            Object::Mesh { material, .. } | Object::InstancedMesh { material, .. } => material,
            Object::Line { .. } => return refuse("Line3D"),
            Object::LineSegments { .. } => return refuse("LineSegments3D"),
            Object::Points { .. } => return refuse("Points3D"),
            Object::Sprite { .. } => return refuse("Sprite3D"),
            Object::Reflector { .. } => return refuse("Reflector3D; use a metal plane"),
            Object::ContactShadows { .. } => return refuse("ContactShadows3D"),
        };
        let shader = material.shader.as_ref().map(|shader| shader.surface);
        for (name, present) in [
            ("surfaceMaterial", shader == Some(true)),
            ("shaderMaterial", shader == Some(false)),
            ("matcap", material.matcap.is_some()),
            ("toonSteps", material.toon_steps >= 2),
            ("wireframe", material.wireframe),
            ("shadowCatcher", material.shadow_catcher.is_some()),
            ("transmission yet", material.transmission > 0.0),
            ("additive blending", material.blending == Blending::Additive),
        ] {
            if present {
                return refuse(name);
            }
        }
    }
    Ok(())
}

pub(crate) struct Tracer<'a> {
    world: &'a World,
    materials: &'a [Material],
    lighting: &'a Lighting,
    faces: Vec<([u32; 3], u32)>,
    bvh: Bvh,
}

impl<'a> Tracer<'a> {
    pub(crate) fn new(world: &'a World, materials: &'a [Material], lighting: &'a Lighting) -> Self {
        let faces: Vec<([u32; 3], u32)> = world
            .parts
            .iter()
            .flat_map(|part| world.corners[part.corners.clone()].iter().map(|&corners| (corners, part.material)))
            .collect();
        let bvh =
            Bvh::new(faces.iter().map(|(corners, _)| corners.map(|index| world.positions[index as usize])).collect());
        Self { world, materials, lighting, faces, bvh }
    }

    pub(crate) fn render(&self, lens: &Lens, size: (u32, u32), settings: PathTrace, threads: usize) -> Vec<[f32; 4]> {
        let weight = 1.0 / settings.samples as f32;
        let rows = parallel::map(size.1 as usize, threads, |y| {
            (0..size.0)
                .map(|x| {
                    let pixel = y as u32 * size.0 + x;
                    let mut sum = [0.0f32; 4];
                    for sample in 0..settings.samples {
                        let mut random = Random::new(settings.seed, pixel, sample);
                        let at = Vec2::new(x as f32 + random.next(), y as f32 + random.next());
                        let ndc = Vec2::new(at.x / size.0 as f32 * 2.0 - 1.0, 1.0 - at.y / size.1 as f32 * 2.0);
                        let (ray, near, far) = lens.ray(ndc, &mut random);
                        if let Some(light) = self.path(ray, near, far, settings.bounces, &mut random) {
                            sum = [sum[0] + light.x, sum[1] + light.y, sum[2] + light.z, sum[3] + 1.0];
                        }
                    }
                    sum.map(|channel| channel * weight)
                })
                .collect::<Vec<_>>()
        });
        rows.concat()
    }

    fn path(&self, ray: Ray, near: f32, far: f32, bounces: u32, random: &mut Random) -> Option<Vec3> {
        let mut point = self.visible(&ray, near, far, true, random)?;
        let mut light = point.emissive;
        let mut throughput = Vec3::ONE;
        for _ in 0..bounces {
            let Some((ray, weight)) = point.bounce(random) else { break };
            throughput *= weight;
            let Some(next) = self.visible(&ray, 0.0, f32::INFINITY, false, random) else {
                light += throughput * self.lighting.sky_radiance(ray.direction);
                break;
            };
            point = next;
            light += throughput * point.emissive;
        }
        Some(light)
    }

    fn visible(&self, ray: &Ray, mut near: f32, far: f32, primary: bool, random: &mut Random) -> Option<Point> {
        loop {
            let hit = self.bvh.closest(ray, near, far)?;
            if let Some(point) = self.point(ray, hit, primary, random) {
                return Some(point);
            }
            near = hit.t;
        }
    }

    fn point(&self, ray: &Ray, hit: Hit, primary: bool, random: &mut Random) -> Option<Point> {
        let (corners, material) = self.faces[hit.triangle as usize];
        let material = &self.materials[material as usize];
        let vertices: [WVertex; 3] = corners.map(|index| self.world.vertex(index));
        let [a, b, c] = vertices;
        let weights = [1.0 - hit.u - hit.v, hit.u, hit.v];
        let blend2 = |of: fn(&WVertex) -> Vec2| of(&a) * weights[0] + of(&b) * weights[1] + of(&c) * weights[2];
        let position = a.world * weights[0] + b.world * weights[1] + c.world * weights[2];
        let geometric = face_normal(a.world, b.world, c.world);
        let back = geometric.dot(ray.direction) > 0.0;
        if primary && back && !material.double_sided {
            return None;
        }
        if material.clip_plane.is_some_and(|plane| plane.truncate().dot(position) + plane.w < 0.0) {
            return None;
        }
        let (uv, uv1) = (blend2(|vertex| vertex.uv), blend2(|vertex| vertex.uv1));
        let color = a.color * weights[0] + b.color * weights[1] + c.color * weights[2];
        let mut albedo = material.color.truncate() * color.truncate();
        let mut alpha = material.color.w * color.w;
        if let Some(texture) = &material.texture {
            let texel = sample_texture(texture, uv);
            albedo *= texel.truncate();
            alpha *= texel.w;
        }
        let through = match material.alpha_mode {
            AlphaMode::Opaque => false,
            AlphaMode::Mask { cutoff } => alpha < cutoff,
            AlphaMode::Auto | AlphaMode::Blend => alpha < 1.0 && random.next() >= alpha,
        };
        if through {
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
        let mut emissive = material.emissive;
        if let Some(map) = &material.emissive_map {
            emissive *= sample_map(map).truncate();
        }
        point.emissive = emissive + albedo * material.emissive_from_color;
        point.diffuse = albedo * (1.0 - metalness);
        point.f0 = ((specular_color * material.f0()).min(Vec3::ONE) * specular).lerp(albedo, metalness);
        point.f90 = 1.0 - (1.0 - specular) * (1.0 - metalness);
        point.roughness = roughness.clamp(0.04, 1.0);
        Some(point)
    }
}

struct Point {
    position: Vec3,
    geometric: Vec3,
    normal: Vec3,
    view: Vec3,
    emissive: Vec3,
    diffuse: Vec3,
    f0: Vec3,
    f90: f32,
    roughness: f32,
}

impl Point {
    fn fresnel(&self, cosine: f32) -> Vec3 {
        self.f0 + (Vec3::splat(self.f90) - self.f0) * (1.0 - cosine).clamp(0.0, 1.0).powi(5)
    }

    fn bounce(&self, random: &mut Random) -> Option<(Ray, Vec3)> {
        let (normal, view) = (self.normal, self.view);
        let nv = normal.dot(view).max(1e-4);
        let alpha = (self.roughness * self.roughness).max(1e-3);
        let alpha2 = alpha * alpha;
        let luminance = Vec3::new(0.2126, 0.7152, 0.0722);
        let fresnel = self.fresnel(nv);
        let glossy = fresnel.dot(luminance);
        let matte = ((Vec3::ONE - fresnel) * self.diffuse).dot(luminance);
        if glossy + matte <= 0.0 {
            return None;
        }
        let share = match (glossy > 0.0, matte > 0.0) {
            (true, true) => (glossy / (glossy + matte)).clamp(0.1, 0.9),
            (specular, _) => f32::from(u8::from(specular)),
        };
        let pick = random.next();
        let (u, turn) = (random.next(), random.next() * TAU);
        let tangent = normal.any_orthonormal_vector();
        let around = |cosine: f32| {
            let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
            (tangent * turn.cos() + normal.cross(tangent) * turn.sin()) * sine + normal * cosine
        };
        let direction = if pick < share {
            let half = around(((1.0 - u) / (1.0 + (alpha2 - 1.0) * u)).sqrt());
            2.0 * view.dot(half) * half - view
        } else {
            around((1.0 - u).sqrt())
        }
        .try_normalize()?;
        let nl = normal.dot(direction);
        if nl <= 0.0 || self.geometric.dot(direction) <= 0.0 {
            return None;
        }
        let half = (direction + view).normalize_or(normal);
        let (nh, vh) = (normal.dot(half).max(0.0), view.dot(half).max(1e-4));
        let fresnel = self.fresnel(vh);
        let brdf = env_brdf(self.roughness, nv);
        let compensation = Vec3::ONE + self.f0 * (1.0 / (brdf.x + brdf.y).clamp(1e-4, 1.0) - 1.0);
        let specular = fresnel * compensation * (ggx(nh, alpha2) * smith(nl, nv, alpha2));
        let diffuse = (Vec3::ONE - fresnel) * self.diffuse / PI;
        let density = share * ggx(nh, alpha2) * nh / (4.0 * vh) + (1.0 - share) * nl / PI;
        let scale = self.position.abs().max_element().max(1.0) * 1e-5;
        let ray = Ray { origin: self.position + self.geometric * scale, direction };
        (density > 0.0).then(|| (ray, (specular + diffuse) * (nl / density)))
    }
}

pub(crate) struct Lens {
    eye: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    spread: Vec2,
    ortho: bool,
    near: f32,
    far: f32,
    focus: f32,
    radius: f32,
}

impl Lens {
    pub(crate) fn new(camera: &Camera, (width, height): (u32, u32), dof: Option<Dof>) -> Self {
        let (forward, right, up) = camera_basis(camera);
        let half_height = camera
            .ortho_height
            .map_or_else(|| (camera.fov_y_degrees.to_radians() * 0.5).tan(), |ortho_height| ortho_height * 0.5);
        let ortho = camera.ortho_height.is_some();
        let (focus, radius) = dof.filter(|_| !ortho).map_or((0.0, 0.0), |dof| {
            (dof.focus_distance, 2.0 * dof.aperture * dof.max_blur * dof.focus_distance * half_height)
        });
        Self {
            eye: camera.position,
            forward,
            right,
            up,
            spread: Vec2::new(half_height * width as f32 / height as f32, half_height),
            ortho,
            near: camera.near,
            far: camera.far,
            focus,
            radius,
        }
    }

    fn ray(&self, ndc: Vec2, random: &mut Random) -> (Ray, f32, f32) {
        let across = self.right * (ndc.x * self.spread.x) + self.up * (ndc.y * self.spread.y);
        if self.ortho {
            return (Ray { origin: self.eye + across, direction: self.forward }, self.near, self.far);
        }
        let through = self.forward + across;
        let mut origin = self.eye;
        let mut direction = through;
        if self.radius > 0.0 {
            let (distance, turn) = (self.radius * random.next().sqrt(), random.next() * TAU);
            let offset = (self.right * turn.cos() + self.up * turn.sin()) * distance;
            origin += offset;
            direction = through * self.focus - offset;
        }
        let direction = direction.normalize_or(self.forward);
        let along = direction.dot(self.forward).max(1e-4);
        (Ray { origin, direction }, self.near / along, self.far / along)
    }
}

struct Random(u64);

impl Random {
    fn new(seed: u32, pixel: u32, sample: u32) -> Self {
        Self(mix(mix(u64::from(seed)) ^ (u64::from(pixel) << 32 | u64::from(sample))))
    }

    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        (mix(self.0) >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn mix(value: u64) -> u64 {
    let value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}
