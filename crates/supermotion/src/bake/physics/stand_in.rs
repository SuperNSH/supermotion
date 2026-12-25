use rapier3d::{
    dynamics::{GenericJoint, JointAxesMask, RigidBody, RigidBodyBuilder, RigidBodyHandle},
    geometry::{ColliderBuilder, Group, InteractionGroups, InteractionTestMode::And},
    pipeline::PhysicsWorld,
};

const YIELDING: Group = Group::GROUP_32;
const FIRM: Group = YIELDING.complement();
pub(super) const SOFT: InteractionGroups = InteractionGroups::new(YIELDING, Group::ALL, And);
pub(super) const RIGID: InteractionGroups = InteractionGroups::new(FIRM, Group::ALL, And);
const LINK: InteractionGroups = InteractionGroups::new(FIRM, FIRM, And);
const STAND_IN: InteractionGroups = InteractionGroups::new(FIRM, YIELDING, And);
const HALVED: u128 = 1;

// why: rapier's soft bodies ignore the links of a multibody, so half of a link is an ordinary body welded to it.
pub(super) fn insert(
    world: &mut PhysicsWorld,
    body: RigidBodyBuilder,
    collider: ColliderBuilder,
    density: f32,
) -> [RigidBodyHandle; 2] {
    let collider = collider.density(density / 2.0);
    let link = world.insert(body.clone().user_data(HALVED), collider.clone().collision_groups(LINK)).0;
    let stand_in = world.insert(body, collider.collision_groups(STAND_IN)).0;
    let mut weld = GenericJoint::new(JointAxesMask::LOCKED_FIXED_AXES);
    weld.set_contacts_enabled(false);
    world.insert_impulse_joint(link, stand_in, weld);
    [link, stand_in]
}

pub(super) fn whole_mass(body: &RigidBody) -> f32 {
    if body.user_data == HALVED { body.mass() * 2.0 } else { body.mass() }
}
