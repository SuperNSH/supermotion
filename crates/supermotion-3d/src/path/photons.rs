use std::f32::consts::{PI, TAU};
use std::ops::Range;

use glam::Vec3;
use rustc_hash::FxHashMap;

use super::bvh::Ray;
use super::{BrdfCache, Pass, Point, Random, Tracer, around};
use crate::parallel;
use crate::refraction::attenuation;
use crate::scene::MAX_PATH_BOUNCES;

const PER_LIGHT: usize = 200_000;
const CHUNK: usize = 4096;
const RADIUS_SHARE: f32 = 1.0 / 40.0;

struct Caster {
    faces: Range<u32>,
    center: Vec3,
    radius: f32,
}

#[derive(Clone, Copy)]
struct Photon {
    position: Vec3,
    normal: Vec3,
    from: Vec3,
    power: Vec3,
}

pub(super) struct Photons {
    inv_radius: f32,
    reach: f32,
    inv_reach: f32,
    max_plane: f32,
    scale: f32,
    bounds: [Vec3; 2],
    cells: FxHashMap<[i32; 3], (u32, u32)>,
    photons: Vec<Photon>,
}

fn casters(tracer: &Tracer) -> Vec<Caster> {
    let mut first = 0;
    let mut casters = Vec::new();
    for part in &tracer.world.parts {
        let faces = first..first + part.corners.len() as u32;
        first = faces.end;
        let material = &tracer.materials[part.material as usize];
        let center = (part.bounds[0] + part.bounds[1]) * 0.5;
        let radius = (part.bounds[1] - part.bounds[0]).length() * 0.5;
        if !material.unlit && material.transmission > 0.0 && material.thickness > 0.0 && radius > 0.0 {
            casters.push(Caster { faces, center, radius });
        }
    }
    casters
}

#[inline(always)]
fn cell(position: Vec3, inv_size: f32) -> [i32; 3] {
    (position * inv_size).floor().to_array().map(|axis| axis as i32)
}

impl Photons {
    pub(super) fn trace(tracer: &Tracer, seed: u32, threads: usize) -> Option<Self> {
        let casters = casters(tracer);
        let surface: f32 = casters.iter().map(|caster| caster.radius * caster.radius).sum();
        if casters.is_empty() {
            return None;
        }
        let radius = surface.sqrt() * RADIUS_SHARE;
        let [low, high] = tracer.world.parts.iter().fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[low, high], part| {
            [low.min(part.bounds[0]), high.max(part.bounds[1])]
        });
        let span = (high - low).length();
        let mut photons = Vec::new();
        let mut stream = 0u32;
        for (light, _) in tracer.casts.iter().enumerate().filter(|(_, casts)| **casts) {
            for caster in &casters {
                let count = (PER_LIGHT as f32 * (caster.radius * caster.radius / surface)).ceil() as usize;
                let chunks = parallel::map(count.div_ceil(CHUNK), threads, |chunk| {
                    (chunk * CHUNK..count.min((chunk + 1) * CHUNK))
                        .filter_map(|index| {
                            let mut random = Random::new(!seed, u32::MAX - stream, index as u32);
                            let (ray, emission) = emit(tracer, light, caster, span, &mut random)?;
                            follow(tracer, ray, (light, emission), caster, count, &mut random)
                        })
                        .collect::<Vec<_>>()
                });
                photons.extend(chunks.into_iter().flatten());
                stream += 1;
            }
        }
        let inv_radius = 1.0 / radius;
        let mut low = Vec3::INFINITY;
        let mut high = Vec3::NEG_INFINITY;
        let mut keyed: Vec<([i32; 3], Photon)> = photons
            .into_iter()
            .map(|photon| {
                low = low.min(photon.position);
                high = high.max(photon.position);
                (cell(photon.position, inv_radius), photon)
            })
            .collect();
        keyed.sort_by_key(|(key, _)| *key);
        let mut cells = FxHashMap::default();
        let mut start = 0;
        for run in keyed.chunk_by(|a, b| a.0 == b.0) {
            cells.insert(run[0].0, (start as u32, (start + run.len()) as u32));
            start += run.len();
        }
        let photons: Vec<Photon> = keyed.into_iter().map(|(_, photon)| photon).collect();
        let bounds = if photons.is_empty() {
            [Vec3::INFINITY, Vec3::NEG_INFINITY]
        } else {
            [low - Vec3::splat(radius), high + Vec3::splat(radius)]
        };
        let reach = radius * radius;
        Some(Self {
            inv_radius,
            reach,
            inv_reach: 1.0 / reach,
            max_plane: radius * 0.25,
            scale: 2.0 / (PI * reach),
            bounds,
            cells,
            photons,
        })
    }

    pub(super) fn gather(&self, point: &Point, brdf: &BrdfCache) -> Vec3 {
        if point.position.cmplt(self.bounds[0]).any() || point.position.cmpgt(self.bounds[1]).any() {
            return Vec3::ZERO;
        }
        let [x, y, z] = cell(point.position, self.inv_radius);
        let reach = self.reach;
        let inv_reach = self.inv_reach;
        let max_plane = self.max_plane;
        let mut sum = Vec3::ZERO;
        for i in -1..=1 {
            for j in -1..=1 {
                for k in -1..=1 {
                    let Some(&(start, end)) = self.cells.get(&[x + i, y + j, z + k]) else { continue };
                    for photon in &self.photons[start as usize..end as usize] {
                        let offset = photon.position - point.position;
                        let distance = offset.length_squared();
                        if distance >= reach
                            || photon.normal.dot(point.geometric) < 0.7
                            || offset.dot(point.geometric).abs() > max_plane
                            || point.normal.dot(photon.from) <= 0.0
                        {
                            continue;
                        }
                        let reflected = point.reflected_cached(brdf, photon.from);
                        sum += (reflected.specular + reflected.diffuse) * photon.power * (1.0 - distance * inv_reach);
                    }
                }
            }
        }
        sum * self.scale
    }
}

enum Emission {
    Sun { area: f32 },
    Lamp { solid_angle: f32 },
    Panel(Vec3),
}

fn toward_sphere(from: Vec3, caster: &Caster, random: &mut Random) -> (Vec3, f32) {
    let offset = caster.center - from;
    let distance = offset.length();
    let widest = if distance > caster.radius {
        let ratio = caster.radius / distance;
        (1.0 - ratio * ratio).max(0.0).sqrt()
    } else {
        -1.0
    };
    let cosine = 1.0 - random.next() * (1.0 - widest);
    let direction = around(offset.normalize_or(Vec3::Y), cosine, random.next() * TAU);
    (direction, TAU * (1.0 - widest))
}

fn emit(tracer: &Tracer, light: usize, caster: &Caster, span: f32, random: &mut Random) -> Option<(Ray, Emission)> {
    if let Some(rect) = tracer.lighting.rect_light(light) {
        let across = rect.right * ((random.next() * 2.0 - 1.0) * rect.half_width);
        let along = rect.up * ((random.next() * 2.0 - 1.0) * rect.half_height);
        let origin = rect.position + across + along;
        let (direction, solid_angle) = toward_sphere(origin, caster, random);
        let facing = direction.dot(rect.forward);
        let area = 4.0 * rect.half_width * rect.half_height;
        let power = rect.radiance * (facing * area * solid_angle);
        return (facing > 0.0).then_some((Ray { origin, direction }, Emission::Panel(power)));
    }
    if let Some(origin) = tracer.lighting.lamp_position(light) {
        let (direction, solid_angle) = toward_sphere(origin, caster, random);
        return Some((Ray { origin, direction }, Emission::Lamp { solid_angle }));
    }
    let (to_light, _, _) = tracer.lighting.delta_light(light, caster.center)?;
    let (distance, turn) = (caster.radius * random.next().sqrt(), random.next() * TAU);
    let (side, up) = to_light.any_orthonormal_pair();
    let origin = caster.center + (side * turn.cos() + up * turn.sin()) * distance + to_light * span;
    let area = PI * caster.radius * caster.radius;
    Some((Ray { origin, direction: -to_light }, Emission::Sun { area }))
}

fn follow(
    tracer: &Tracer,
    mut ray: Ray,
    (light, emission): (usize, Emission),
    caster: &Caster,
    count: usize,
    random: &mut Random,
) -> Option<Photon> {
    let mut through = Vec3::ONE;
    let mut near = 0.0;
    let mut point = loop {
        let point = tracer.visible(&ray, near, f32::INFINITY, false, random)?;
        if point.solid {
            break point;
        }
        through *= point.shadow_tint(&ray);
        if through == Vec3::ZERO {
            return None;
        }
        near = point.t;
    };
    if !caster.faces.contains(&point.triangle) {
        return None;
    }
    let lit = |position: Vec3| tracer.lighting.delta_light(light, position).map(|(_, _, radiance)| radiance);
    let emitted = match emission {
        Emission::Sun { area } => lit(point.position)? * area,
        Emission::Lamp { solid_angle } => lit(point.position)? * (point.t * point.t * solid_angle),
        Emission::Panel(power) => power,
    };
    let mut power = emitted * through / count as f32;
    let mut focused = false;
    let mut interfaces = 0;
    loop {
        if point.back && point.solid {
            power *= attenuation(point.material, point.t);
        }
        let mut near = 0.0;
        if point.transmission > 0.0 && random.next() < point.transmission && interfaces < MAX_PATH_BOUNCES {
            interfaces += 1;
            match point.refract(&ray, random) {
                Pass::Straight(tint) => {
                    power *= tint;
                    near = point.t;
                }
                Pass::Scattered(next, tint) => {
                    power *= tint;
                    ray = next;
                }
                Pass::Turned(next, tint, crossed) => {
                    power *= tint;
                    focused |= crossed && point.solid;
                    ray = next;
                }
            }
        } else {
            return focused.then_some(Photon {
                position: point.position,
                normal: point.geometric,
                from: -ray.direction,
                power,
            });
        }
        point = tracer.visible(&ray, near, f32::INFINITY, false, random)?;
    }
}
