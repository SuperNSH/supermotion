use std::collections::BTreeMap;

use nsh_core::BlendMode;

use super::model::*;

#[derive(Debug, Default)]
pub(super) struct Tree {
    roots: Vec<usize>,
    children: Vec<Vec<usize>>,
    blends_inside: Vec<bool>,
}

impl Tree {
    pub(super) fn of(document: &EditDocument) -> Self {
        let layers = &document.layers;
        let places: BTreeMap<&str, usize> =
            layers.iter().enumerate().map(|(index, layer)| (layer.id.as_str(), index)).collect();
        let mut tree = Self {
            roots: Vec::new(),
            children: vec![Vec::new(); layers.len()],
            blends_inside: vec![false; layers.len()],
        };
        for (index, layer) in layers.iter().enumerate() {
            let Some(parent) = layer.parent.as_deref().and_then(|id| places.get(id).copied()) else {
                tree.roots.push(index);
                continue;
            };
            tree.children[parent].push(index);
            if layer.blend != BlendMode::Normal || layer.backdrop_blur > 0.0 {
                let mut ancestor = Some(parent);
                while let Some(group) = ancestor {
                    tree.blends_inside[group] = true;
                    ancestor = layers[group].parent.as_deref().and_then(|id| places.get(id).copied());
                }
            }
        }
        tree
    }

    pub(super) fn roots(&self) -> &[usize] {
        &self.roots
    }

    pub(super) fn children(&self, index: usize) -> &[usize] {
        &self.children[index]
    }

    pub(super) fn blends_inside(&self, index: usize) -> bool {
        self.blends_inside[index]
    }
}
