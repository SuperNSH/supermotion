use rapier3d::{
    dynamics::{RigidBody, SoftBody},
    math::Vector,
};
use serde_json::{Map, Value};
use supermotion_3d::noise::{FieldSpec, Seed, field};

use super::{refused, soft::Kind, stand_in::whole_mass};
use crate::Error;

#[derive(Default)]
pub(super) struct WindScratch {
    forces: Vec<Vector>,
    drags: Vec<f32>,
}

pub(super) struct Air<'a> {
    pub(super) fields: &'a [FieldSpec],
    pub(super) plane: Option<f32>,
    pub(super) time: f64,
    pub(super) step: f32,
}

impl Air<'_> {
    fn at(&self, point: Vector) -> Vector {
        let Some(scale) = self.plane else {
            let [x, y, z] = point.to_array().map(f64::from);
            return Vector::from_array(field(self.fields, x, y, z, self.time).map(|part| part as f32));
        };
        let scale = f64::from(scale);
        let [x, y, _] = field(self.fields, f64::from(point.x) * scale, -f64::from(point.y) * scale, 0.0, self.time);
        Vector::new((x / scale) as f32, (-y / scale) as f32, 0.0)
    }

    // why: a drag force held for a whole step overshoots the air speed and diverges once drag * step passes the mass.
    fn settled(&self, force: Vector, drag: f32, mass: f32) -> Vector {
        force / (1.0 + drag * self.step / mass)
    }

    pub(super) fn push(&self, body: &mut RigidBody, drag: f32) {
        let pull = (self.at(body.center_of_mass()) - body.linvel()) * drag;
        let force = self.settled(pull, drag, whole_mass(body));
        body.reset_forces(false);
        body.add_force(force, true);
    }

    pub(super) fn push_soft(&self, body: &mut SoftBody, kind: Kind, drag: f32, scratch: &mut WindScratch) {
        let count = body.num_particles();
        scratch.forces.clear();
        scratch.forces.resize(count, Vector::ZERO);
        scratch.drags.clear();
        scratch.drags.resize(count, 0.0);
        if kind == Kind::Rope {
            for (particle, (force, held)) in scratch.forces.iter_mut().zip(&mut scratch.drags).enumerate() {
                *held = drag / count as f32;
                *force = (self.at(body.particle_position(particle)) - body.particle_velocity(particle)) * *held;
            }
        } else {
            for face in body.boundary() {
                let corners = face.map(|corner| corner as usize);
                let [a, b, c] = corners.map(|corner| body.particle_position(corner));
                let normal = (b - a).cross(c - a);
                let twice_area = normal.length();
                if twice_area == 0.0 {
                    continue;
                }
                let [u, v, w] = corners.map(|corner| body.particle_velocity(corner));
                let relative = self.at((a + b + c) / 3.0) - (u + v + w) / 3.0;
                let push = normal * (drag * relative.dot(normal) / twice_area / 6.0);
                for corner in corners {
                    scratch.forces[corner] += push;
                    scratch.drags[corner] += drag * twice_area / 6.0;
                }
            }
        }
        body.reset_forces(false);
        for (particle, (&force, &held)) in scratch.forces.iter().zip(&scratch.drags).enumerate() {
            let force = self.settled(force, held, body.particles()[particle].mass());
            if force != Vector::ZERO {
                body.add_particle_force(particle, force, true);
            }
        }
    }
}

pub(super) fn fields(value: Option<&Value>) -> Result<Option<Vec<FieldSpec>>, Error> {
    let Some(value) = value else { return Ok(None) };
    let listed = value.as_array().ok_or_else(|| refused(format!("wind must be a list of fields, got {value}")))?;
    listed
        .iter()
        .enumerate()
        .map(|(index, value)| one(&format!("wind[{index}]"), value))
        .collect::<Result<_, _>>()
        .map(Some)
}

fn one(at: &str, value: &Value) -> Result<FieldSpec, Error> {
    let spec = value.as_object().ok_or_else(|| refused(format!("{at} must be an object")))?;
    let kind = spec.get("type").unwrap_or(&Value::Null);
    let (name, own): (&str, &[&str]) = match kind.as_str() {
        Some(name @ "wind") => (name, &["x", "y", "z"]),
        Some(name @ "noise") => (name, &["scale", "strength", "speed", "seed"]),
        Some(name @ "vortex") => (name, &["x", "y", "strength", "radius"]),
        Some(name @ "point") => (name, &["x", "y", "z", "strength", "radius"]),
        _ => return Err(refused(format!("{at}.type must be wind, noise, vortex or point, got {kind}"))),
    };
    if let Some(key) = spec.keys().find(|key| *key != "type" && !own.contains(&key.as_str())) {
        return Err(refused(format!("{at}.{key} is not a field of a {name} field")));
    }
    let number = |key: &str| {
        let value = spec.get(key).ok_or_else(|| refused(format!("{at}.{key} is missing")))?;
        value.as_f64().ok_or_else(|| refused(format!("{at}.{key} must be a number, got {value}")))
    };
    let or_zero = |key: &str| if spec.contains_key(key) { number(key) } else { Ok(0.0) };
    let radius = || match number("radius")? {
        radius if radius > 0.0 => Ok(radius),
        _ => Err(refused(format!("{at}.radius must be above 0, got {}", spec["radius"]))),
    };
    Ok(match name {
        "wind" => FieldSpec::Wind { x: number("x")?, y: number("y")?, z: or_zero("z")? },
        "noise" => FieldSpec::Noise {
            scale: number("scale")?,
            strength: number("strength")?,
            speed: or_zero("speed")?,
            seed: seed(at, spec)?,
        },
        "vortex" => {
            FieldSpec::Vortex { x: number("x")?, y: number("y")?, strength: number("strength")?, radius: radius()? }
        }
        _ => FieldSpec::Point {
            x: number("x")?,
            y: number("y")?,
            z: or_zero("z")?,
            strength: number("strength")?,
            radius: radius()?,
        },
    })
}

fn seed(at: &str, spec: &Map<String, Value>) -> Result<Seed, Error> {
    let Some(value) = spec.get("seed") else { return Ok(Seed::default()) };
    let number = value.as_u64().and_then(|seed| u32::try_from(seed).ok()).map(Seed::from);
    number.or_else(|| value.as_str().map(Seed::from)).ok_or_else(|| {
        refused(format!("{at}.seed must be a string or a whole number from 0 to {}, got {value}", u32::MAX))
    })
}
