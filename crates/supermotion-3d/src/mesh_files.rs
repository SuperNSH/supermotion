use std::borrow::Cow;
use std::sync::Arc;

use glam::{Vec2, Vec3, Vec4};

use crate::error::{Error, Result};
use crate::gltf_model::{self, ReadFile};
use crate::json::PartNames;
use crate::model::{Look, ModelAsset, face_normal};
use crate::scene::{Material, Mesh, srgb_to_linear};
use crate::{obj, ply, stl};

const EAR_CLIPPED_CORNERS: usize = 128;

pub fn load_model_asset_with(bytes: &[u8], read: &mut ReadFile<'_>) -> Result<ModelAsset> {
    if ply::is_ply(bytes) {
        ply::load(bytes, read)
    } else if stl::is_stl(bytes) {
        stl::load(bytes)
    } else if !bytes.starts_with(b"glTF") && !starts_with_json(bytes) && obj::is_obj(bytes) {
        obj::load(bytes, read)
    } else {
        gltf_model::load_asset_with(bytes, read)
    }
}

fn starts_with_json(bytes: &[u8]) -> bool {
    // why: Windows editors put a byte order mark in front of UTF-8 text
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    bytes.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{')
}

pub(crate) fn text(bytes: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes))
}

pub(crate) fn srgb(color: Vec3) -> Vec3 {
    Vec3::from_array(color.to_array().map(|channel| srgb_to_linear(channel.clamp(0.0, 1.0))))
}

pub(crate) fn single_part(kind: &str, name: Option<&str>, mesh: Mesh, material: Material) -> Result<ModelAsset> {
    if mesh.indices.is_empty() {
        return Err(Error::new(format!("{kind} has no triangles")));
    }
    mesh.check()?;
    let names = PartNames { node: name.map(Arc::from), ..PartNames::default() };
    Ok(ModelAsset::still(vec![Look { mesh: Arc::new(mesh), material, names }], Vec::new()))
}

pub(crate) fn smooth_normals(positions: &[Vec3], indices: &[u32]) -> Vec<Vec3> {
    let mut normals = vec![Vec3::ZERO; positions.len()];
    for triangle in indices.as_chunks::<3>().0 {
        let [a, b, c] = triangle.map(|corner| positions[corner as usize]);
        let weighted = (b - a).cross(c - a);
        for &corner in triangle {
            normals[corner as usize] += weighted;
        }
    }
    normals.into_iter().map(|normal| normal.normalize_or(Vec3::Y)).collect()
}

pub(crate) fn push_flat(mesh: &mut Mesh, corners: [Vec3; 3]) {
    let normal = face_normal(corners);
    for corner in corners {
        mesh.indices.push(mesh.positions.len() as u32);
        mesh.positions.push(corner);
        mesh.normals.push(normal);
    }
}

fn turn(a: Vec2, b: Vec2, c: Vec2) -> f32 {
    (b - a).perp_dot(c - a)
}

pub(crate) fn triangulate(corners: &[Vec3], out: &mut Vec<[usize; 3]>) {
    let count = corners.len();
    let fan = |out: &mut Vec<[usize; 3]>| out.extend((2..count).map(|index| [0, index - 1, index]));
    if count <= 3 || count > EAR_CLIPPED_CORNERS {
        return fan(out);
    }
    let edges = corners.iter().zip(corners.iter().cycle().skip(1));
    let normal = edges.map(|(a, b)| (a - corners[0]).cross(b - corners[0])).sum::<Vec3>().normalize_or(Vec3::Z);
    let (right, up) = normal.any_orthonormal_pair();
    let flat: Vec<Vec2> = corners.iter().map(|&corner| Vec2::new(corner.dot(right), corner.dot(up))).collect();
    let convex = (0..count).all(|index| turn(flat[index], flat[(index + 1) % count], flat[(index + 2) % count]) >= 0.0);
    if convex {
        return fan(out);
    }
    let mut ring: Vec<usize> = (0..count).collect();
    while ring.len() > 3 {
        let around = |index: usize| {
            let size = ring.len();
            [ring[(index + size - 1) % size], ring[index], ring[(index + 1) % size]]
        };
        let is_ear = |&index: &usize| {
            let [a, b, c] = around(index);
            let [pa, pb, pc] = [flat[a], flat[b], flat[c]];
            turn(pa, pb, pc) > 0.0
                && ring.iter().filter(|&&other| other != a && other != b && other != c).all(|&other| {
                    let point = flat[other];
                    turn(pa, pb, point) < 0.0 || turn(pb, pc, point) < 0.0 || turn(pc, pa, point) < 0.0
                })
        };
        let ear = (0..ring.len()).find(is_ear).unwrap_or(1);
        out.push(around(ear));
        ring.remove(ear);
    }
    out.push([ring[0], ring[1], ring[2]]);
}

pub(crate) fn vertex_color(channels: [f32; 4]) -> Vec4 {
    let [r, g, b, a] = channels;
    srgb(Vec3::new(r, g, b)).extend(a.clamp(0.0, 1.0))
}
