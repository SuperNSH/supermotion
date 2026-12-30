use rapier3d::{
    dynamics::{
        JointAxesMask, Multibody, MultibodyJointHandle, RigidBody, RigidBodyHandle, RigidBodySet, RigidBodyType,
    },
    math::{DVector, Jacobian, Vector},
    na::SVector,
    pipeline::PhysicsWorld,
};
use serde_json::Value;

use super::{Group, Joint, path::Path, refused, space::Space};
use crate::Error;

const ITERATIONS: usize = 32;
const DAMPING: f32 = 0.05;
const REACHED: f32 = 1e-5;
const STRIDE: f32 = 0.2;
const ARMATURE: f32 = 1e-4;

pub(super) struct Goal {
    pub(super) path: Path,
    anchor: Vector,
}

pub(super) fn goal(at: &str, value: Option<&Value>, space: Space) -> Result<Option<Goal>, Error> {
    let Some(value) = value else { return Ok(None) };
    let at = format!("{at}.goal");
    let fields = value
        .as_object()
        .filter(|fields| fields.keys().all(|field| field == "path" || field == "anchor"))
        .ok_or_else(|| refused(format!("{at} must be {{ path, anchor }}, got {value}")))?;
    let path = Path::new(&format!("{at}.path"), fields.get("path"), space)?;
    let keys = fields.get("path").and_then(Value::as_array).into_iter().flatten();
    if keys.into_iter().any(|key| key.get("rotation").is_some()) {
        return Err(refused(format!("{at}.path places a point, so its keys take no rotation")));
    }
    let anchor = match fields.get("anchor") {
        None => Vector::ZERO,
        Some(value) => space
            .point(value)
            .ok_or_else(|| refused(format!("{at}.anchor must be {}, got {value}", space.shape_of_a_point())))?,
    };
    Ok(Some(Goal { path, anchor }))
}

pub(super) fn check(groups: &[Group], joints: &[Joint]) -> Result<(), Error> {
    let bodies: Vec<_> = groups
        .iter()
        .flat_map(|group| group.bodies.iter().enumerate().map(move |(item, body)| (group, item, body)))
        .collect();
    let name = |index: usize| {
        let (group, item, _) = bodies[index];
        if group.bodies.len() > 1 { format!("{}[{item}]", group.name) } else { group.name.clone() }
    };
    let mut parents = vec![None; bodies.len()];
    for (at, joint) in joints.iter().enumerate().filter(|(_, joint)| joint.multibody) {
        let (child, _, body) = bodies[joint.b];
        if child.kind != RigidBodyType::Dynamic || body.velocity != Vector::ZERO || body.spin != Vector::ZERO {
            return Err(refused(format!(
                "joint {at}: with multibody, b must be a dynamic body without velocity or spin"
            )));
        }
        if bodies[joint.a].0.kind == RigidBodyType::KinematicPositionBased {
            return Err(refused(format!(
                "joint {at}: with multibody, a cannot be kinematic; tie a moving body to the chain without it"
            )));
        }
        if [joint.a, joint.b].iter().any(|&end| bodies[end].2.release > bodies[end].2.start) {
            return Err(refused(format!("joint {at}: a multibody joint takes no body with a release")));
        }
        if parents[joint.b].is_some() {
            return Err(refused(format!("joint {at}: {} already hangs from another multibody joint", name(joint.b))));
        }
        let mut above = Some(joint.a);
        while let Some(index) = above {
            if index == joint.b {
                return Err(refused(format!("joint {at} closes a loop; leave multibody off it")));
            }
            above = parents[index];
        }
        parents[joint.b] = Some(joint.a);
    }
    for (index, (group, _, _)) in bodies.iter().enumerate() {
        if group.goal.is_none() {
            continue;
        }
        if group.bodies.len() > 1 {
            return Err(refused(format!("bodies.{}.goal is for a group of one body", group.name)));
        }
        if parents[index].is_none() {
            return Err(refused(format!(
                "bodies.{0}.goal needs a joint with multibody: true whose b is {0}",
                group.name
            )));
        }
    }
    Ok(())
}

struct Load {
    mass: f32,
    centre: Vector,
    inertia: f32,
}

impl Load {
    fn of(body: &RigidBody) -> Self {
        let inertia = body.mass_properties().local_mprops.principal_inertia().max_element();
        Self { mass: body.mass(), centre: body.center_of_mass(), inertia }
    }

    fn about(&self, point: Vector) -> f32 {
        self.inertia + self.mass * (self.centre - point).length_squared()
    }

    fn with(&self, other: &Self) -> Self {
        let mass = self.mass + other.mass;
        let centre = (self.centre * self.mass + other.centre * other.mass) / mass;
        Self { mass, centre, inertia: self.about(centre) + other.about(centre) }
    }
}

fn loosen(multibody: &mut Multibody, bodies: &RigidBodySet) {
    // why: rapier damps every turning multibody joint by 0.1 N m s, which all but locks a light limb.
    multibody.damping_mut().fill(0.0);
    let mut armature = DVector::zeros(multibody.ndofs());
    let mut loads: Vec<Load> = multibody.links().map(|link| Load::of(&bodies[link.rigid_body_handle()])).collect();
    for id in (1..loads.len()).rev() {
        let Some((link, parent)) = multibody.link(id).and_then(|link| Some((link, link.parent_id()?))) else {
            continue;
        };
        let joint = &link.joint().data;
        let pivot = bodies[link.rigid_body_handle()].position().transform_point(joint.local_frame2.translation);
        let turning = JointAxesMask::ANG_AXES.difference(joint.locked_axes).bits().count_ones() as usize;
        let end = link.assembly_id() + link.joint().ndofs();
        // why: undamped, a light link under a heavy load is past what f32 can solve; this trace of inertia holds it.
        armature.rows_mut(end - turning, turning).fill(ARMATURE * loads[id].about(pivot));
        loads[parent] = loads[parent].with(&loads[id]);
    }
    multibody.armature_mut().copy_from(&armature);
}

pub(super) fn launch(world: &mut PhysicsWorld, joint: MultibodyJointHandle) {
    let Some((multibody, _)) = world.multibody_joints.get_mut(joint) else { return };
    multibody.forward_kinematics(&world.bodies, true);
    loosen(multibody, &world.bodies);
    let Some(root) = multibody.link(0).map(|link| &world.bodies[link.rigid_body_handle()]) else { return };
    if root.is_dynamic() {
        let (linear, angular) = (root.linvel(), root.angvel());
        let mut velocity = multibody.generalized_velocity_mut();
        for axis in 0..3 {
            velocity[axis] = linear[axis];
            velocity[axis + 3] = angular[axis];
        }
    }
}

pub(super) struct Reach {
    pub(super) joint: MultibodyJointHandle,
    pub(super) body: RigidBodyHandle,
    pub(super) target: Vector,
}

pub(super) struct ArmScratch {
    roots: Vec<RigidBodyHandle>,
    displacements: Vec<DVector>,
    moved: Vec<bool>,
    jacobian: Jacobian<f32>,
    turned: Jacobian<f32>,
    tried: DVector,
}

impl Default for ArmScratch {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            displacements: Vec::new(),
            moved: Vec::new(),
            jacobian: Jacobian::zeros(0),
            turned: Jacobian::zeros(0),
            tried: DVector::zeros(0),
        }
    }
}

struct SolveScratch<'a> {
    moved: &'a mut Vec<bool>,
    jacobian: &'a mut Jacobian<f32>,
    turned: &'a mut Jacobian<f32>,
    tried: &'a mut DVector,
}

pub(super) fn reach(world: &mut PhysicsWorld, reaches: &[(Reach, &Goal)], step: f32, scratch: &mut ArmScratch) {
    scratch.roots.clear();
    for (reach, goal) in reaches {
        world.bodies[reach.body].wake_up(true);
        let Some((multibody, link)) = world.multibody_joints.get_mut(reach.joint) else { continue };
        multibody.forward_kinematics(&world.bodies, true);
        let Some(root) = multibody.link(0).map(|link| link.rigid_body_handle()) else { continue };
        let fixed = if world.bodies[root].is_dynamic() { 6 } else { 0 };
        let ndofs = multibody.ndofs();
        let found = scratch.roots.iter().position(|&of| of == root).unwrap_or_else(|| {
            let index = scratch.roots.len();
            scratch.roots.push(root);
            if index < scratch.displacements.len() {
                if scratch.displacements[index].as_slice().len() != ndofs {
                    scratch.displacements[index] = DVector::zeros(ndofs);
                } else {
                    scratch.displacements[index].fill(0.0);
                }
            } else {
                scratch.displacements.push(DVector::zeros(ndofs));
            }
            index
        });
        let displacement = &mut scratch.displacements[found];
        let mut solve_scratch = SolveScratch {
            moved: &mut scratch.moved,
            jacobian: &mut scratch.jacobian,
            turned: &mut scratch.turned,
            tried: &mut scratch.tried,
        };
        solve(multibody, &world.bodies, link, reach, goal.anchor, fixed, displacement, &mut solve_scratch);
        let mut velocity = multibody.generalized_velocity_mut();
        for dof in (0..scratch.moved.len()).filter(|&dof| scratch.moved[dof]) {
            velocity[dof] = displacement[dof] / step;
        }
    }
}

fn solve(
    multibody: &Multibody,
    bodies: &RigidBodySet,
    link: usize,
    reach: &Reach,
    anchor: Vector,
    fixed: usize,
    displacement: &mut DVector,
    scratch: &mut SolveScratch<'_>,
) {
    let branch = multibody.kinematic_branch(link);
    let centre = bodies[reach.body].mass_properties().local_mprops.local_com;
    let ndofs = multibody.ndofs();
    scratch.moved.clear();
    scratch.moved.resize(ndofs, false);
    if scratch.tried.as_slice().len() != displacement.as_slice().len() {
        *scratch.tried = displacement.clone();
    } else {
        scratch.tried.copy_from(displacement);
    }
    let moved = &mut *scratch.moved;
    let mut aim = |displacement: &DVector, jacobian: &mut Jacobian<f32>| {
        jacobian.fill(0.0);
        let pose =
            multibody.forward_kinematics_single_branch(bodies, &branch, Some(displacement.as_slice()), Some(jacobian));
        let point = pose.transform_point(anchor);
        let arm = point - pose.transform_point(centre);
        for (dof, mut column) in jacobian.column_iter_mut().enumerate() {
            let turning = Vector::new(column[3], column[4], column[5]);
            let swung = turning.cross(arm);
            for axis in 0..3 {
                column[axis] = if dof < fixed { 0.0 } else { column[axis] + swung[axis] };
                column[axis + 3] = 0.0;
            }
            moved[dof] |= dof >= fixed && (column[0] != 0.0 || column[1] != 0.0 || column[2] != 0.0);
        }
        reach.target - point
    };
    let mut off = aim(displacement, scratch.jacobian);
    let mut damping = DAMPING;
    for _ in 0..ITERATIONS {
        if off.length() <= REACHED {
            break;
        }
        let step = off * (STRIDE / off.length()).min(1.0);
        let wanted = SVector::<f32, 6>::from([step.x, step.y, step.z, 0.0, 0.0, 0.0]);
        scratch.tried.copy_from(displacement);
        Multibody::inverse_kinematics_delta_with_jacobian(scratch.jacobian, &wanted, damping, scratch.tried);
        let left = aim(scratch.tried, scratch.turned);
        // why: near a straight arm an undamped step overshoots and swings it from side to side.
        if left.length() < off.length() {
            displacement.copy_from(scratch.tried);
            off = left;
            std::mem::swap(scratch.jacobian, scratch.turned);
            damping = (damping / 4.0).max(DAMPING);
        } else {
            damping *= 4.0;
        }
    }
}
