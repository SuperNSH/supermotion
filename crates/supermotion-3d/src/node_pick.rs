use std::iter::repeat_n;

use crate::error::Result;
use crate::model::{AssetPart, Cut, ModelAsset, PartCut};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeShare {
    Nothing,
    Whole,
    Faces(Vec<bool>),
}

impl ModelAsset {
    pub fn under_node(&self, name: &str, cut: Option<&Cut>) -> Result<Vec<NodeShare>> {
        let under = self.under("watch", &[name])?;
        let cuts = cut.map(|cut| self.cut(cut)).transpose()?;
        let mut shares = Vec::with_capacity(self.parts.len());
        for (index, part) in self.parts.iter().enumerate() {
            let share = match (self.share_under(part, &under), cuts.as_ref().map(|cuts| &cuts[index])) {
                (_, Some(PartCut::Gone)) => continue,
                (NodeShare::Faces(faces), Some(PartCut::Faces { kept, .. })) => NodeShare::of(
                    faces.into_iter().zip(kept).filter(|(_, kept)| **kept).map(|(face, _)| face).collect(),
                ),
                (share, _) => share,
            };
            shares.extend(repeat_n(share, part.instances.len().max(1)));
        }
        Ok(shares)
    }

    pub(crate) fn under<S: AsRef<str>>(&self, what: &str, names: &[S]) -> Result<Vec<bool>> {
        let mut under = vec![false; self.nodes.len()];
        for name in names {
            for node in self.named_nodes(what, name.as_ref())? {
                under[node] = true;
            }
        }
        for &node in &self.order {
            under[node] |= self.nodes[node].parent.is_some_and(|parent| under[parent]);
        }
        Ok(under)
    }

    pub(crate) fn share_under(&self, part: &AssetPart, under: &[bool]) -> NodeShare {
        if under[part.node] {
            return NodeShare::Whole;
        }
        let Some(skin) = &part.skin else { return NodeShare::Nothing };
        let joints = &self.skins[skin.skeleton].joints;
        let held = |vertex: u32| -> f32 {
            let vertex = vertex as usize;
            let weights = skin.weights[vertex].to_array();
            let picked = |joint: u16| joints.get(usize::from(joint)).is_some_and(|&node| under[node]);
            skin.joints[vertex].iter().zip(weights).filter(|(joint, _)| picked(**joint)).map(|(_, weight)| weight).sum()
        };
        let faces: Vec<bool> = part
            .look
            .mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|corners| corners.iter().map(|&vertex| held(vertex)).sum::<f32>() > 1.5)
            .collect();
        NodeShare::of(faces)
    }
}

impl NodeShare {
    fn of(faces: Vec<bool>) -> Self {
        match faces.iter().filter(|&&face| face).count() {
            0 => Self::Nothing,
            count if count == faces.len() => Self::Whole,
            _ => Self::Faces(faces),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::{Mat4, Vec3, Vec4};

    use super::NodeShare;
    use crate::model::{Cut, Look, ModelAsset, Skeleton, SkinWeights};
    use crate::{Material, Mesh, PartNames};

    fn look(name: &str, triangles: u32) -> Look {
        let corners = triangles as usize * 3;
        Look {
            mesh: Arc::new(Mesh {
                positions: vec![Vec3::ZERO; corners],
                normals: vec![Vec3::Y; corners],
                indices: (0..triangles * 3).collect(),
                ..Mesh::default()
            }),
            material: Material::default(),
            names: PartNames { node: Some(Arc::from(name)), ..PartNames::default() },
        }
    }

    fn figure() -> ModelAsset {
        let mut asset =
            ModelAsset::still(vec![look("Neck", 1), look("Head", 1), look("Hat", 1), look("Skin", 2)], Vec::new());
        asset.nodes[1].parent = Some(0);
        asset.nodes[2].parent = Some(1);
        asset.skins.push(Skeleton { joints: vec![0, 1], inverse_bind: vec![Mat4::IDENTITY; 2] });
        asset.parts[3].skin = Some(Arc::new(SkinWeights {
            skeleton: 0,
            joints: vec![[0, 1, 0, 0]; 6],
            weights: [[Vec4::new(0.9, 0.1, 0.0, 0.0); 3], [Vec4::new(0.2, 0.8, 0.0, 0.0); 3]].concat(),
        }));
        asset
    }

    #[test]
    fn a_node_holds_its_children_and_the_faces_its_joints_move() {
        let asset = figure();
        assert_eq!(
            asset.under_node("Head", None).expect("the node"),
            [NodeShare::Nothing, NodeShare::Whole, NodeShare::Whole, NodeShare::Faces(vec![false, true])]
        );
        assert_eq!(asset.under_node("Neck", None).expect("the node"), vec![NodeShare::Whole; 4]);
        let error = asset.under_node("Haed", None).expect_err("no such node");
        assert!(error.message().contains("no node \"Haed\"") && error.message().contains("\"Head\""), "{error}");
    }

    #[test]
    fn the_shares_follow_the_parts_and_faces_a_cut_leaves() {
        let asset = figure();
        let shares = |only: bool, node: &str| {
            let cut = Cut { only, nodes: vec![node.to_owned()] };
            asset.under_node("Head", Some(&cut)).expect("the node")
        };
        assert_eq!(
            shares(false, "Hat"),
            [NodeShare::Nothing, NodeShare::Whole, NodeShare::Faces(vec![false, true])],
            "a hidden part has no share"
        );
        assert_eq!(shares(false, "Head"), [NodeShare::Nothing, NodeShare::Nothing], "the neck and its skin are left");
        assert_eq!(shares(true, "Head"), vec![NodeShare::Whole; 3], "the head, the hat and the skin of the head");
    }
}
