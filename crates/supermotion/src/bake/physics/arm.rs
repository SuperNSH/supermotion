use rapier3d::{
    dynamics::{Multibody, MultibodyJointHandle, RigidBodyHandle, RigidBodySet, RigidBodyType},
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

pub(super) fn launch(world: &mut PhysicsWorld, joint: MultibodyJointHandle) {
    let Some((multibody, _)) = world.multibody_joints.get_mut(joint) else { return };
    multibody.forward_kinematics(&world.bodies, true);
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

pub(super) fn reach(world: &mut PhysicsWorld, reaches: &[(Reach, &Goal)], step: f32) {
    let mut planned: Vec<(RigidBodyHandle, DVector)> = Vec::new();
    for (reach, goal) in reaches {
        world.bodies[reach.body].wake_up(true);
        let Some((multibody, link)) = world.multibody_joints.get_mut(reach.joint) else { continue };
        multibody.forward_kinematics(&world.bodies, true);
        let Some(root) = multibody.link(0).map(|link| link.rigid_body_handle()) else { continue };
        let fixed = if world.bodies[root].is_dynamic() { 6 } else { 0 };
        let found = planned.iter().position(|(of, _)| *of == root).unwrap_or_else(|| {
            planned.push((root, DVector::zeros(multibody.ndofs())));
            planned.len() - 1
        });
        let displacement = &mut planned[found].1;
        let moved = solve(multibody, &world.bodies, link, reach, goal.anchor, fixed, displacement);
        let mut velocity = multibody.generalized_velocity_mut();
        for dof in (0..moved.len()).filter(|&dof| moved[dof]) {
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
) -> Vec<bool> {
    let branch = multibody.kinematic_branch(link);
    let centre = bodies[reach.body].mass_properties().local_mprops.local_com;
    let mut moved = vec![false; multibody.ndofs()];
    let mut aim = |displacement: &DVector| {
        let mut jacobian = Jacobian::zeros(0);
        let pose = multibody.forward_kinematics_single_branch(
            bodies,
            &branch,
            Some(displacement.as_slice()),
            Some(&mut jacobian),
        );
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
        (reach.target - point, jacobian)
    };
    let (mut off, mut jacobian) = aim(displacement);
    let mut damping = DAMPING;
    for _ in 0..ITERATIONS {
        if off.length() <= REACHED {
            break;
        }
        let step = off * (STRIDE / off.length()).min(1.0);
        let wanted = SVector::<f32, 6>::from([step.x, step.y, step.z, 0.0, 0.0, 0.0]);
        let mut tried = displacement.clone();
        Multibody::inverse_kinematics_delta_with_jacobian(&jacobian, &wanted, damping, &mut tried);
        let (left, turned) = aim(&tried);
        // why: near a straight arm an undamped step overshoots and swings it from side to side.
        if left.length() < off.length() {
            displacement.copy_from(&tried);
            (off, jacobian) = (left, turned);
            damping = (damping / 4.0).max(DAMPING);
        } else {
            damping *= 4.0;
        }
    }
    moved
}
