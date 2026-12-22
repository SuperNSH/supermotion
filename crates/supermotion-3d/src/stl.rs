use glam::Vec3;

use crate::error::{Error, Result};
use crate::mesh_files::{push_flat, single_part, text};
use crate::model::ModelAsset;
use crate::scene::{Material, Mesh};

const HEADER: usize = 84;
const FACET: usize = 50;

fn facet_bytes(bytes: &[u8]) -> Option<&[u8]> {
    let count = u32::from_le_bytes(bytes.get(80..HEADER)?.try_into().ok()?) as usize;
    let end = count.checked_mul(FACET)?.checked_add(HEADER)?;
    bytes.get(HEADER..end)
}

fn is_ascii(bytes: &[u8]) -> bool {
    let start = &bytes[..bytes.len().min(1024)];
    start.trim_ascii_start().starts_with(b"solid") && start.windows(5).any(|word| word == b"facet")
}

pub(crate) fn is_stl(bytes: &[u8]) -> bool {
    // why: many binary STL headers also start with "solid", so the facet count decides first
    facet_bytes(bytes).is_some_and(|facets| facets.len() + HEADER == bytes.len()) || is_ascii(bytes)
}

pub(crate) fn load(bytes: &[u8]) -> Result<ModelAsset> {
    let mut mesh = Mesh::default();
    if let Some(facets) = facet_bytes(bytes).filter(|facets| facets.len() + HEADER == bytes.len()) {
        for facet in facets.as_chunks::<FACET>().0 {
            let number = |at: usize| f32::from_le_bytes([facet[at], facet[at + 1], facet[at + 2], facet[at + 3]]);
            push_flat(&mut mesh, [12, 24, 36].map(|at| Vec3::new(number(at), number(at + 4), number(at + 8))));
        }
        return single_part("an STL model", None, mesh, Material::default());
    }
    let source = text(bytes);
    let mut corners = Vec::new();
    for (line, content) in source.lines().enumerate() {
        let mut words = content.split_whitespace();
        match words.next() {
            Some("vertex") => {
                let numbers: Vec<f32> = words.map_while(|word| word.parse().ok()).collect();
                let &[x, y, z] = numbers.as_slice() else {
                    return Err(Error::new(format!("an STL model has a broken vertex on line {}", line + 1)));
                };
                corners.push(Vec3::new(x, y, z));
            }
            Some("endloop") => {
                let facet: [Vec3; 3] = corners.as_slice().try_into().map_err(|_| {
                    Error::new(format!("an STL model has a facet of {} corners on line {}", corners.len(), line + 1))
                })?;
                push_flat(&mut mesh, facet);
                corners.clear();
            }
            _ => {}
        }
    }
    let name = source.lines().next().and_then(|line| line.trim().strip_prefix("solid")).map(str::trim);
    single_part("an STL model", name.filter(|name| !name.is_empty()), mesh, Material::default())
}
