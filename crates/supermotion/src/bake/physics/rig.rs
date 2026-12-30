use std::{collections::BTreeSet, ops::Range};

use glam::{Mat3, Mat4, Quat, Vec2, Vec3};
use rapier3d::{
    dynamics::{
        GenericJoint, ImpulseJointHandle, JointAxesMask, JointAxis, RigidBodyActivation, RigidBodyHandle, RigidBodyType,
    },
    geometry::{ColliderBuilder, SolverFlags},
    math::{Pose, Rotation, Vector},
    parry::query,
    pipeline::{ActiveHooks, PairFilterContext, PhysicsHooks, PhysicsWorld},
};
use serde_json::{Value, json};

use super::{Group, above_zero, frame, group, models::Models, number, refused, space::Space, stand_in::whole_mass};
use crate::{
    Error,
    bake::{
        bones::{self, Limb},
        puppet::{self, Fields, Moment, Puppet, known, listed},
    },
};

const FIELDS: [&str; 10] =
    ["rig", "bones", "thickness", "release", "rise", "density", "friction", "restitution", "drag", "ccd"];
const PASSED_ON: [&str; 5] = ["density", "friction", "restitution", "drag", "ccd"];
const ANGULAR_DAMPING: f32 = 1.0;
const LYING: f32 = 0.3;
const LOOSENED: f32 = 1.2;
const SETTLES_AFTER: f32 = 0.5;
const SETTLES_FOR: f32 = 1.5;
const STIFFNESS: f32 = 0.5;
const SLEEPS_AFTER: f32 = 0.1;
const SLACK: f32 = 2.0;
const RISE_FRAMES: f32 = 15.0;

pub(super) struct Rig {
    name: String,
    first: usize,
    bones: Vec<Bone>,
    nodes: Vec<usize>,
    node_names: Vec<String>,
    puppet: Puppet,
    release: Option<Release>,
    rise: Option<Rise>,
}

struct Bone {
    name: String,
    node: usize,
    parent: Option<usize>,
    offset: Pose,
    frames: [Rotation; 2],
    limits: [[f32; 2]; 3],
}

enum Release {
    Frame(u32),
    Hit { by: String, bodies: Vec<usize>, min_strength: f32 },
}

struct Rise {
    after: f64,
    frames: f64,
}

pub(super) struct Fall {
    step: u64,
    held: Vec<Mat4>,
    joints: Vec<ImpulseJointHandle>,
    risen: Option<(u64, Vec<Mat4>)>,
    quiet: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Clock {
    pub(super) rate: f64,
    pub(super) fps: f64,
}

impl Clock {
    fn at(self, step: u64) -> Moment {
        Moment::new(step as f64 * self.fps / self.rate, self.fps)
    }

    fn steps(self, frames: f64) -> u64 {
        (frames * self.rate / self.fps).floor() as u64
    }
}

struct Strike {
    bone: usize,
    by: RigidBodyHandle,
    strength: f32,
    push: Vector,
    spare: Vector,
    point: Vector,
}

struct Apart {
    rigs: Vec<Range<usize>>,
    free: BTreeSet<[usize; 2]>,
}

pub(super) struct Cast<'a> {
    rigs: &'a [Rig],
    pub(super) falls: Vec<Option<Fall>>,
    apart: Apart,
    clock: Clock,
}

fn rigid(matrix: &Mat4) -> Pose {
    let (_, rotation, translation) = matrix.to_scale_rotation_translation();
    Pose::from_parts(translation, rotation.normalize())
}

fn basis(along: Vec3, toward: Vec3) -> Quat {
    let bend = along.cross(toward).try_normalize().unwrap_or_else(|| along.any_orthonormal_vector());
    Quat::from_mat3(&Mat3::from_cols(along, bend.cross(along), bend))
}

fn limits(limb: Limb) -> [[f32; 2]; 3] {
    match limb {
        Limb::Hips | Limb::Spine => [[-15.0, 15.0], [-20.0, 20.0], [-20.0, 20.0]],
        Limb::Head => [[-50.0, 50.0], [-35.0, 35.0], [-35.0, 35.0]],
        Limb::UpperArm => [[-60.0, 60.0], [-95.0, 95.0], [-45.0, 110.0]],
        Limb::LowerArm => [[-70.0, 70.0], [-5.0, 5.0], [0.0, 145.0]],
        Limb::Hand => [[-20.0, 20.0], [-60.0, 60.0], [-60.0, 60.0]],
        Limb::UpperLeg => [[-40.0, 40.0], [-45.0, 45.0], [-30.0, 120.0]],
        Limb::LowerLeg => [[-5.0, 5.0], [-5.0, 5.0], [0.0, 150.0]],
        Limb::Foot => [[-20.0, 20.0], [-35.0, 35.0], [-35.0, 35.0]],
        Limb::Other => [[-45.0, 45.0]; 3],
    }
}

fn release(at: &str, value: &Value) -> Result<Release, String> {
    if let Some(due) = frame(value) {
        return Ok(Release::Frame(due));
    }
    if !value.is_object() {
        return Err(format!("{at} must be a whole frame from 0 or {{ hit, minStrength }}, got {value}"));
    }
    let fields = known(at, value, &["hit", "minStrength"])?;
    let by = fields.get("hit").and_then(Value::as_str).ok_or_else(|| format!("{at}.hit must be a body name"))?;
    let min_strength = puppet::number_or(at, &fields, "minStrength", 2.0)?;
    if min_strength < 0.0 {
        return Err(format!("{at}.minStrength must be 0 or more, got {min_strength}"));
    }
    Ok(Release::Hit { by: by.to_owned(), bodies: Vec::new(), min_strength })
}

fn rise(at: &str, value: &Value) -> Result<Rise, String> {
    let fields = known(at, value, &["after", "frames"])?;
    let above = |field: &str, default: Option<f32>| {
        let amount = fields.get(field).map_or(default, number).filter(|amount| *amount > 0.0);
        amount.map(f64::from).ok_or_else(|| format!("{at}.{field} must be a number of frames above 0"))
    };
    Ok(Rise { after: above("after", None)?, frames: above("frames", Some(RISE_FRAMES))? })
}

pub(super) fn rig(
    name: &str,
    value: &Value,
    first: usize,
    space: Space,
    models: &Models,
) -> Result<(Rig, Vec<Group>), Error> {
    let at = format!("bodies.{name}");
    let failed = |why: String| refused(format!("{at}: {why}"));
    let fields = known(&at, value, &[&FIELDS[..], &puppet::FIELDS[..]].concat()).map_err(refused)?;
    if space.plane.is_some() {
        return Err(refused(format!("{at} is a rig, which needs a 3D scene; leave out plane")));
    }
    let source = fields.get("rig").and_then(Value::as_str);
    let source = source.ok_or_else(|| refused(format!("{at}.rig must be a model file")))?;
    let puppet = Puppet::read(models.rig(source).map_err(failed)?, &fields).map_err(failed)?;
    let text = |at: &str, value: &Value| {
        value.as_str().map(str::to_owned).ok_or_else(|| format!("{at} must be a node name, got {value}"))
    };
    let named = fields.get("bones").map(|value| listed("bones", value, text)).transpose().map_err(failed)?;
    let thickness = match fields.get("thickness") {
        Some(value) => above_zero(&format!("{at}.thickness"), Some(value))?,
        None => 1.0,
    };
    let release = fields.get("release").map(|value| release("release", value)).transpose().map_err(failed)?;
    let rise = fields.get("rise").map(|value| rise("rise", value)).transpose().map_err(failed)?;
    if rise.is_some() && release.is_none() {
        return Err(failed("rise needs release".to_owned()));
    }
    let placement = puppet.placement(Moment::START);
    let world: Vec<Mat4> = puppet.rest().map_err(failed)?.world.iter().map(|world| placement * *world).collect();
    let fitted = bones::fit(&puppet.asset, &world, named.as_deref()).map_err(failed)?;
    if fitted.bones.iter().skip(1).any(|bone| bone.parent.is_none()) {
        return Err(failed("its bones hang from more than one root; list them in bones".to_owned()));
    }
    let bodies: Vec<Rotation> = fitted
        .bones
        .iter()
        .map(|bone| Rotation::from_rotation_arc(Vec3::Y, (bone.to - bone.from).normalize()))
        .collect();
    let mut bones = Vec::with_capacity(bodies.len());
    for (index, bone) in fitted.bones.iter().enumerate() {
        let along = (bone.to - bone.from).normalize();
        let axes = basis(along, if bone.limb == Limb::LowerLeg { -fitted.front } else { fitted.front });
        let body = Pose::from_parts((bone.from + bone.to) / 2.0, bodies[index]);
        let on = bodies[bone.parent.unwrap_or(index)];
        let node_name = puppet.unique_name(bone.node).map_err(failed)?;
        bones.push(Bone {
            name: format!("{name}.{}", puppet::short(node_name)),
            node: bone.node,
            parent: bone.parent,
            offset: rigid(&world[bone.node]).inverse() * body,
            frames: [on.inverse() * axes, bodies[index].inverse() * axes],
            limits: limits(bone.limb).map(|range| range.map(f32::to_radians)),
        });
    }
    let (nodes, node_names) = moved(&puppet, &bones).map_err(failed)?;
    let rig = Rig { name: name.to_owned(), first, bones, nodes, node_names, puppet, release, rise };
    let start = rig.stand(&rig.clip(Moment::START).map_err(failed)?, Moment::START);
    let mut groups = Vec::with_capacity(start.len());
    for ((bone, shape), pose) in rig.bones.iter().zip(&fitted.bones).zip(start) {
        let mut group = group(&bone.name, &capsule(shape, thickness, &fields), space, models)?;
        group.path = None;
        for body in &mut group.bodies {
            body.pose = pose;
        }
        groups.push(group);
    }
    Ok((rig, groups))
}

fn capsule(bone: &bones::Bone, thickness: f32, fields: &Fields) -> Value {
    let mut body = json!({
        "shape": "capsule",
        "height": bone.from.distance(bone.to),
        "radius": bone.radius * thickness,
        "type": "kinematic",
        "path": [{ "frame": 0, "position": [0, 0, 0] }],
    });
    for field in PASSED_ON {
        if let Some(value) = fields.get(field) {
            body[field] = value.clone();
        }
    }
    body
}

fn moved(puppet: &Puppet, bones: &[Bone]) -> Result<(Vec<usize>, Vec<String>), String> {
    let asset = &puppet.asset;
    let root = bones[0].node;
    let mut needed = BTreeSet::from([root]);
    for bone in bones {
        let up = std::iter::successors(Some(bone.node), |&node| asset.node_parent(node));
        needed.extend(up.take_while(|node| *node != root));
    }
    let mut inside = BTreeSet::from([root]);
    let (mut nodes, mut names) = (Vec::new(), Vec::new());
    for &node in asset.node_order() {
        if node != root && !asset.node_parent(node).is_some_and(|parent| inside.contains(&parent)) {
            continue;
        }
        inside.insert(node);
        match puppet.unique_name(node) {
            Ok(name) => {
                nodes.push(node);
                names.push(name.to_owned());
            }
            Err(why) if needed.contains(&node) => return Err(why),
            Err(_) => {}
        }
    }
    Ok((nodes, names))
}

pub(super) fn find_hitters(rigs: &mut [Rig], groups: &[Group]) -> Result<(), Error> {
    for rig in rigs {
        let own = rig.bodies();
        let Some(Release::Hit { by, bodies, .. }) = &mut rig.release else { continue };
        let of_rig = format!("{by}.");
        let mut index = 0;
        for group in groups {
            for name in group.names() {
                if group.name == *by || name == *by || group.name.starts_with(&of_rig) {
                    bodies.push(index);
                }
                index += 1;
            }
        }
        if bodies.is_empty() {
            return Err(refused(format!("bodies.{}: release.hit names \"{by}\", which does not exist", rig.name)));
        }
        if bodies.iter().any(|body| own.contains(body)) {
            return Err(refused(format!("bodies.{}: release.hit names the rig itself", rig.name)));
        }
    }
    Ok(())
}

fn mix(from: &Mat4, to: &Mat4, t: f32) -> Mat4 {
    let (a, b) = (from.to_scale_rotation_translation(), to.to_scale_rotation_translation());
    Mat4::from_scale_rotation_translation(a.0.lerp(b.0, t), a.1.slerp(b.1, t).normalize(), a.2.lerp(b.2, t))
}

fn spin(from: Rotation, to: Rotation) -> Vector {
    let turn = to * from.inverse();
    let turn = if turn.w < 0.0 { -turn } else { turn };
    turn.normalize().to_scaled_axis()
}

impl Rig {
    pub(super) fn bodies(&self) -> Range<usize> {
        self.first..self.first + self.bones.len()
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn bone_names(&self) -> Vec<String> {
        self.bones.iter().map(|bone| bone.name.clone()).collect()
    }

    pub(super) fn node_names(&self) -> &[String] {
        &self.node_names
    }

    fn clip(&self, at: Moment) -> Result<Vec<Mat4>, String> {
        self.puppet.poses(at).map(|poses| poses.local)
    }

    fn stand(&self, local: &[Mat4], at: Moment) -> Vec<Pose> {
        let world = self.puppet.asset.node_worlds(local);
        let placement = self.puppet.placement(at);
        self.bones.iter().map(|bone| rigid(&(placement * world[bone.node])) * bone.offset).collect()
    }

    fn fallen(&self, held: &[Mat4], bodies: &[Pose], at: Moment) -> Result<Vec<Mat4>, String> {
        let mut local = self.clip(at)?;
        for &node in &self.nodes {
            local[node] = held[node];
        }
        let asset = &self.puppet.asset;
        let placement = self.puppet.placement(at);
        let mut world = vec![Mat4::IDENTITY; local.len()];
        for &node in asset.node_order() {
            let parent = asset.node_parent(node).map_or(placement, |parent| world[parent]);
            if let Some(index) = self.bones.iter().position(|bone| bone.node == node) {
                let bone = &self.bones[index];
                let wanted = bodies[index] * bone.offset.inverse();
                let (scale, _, own) = local[node].to_scale_rotation_translation();
                let turn = (rigid(&parent).rotation.inverse() * wanted.rotation).normalize();
                let place = if index == 0 { parent.inverse().transform_point3(wanted.translation) } else { own };
                local[node] = Mat4::from_scale_rotation_translation(scale, turn, place);
            }
            world[node] = parent * local[node];
        }
        Ok(local)
    }

    fn rising(&self, from: &[Mat4], frames: f64, at: Moment) -> Result<Vec<Mat4>, String> {
        let mut local = self.clip(at)?;
        let t = self.rise.as_ref().map_or(1.0, |rise| (frames / rise.frames).clamp(0.0, 1.0)) as f32;
        if t < 1.0 {
            for &node in &self.nodes {
                local[node] = mix(&from[node], &local[node], t * t * (3.0 - 2.0 * t));
            }
        }
        Ok(local)
    }

    pub(super) fn records(
        &self,
        fall: Option<&Fall>,
        frame: u32,
        clock: Clock,
        bodies: &[[f32; 7]],
    ) -> Result<Vec<[f32; 7]>, Error> {
        let at = Moment::new(f64::from(frame), clock.fps);
        let step = f64::from(frame) * clock.rate / clock.fps;
        let local = match fall {
            Some(Fall { risen: Some((since, from)), .. }) if step >= *since as f64 => {
                self.rising(from, (step - *since as f64) * clock.fps / clock.rate, at)
            }
            Some(fall) if step > fall.step as f64 => {
                let pose = |[x, y, z, i, j, k, w]: &[f32; 7]| {
                    Pose::from_parts(Vector::new(*x, *y, *z), Rotation::from_xyzw(*i, *j, *k, *w))
                };
                self.fallen(&fall.held, &bodies.iter().map(pose).collect::<Vec<_>>(), at)
            }
            _ => self.clip(at),
        };
        let local = local.map_err(refused)?;
        Ok(self.nodes.iter().map(|&node| puppet::record(&local[node])).collect())
    }

    fn joint(&self, index: usize, parent: usize, poses: &[Pose]) -> GenericJoint {
        let bone = &self.bones[index];
        let (on, own) = (poses[parent], poses[index]);
        let anchor = (own * bone.offset.inverse()).translation;
        let [one, two] = bone.frames;
        let bent = (on.rotation * one).inverse() * (own.rotation * two);
        let bent = if bent.w < 0.0 { -bent } else { bent };
        let mut joint = GenericJoint::new(JointAxesMask::LOCKED_SPHERICAL_AXES);
        joint
            .set_local_frame1(Pose::from_parts(on.inverse_transform_point(anchor), one))
            .set_local_frame2(Pose::from_parts(own.inverse_transform_point(anchor), two));
        joint.set_contacts_enabled(false);
        let axes = [(JointAxis::AngX, bent.x), (JointAxis::AngY, bent.y), (JointAxis::AngZ, bent.z)];
        let slack = SLACK.to_radians();
        for ((axis, part), [min, max]) in axes.into_iter().zip(bone.limits) {
            // why: rapier measures each limited angle this way, and a pose outside its limits would be thrown.
            let angle = 2.0 * Vec2::new(bent.w, part).to_angle();
            joint.set_limits(axis, [min.min(angle - slack), max.max(angle + slack)]);
        }
        joint
    }

    fn strikes(&self, world: &PhysicsWorld, handles: &[Option<RigidBodyHandle>]) -> Vec<Strike> {
        let Some(Release::Hit { bodies, min_strength, .. }) = &self.release else { return Vec::new() };
        let mut strikes = Vec::new();
        for (bone, own) in handles[self.bodies()].iter().enumerate() {
            for by in bodies {
                let (Some(own), Some(by)) = (*own, handles[*by]) else { continue };
                let Some(found) = touch(world, bone, own, by) else { continue };
                if found.strength > 0.0 {
                    strikes.push(found);
                }
            }
        }
        if !strikes.iter().any(|strike| strike.strength >= *min_strength) {
            strikes.clear();
        }
        strikes
    }
}

fn settle(quiet: &mut f32, world: &mut PhysicsWorld, own: &[Option<RigidBodyHandle>]) {
    let limbs = || own.iter().flatten().copied();
    if limbs().any(|limb| world.bodies[limb].is_sleeping()) {
        return;
    }
    let (mut mass, mut middle, mut push) = (0.0, Vector::ZERO, Vector::ZERO);
    for body in limbs().map(|limb| &world.bodies[limb]) {
        mass += body.mass();
        middle += body.center_of_mass() * body.mass();
        push += body.linvel() * body.mass();
    }
    if mass <= 1e-12 {
        return;
    }
    let (middle, drift) = (middle / mass, push / mass);
    // why: a kick from its own joints must not loosen a body that has settled; a blow or a fall does.
    let still = if *quiet > SETTLES_AFTER { LOOSENED } else { LYING };
    *quiet = if drift.length() < still { *quiet + world.integration_parameters.dt } else { 0.0 };
    let share = ((*quiet - SETTLES_AFTER) / SETTLES_FOR).clamp(0.0, 1.0);
    // why: the last small kicks come too often for rapier to see a calm half second, so a settled body needs less to sleep.
    let (speed, seconds) = if share == 1.0 {
        (LYING, SLEEPS_AFTER)
    } else {
        (RigidBodyActivation::default_normalized_linear_threshold(), RigidBodyActivation::default_time_until_sleep())
    };
    for limb in limbs() {
        let sleep = world.bodies[limb].activation_mut();
        (sleep.normalized_linear_threshold, sleep.time_until_sleep) = (speed, seconds);
    }
    if share == 0.0 {
        return;
    }
    let (mut spin, mut inertia) = (Vector::ZERO, Mat3::ZERO);
    for body in limbs().map(|limb| &world.bodies[limb]) {
        let arm = body.center_of_mass() - middle;
        let own = body.mass_properties().local_mprops.principal_inertia().max_element();
        spin += arm.cross(body.linvel()) * body.mass() + body.angvel() * own;
        let across = Mat3::from_cols(arm * arm.x, arm * arm.y, arm * arm.z);
        inertia += Mat3::IDENTITY * (arm.length_squared() * body.mass() + own) - across * body.mass();
    }
    let turn = if inertia.determinant().abs() > 1e-12 { inertia.inverse() * spin } else { Vector::ZERO };
    let hold = STIFFNESS * share * share;
    for limb in limbs() {
        let body = &mut world.bodies[limb];
        let whole = drift + turn.cross(body.center_of_mass() - middle);
        let (moves, turns) = (body.linvel(), body.angvel());
        body.set_linvel(moves + (whole - moves) * hold, false);
        body.set_angvel(turns + (turn - turns) * hold, false);
    }
}

fn touch(world: &PhysicsWorld, bone: usize, own: RigidBodyHandle, by: RigidBodyHandle) -> Option<Strike> {
    let (body, hitter) = (&world.bodies[own], &world.bodies[by]);
    let (one, two) = (*body.colliders().first()?, *hitter.colliders().first()?);
    if hitter.is_dynamic() {
        let pair = world.contact_pair(one, two)?;
        let push = if pair.collider1 == one { -pair.total_impulse() } else { pair.total_impulse() };
        let (_, contact) = pair.find_deepest_contact()?;
        let point = world.colliders[pair.collider1].position().transform_point(contact.local_p1);
        let strength = push.length() / whole_mass(hitter);
        let given = push.clamp_length_max(body.mass() * strength);
        return Some(Strike { bone, by, strength, push: given, spare: push - given, point });
    }
    let (one, two) = (&world.colliders[one], &world.colliders[two]);
    let contact = query::contact(one.position(), one.shape(), two.position(), two.shape(), 0.0).ok()??;
    let toward = -contact.normal1;
    let closing = hitter.velocity_at_point(contact.point2) - body.velocity_at_point(contact.point1);
    let strength = closing.dot(toward);
    let push = toward * (body.mass() * strength);
    Some(Strike { bone, by, strength, push, spare: Vector::ZERO, point: contact.point1 })
}

impl PhysicsHooks for Apart {
    fn filter_contact_pair(&self, context: &PairFilterContext) -> Option<SolverFlags> {
        let [a, b] = [context.collider1, context.collider2]
            .map(|collider| (context.colliders[collider].user_data as usize).checked_sub(1));
        let (Some(a), Some(b)) = (a, b) else { return Some(SolverFlags::default()) };
        let same = self.rigs.iter().any(|rig| rig.contains(&a) && rig.contains(&b));
        (!same || self.free.contains(&[a.min(b), a.max(b)])).then(SolverFlags::default)
    }
}

impl<'a> Cast<'a> {
    pub(super) fn new(rigs: &'a [Rig], clock: Clock) -> Self {
        let apart = Apart { rigs: rigs.iter().map(Rig::bodies).collect(), free: BTreeSet::new() };
        Self { rigs, falls: rigs.iter().map(|_| None).collect(), apart, clock }
    }

    pub(super) fn hooks(&self) -> &dyn PhysicsHooks {
        &self.apart
    }

    pub(super) fn filtered(&self, index: usize, collider: ColliderBuilder) -> ColliderBuilder {
        if self.apart.rigs.iter().any(|rig| rig.contains(&index)) {
            collider.active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS)
        } else {
            collider
        }
    }

    pub(super) fn before_step(
        &mut self,
        world: &mut PhysicsWorld,
        handles: &[Option<RigidBodyHandle>],
        step: u64,
    ) -> Result<(), Error> {
        let rigs = self.rigs;
        for (index, rig) in rigs.iter().enumerate() {
            if self.falls[index].is_none()
                && let Some(Release::Frame(due)) = rig.release
                && step >= self.clock.steps(f64::from(due))
            {
                self.fall(index, world, handles, step)?;
            }
            let clock = self.clock;
            let own: Vec<RigidBodyHandle> = handles[rig.bodies()].iter().flatten().copied().collect();
            if let (Some(fall), Some(rise)) = (&mut self.falls[index], &rig.rise)
                && fall.risen.is_none()
                && step >= fall.step + clock.steps(rise.after).max(1)
            {
                let lying: Vec<Pose> = own.iter().map(|&handle| *world.bodies[handle].position()).collect();
                let from = rig.fallen(&fall.held, &lying, clock.at(step)).map_err(refused)?;
                fall.risen = Some((step, from));
                for joint in fall.joints.drain(..) {
                    world.remove_impulse_joint(joint);
                }
                for &handle in &own {
                    world.bodies[handle].set_body_type(RigidBodyType::KinematicPositionBased, true);
                }
            }
            let next = clock.at(step + 1);
            let local = match &self.falls[index] {
                None => rig.clip(next),
                Some(Fall { risen: Some((since, from)), .. }) => {
                    rig.rising(from, (step + 1 - since) as f64 * clock.fps / clock.rate, next)
                }
                Some(_) => continue,
            };
            for (&handle, pose) in own.iter().zip(rig.stand(&local.map_err(refused)?, next)) {
                world.bodies[handle].set_next_kinematic_position(pose);
            }
        }
        Ok(())
    }

    pub(super) fn after_step(
        &mut self,
        world: &mut PhysicsWorld,
        handles: &[Option<RigidBodyHandle>],
        step: u64,
    ) -> Result<(), Error> {
        let rigs = self.rigs;
        for (index, rig) in rigs.iter().enumerate() {
            if let Some(fall) = &mut self.falls[index] {
                if fall.risen.is_none() {
                    settle(&mut fall.quiet, world, &handles[rig.bodies()]);
                }
                continue;
            }
            let strikes = rig.strikes(world, handles);
            if strikes.is_empty() {
                continue;
            }
            self.fall(index, world, handles, step + 1)?;
            for strike in strikes {
                if let Some(struck) = handles[rig.first + strike.bone] {
                    world.bodies[struck].apply_impulse_at_point(strike.push, strike.point, true);
                }
                world.bodies[strike.by].apply_impulse(strike.spare, true);
            }
        }
        Ok(())
    }

    fn fall(
        &mut self,
        index: usize,
        world: &mut PhysicsWorld,
        handles: &[Option<RigidBodyHandle>],
        step: u64,
    ) -> Result<(), Error> {
        let rig = &self.rigs[index];
        let clock = self.clock;
        let stand = |step: u64| {
            let at = clock.at(step);
            rig.clip(at).map(|local| rig.stand(&local, at)).map_err(refused)
        };
        let held = rig.clip(clock.at(step)).map_err(refused)?;
        let poses = stand(step)?;
        let earlier = step.saturating_sub(1);
        let (from, to) = (stand(earlier)?, stand(earlier + 1)?);
        let dt = world.integration_parameters.dt;
        let own: Vec<RigidBodyHandle> = handles[rig.bodies()].iter().flatten().copied().collect();
        for ((&handle, from), to) in own.iter().zip(&from).zip(&to) {
            let body = &mut world.bodies[handle];
            body.set_body_type(RigidBodyType::Dynamic, true);
            body.set_linvel((to.translation - from.translation) / dt, true);
            body.set_angvel(spin(from.rotation, to.rotation) / dt, true);
            body.set_angular_damping(ANGULAR_DAMPING);
        }
        let mut joints = Vec::new();
        for (child, bone) in rig.bones.iter().enumerate() {
            if let Some(parent) = bone.parent {
                joints.push(world.insert_impulse_joint(own[parent], own[child], rig.joint(child, parent, &poses)));
            }
        }
        let shape = |bone: usize| world.colliders[world.bodies[own[bone]].colliders()[0]].shape();
        for (b, lower) in poses.iter().enumerate() {
            for (a, upper) in poses.iter().enumerate().take(b) {
                let overlap = query::intersection_test(upper, shape(a), lower, shape(b));
                // why: rapier throws apart two bodies that overlap when they first collide.
                if rig.bones[b].parent != Some(a) && !overlap.map_or(true, |hit| hit.intersecting) {
                    self.apart.free.insert([rig.first + a, rig.first + b]);
                }
            }
        }
        self.falls[index] = Some(Fall { step, held, joints, risen: None, quiet: 0.0 });
        Ok(())
    }
}
