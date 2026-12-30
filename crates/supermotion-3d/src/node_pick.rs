use std::iter::repeat_n;

use crate::error::Result;
use crate::model::{AssetPart, ModelAsset};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeShare {
    Nothing,
    Whole,
    Faces(Vec<bool>),
}

impl ModelAsset {
    pub fn under_node(&self, name: &str) -> Result<Vec<NodeShare>> {
        let roots = self.named_nodes("watch", name)?;
        let mut under = vec![false; self.nodes.len()];
        for &node in &self.order {
            under[node] = roots.contains(&node) || self.nodes[node].parent.is_some_and(|parent| under[parent]);
        }
        Ok(self
            .parts
            .iter()
            .flat_map(|part| repeat_n(self.share_under(part, &under), part.instances.len().max(1)))
            .collect())
    }

    fn share_under(&self, part: &AssetPart, under: &[bool]) -> NodeShare {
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
        match faces.iter().filter(|&&face| face).count() {
            0 => NodeShare::Nothing,
            count if count == faces.len() => NodeShare::Whole,
            _ => NodeShare::Faces(faces),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::{Mat4, Vec3, Vec4};

    use super::NodeShare;
    use crate::model::{Look, ModelAsset, Skeleton, SkinWeights};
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

    #[test]
    fn a_node_holds_its_children_and_the_faces_its_joints_move() {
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
        assert_eq!(
            asset.under_node("Head").expect("the node"),
            [NodeShare::Nothing, NodeShare::Whole, NodeShare::Whole, NodeShare::Faces(vec![false, true])]
        );
        assert_eq!(asset.under_node("Neck").expect("the node"), vec![NodeShare::Whole; 4]);
        let error = asset.under_node("Haed").expect_err("no such node");
        assert!(error.message().contains("no node \"Haed\"") && error.message().contains("\"Head\""), "{error}");
    }
}
