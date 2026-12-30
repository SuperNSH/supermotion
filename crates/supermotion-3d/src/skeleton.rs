use glam::{Mat4, Quat, Vec3};

use crate::error::Result;
use crate::model::{ModelAsset, Posing};

#[derive(Clone, Debug, PartialEq)]
pub struct NodePoses {
    pub local: Vec<Mat4>,
    pub world: Vec<Mat4>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NodeLocal {
    pub name: String,
    pub position: Vec3,
    pub rotation: Quat,
}

impl ModelAsset {
    pub fn node_poses(&self, posing: &Posing<'_>) -> Result<NodePoses> {
        self.placed(posing).map(|(poses, _)| poses)
    }

    pub fn node_worlds(&self, local: &[Mat4]) -> Vec<Mat4> {
        self.compose(local)
    }

    pub fn node_order(&self) -> &[usize] {
        &self.order
    }

    pub fn node_name(&self, node: usize) -> Option<&str> {
        self.nodes[node].name.as_deref()
    }

    pub fn node_parent(&self, node: usize) -> Option<usize> {
        self.nodes[node].parent
    }

    pub fn has_skin(&self) -> bool {
        !self.skins.is_empty()
    }

    pub fn is_joint(&self, node: usize) -> bool {
        self.skins.iter().any(|skin| skin.joints.contains(&node))
    }
}

pub(crate) fn with_pose(local: Mat4, pose: &NodeLocal) -> Mat4 {
    let (scale, _, _) = local.to_scale_rotation_translation();
    Mat4::from_scale_rotation_translation(scale, pose.rotation, pose.position)
}
