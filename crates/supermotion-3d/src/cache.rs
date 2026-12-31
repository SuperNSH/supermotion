use std::sync::Arc;

use glam::Vec2;
use rustc_hash::FxHashMap;

use crate::error::Result;
use crate::scene::Mesh;

const MAX_BYTES: usize = 256 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum MeshKey {
    Primitive { kind: String, args: Vec<u32> },
    Extrusion { contours: [u8; 32], depth: u32, bevel_size: u32, bevel_segments: u32 },
    Hashed { kind: &'static str, digest: [u8; 32] },
}

impl MeshKey {
    pub fn primitive(kind: &str, args: &[f32]) -> Self {
        Self::Primitive { kind: kind.to_owned(), args: args.iter().map(|arg| arg.to_bits()).collect() }
    }

    pub fn extrusion(contours: &[Vec<Vec2>], depth: f32) -> Self {
        Self::extrusion_beveled(contours, depth, 0.0, 0)
    }

    pub fn extrusion_beveled(contours: &[Vec<Vec2>], depth: f32, bevel_size: f32, bevel_segments: u32) -> Self {
        Self::extrusion_beveled_hashed(contours_key(contours), depth, bevel_size, bevel_segments)
    }

    pub fn extrusion_beveled_hashed(contours: [u8; 32], depth: f32, bevel_size: f32, bevel_segments: u32) -> Self {
        Self::Extrusion { contours, depth: depth.to_bits(), bevel_size: bevel_size.to_bits(), bevel_segments }
    }

    pub fn hashed(kind: &'static str, digest: [u8; 32]) -> Self {
        Self::Hashed { kind, digest }
    }
}

pub fn contours_key(contours: &[Vec<Vec2>]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(&(contours.len() as u64).to_le_bytes());
    for contour in contours {
        hasher.update(&(contour.len() as u64).to_le_bytes());
        for point in contour {
            hasher.update(&point.x.to_bits().to_le_bytes());
            hasher.update(&point.y.to_bits().to_le_bytes());
        }
    }
    *hasher.finalize().as_bytes()
}

pub struct MeshCache {
    meshes: FxHashMap<MeshKey, (Arc<Mesh>, u64)>,
    clock: u64,
    limit: usize,
    bytes: usize,
}

fn size_of_mesh(mesh: &Mesh) -> usize {
    let Mesh { positions, normals, uvs, uvs1, colors, indices, laid_on } = mesh;
    size_of_val(positions.as_slice())
        + size_of_val(normals.as_slice())
        + size_of_val(uvs.as_slice())
        + size_of_val(uvs1.as_slice())
        + size_of_val(colors.as_slice())
        + size_of_val(indices.as_slice())
        + size_of_val(laid_on.as_slice())
}

pub(crate) fn mesh_digest(mesh: &Mesh) -> [u8; 32] {
    let Mesh { positions, normals, uvs, uvs1, colors, indices, laid_on } = mesh;
    let counts = [positions.len(), normals.len(), uvs.len(), uvs1.len(), colors.len(), indices.len(), laid_on.len()];
    let mut hasher = blake3::Hasher::new();
    for count in counts {
        hasher.update(&(count as u64).to_le_bytes());
    }
    let floats = (positions.iter().chain(normals).chain(laid_on).flat_map(|held| held.to_array()))
        .chain(uvs.iter().chain(uvs1).flat_map(|held| held.to_array()))
        .chain(colors.iter().flat_map(|held| held.to_array()));
    let mut block = [0u8; 8192];
    let mut used = 0;
    for word in floats.map(f32::to_bits).chain(indices.iter().copied()) {
        block[used..used + 4].copy_from_slice(&word.to_le_bytes());
        used += 4;
        if used == block.len() {
            hasher.update(&block);
            used = 0;
        }
    }
    hasher.update(&block[..used]);
    *hasher.finalize().as_bytes()
}

impl MeshCache {
    pub fn new(limit: usize) -> Self {
        Self { meshes: FxHashMap::default(), clock: 0, limit: limit.max(1), bytes: 0 }
    }

    pub fn len(&self) -> usize {
        self.meshes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.meshes.is_empty()
    }

    pub fn get(&mut self, key: &MeshKey) -> Option<Arc<Mesh>> {
        self.clock += 1;
        let (mesh, used) = self.meshes.get_mut(key)?;
        *used = self.clock;
        Some(mesh.clone())
    }

    pub fn insert(&mut self, key: MeshKey, mesh: Arc<Mesh>) {
        self.clock += 1;
        let size = size_of_mesh(&mesh);
        if size > MAX_BYTES {
            return;
        }
        if let Some((old, _)) = self.meshes.remove(&key) {
            self.bytes -= size_of_mesh(&old);
        }
        while self.meshes.len() >= self.limit || self.bytes + size > MAX_BYTES {
            let Some(oldest) = self.meshes.iter().min_by_key(|(_, (_, used))| *used).map(|(key, _)| key.clone()) else {
                break;
            };
            if let Some((gone, _)) = self.meshes.remove(&oldest) {
                self.bytes -= size_of_mesh(&gone);
            }
        }
        self.bytes += size;
        self.meshes.insert(key, (mesh, self.clock));
    }

    pub fn get_or_build(&mut self, key: MeshKey, build: &mut dyn FnMut() -> Result<Mesh>) -> Result<Arc<Mesh>> {
        if let Some(mesh) = self.get(&key) {
            return Ok(mesh);
        }
        let mesh = Arc::new(build()?);
        self.insert(key, mesh.clone());
        Ok(mesh)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::Vec2;

    use super::{MeshCache, MeshKey, contours_key, mesh_digest};
    use crate::geometry::primitive;
    use crate::scene::Mesh;

    #[test]
    fn an_equal_key_returns_the_same_mesh_and_the_cache_is_bounded() {
        let mut cache = MeshCache::new(2);
        let mut builds = 0;
        let mut sphere = || {
            builds += 1;
            primitive("sphere", &[0.5])
        };
        let first = cache.get_or_build(MeshKey::primitive("sphere", &[0.5]), &mut sphere).expect("a sphere");
        let again = cache.get_or_build(MeshKey::primitive("sphere", &[0.5]), &mut sphere).expect("a sphere");
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(builds, 1);
        for radius in [0.25, 0.75, 1.0] {
            cache
                .get_or_build(MeshKey::primitive("sphere", &[radius]), &mut || primitive("sphere", &[radius]))
                .unwrap();
        }
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn large_meshes_are_dropped_before_their_count_is_reached() {
        let mut cache = MeshCache::new(256);
        for index in 0..8u8 {
            let key = MeshKey::hashed("large", [index; 32]);
            cache.get_or_build(key, &mut || Ok(Mesh { indices: vec![0; 16 << 20], ..Mesh::default() })).unwrap();
        }
        assert!(cache.len() <= 4, "{} meshes of 64 MiB are held", cache.len());
    }

    #[test]
    fn a_mesh_digest_crosses_the_buffer_boundary() {
        let mesh = Mesh { indices: (0..2049).collect(), ..Mesh::default() };
        let mut expected = blake3::Hasher::new();
        for count in [0u64, 0, 0, 0, 0, 2049, 0] {
            expected.update(&count.to_le_bytes());
        }
        for index in 0..2049u32 {
            expected.update(&index.to_le_bytes());
        }
        assert_eq!(mesh_digest(&mesh), *expected.finalize().as_bytes());
    }

    #[test]
    fn a_mesh_digest_follows_every_value() {
        let mesh = primitive("box", &[1.0, 1.0, 1.0]).expect("a box");
        assert_eq!(mesh_digest(&mesh), mesh_digest(&mesh.clone()));
        let changes: [fn(&mut Mesh); 5] = [
            |mesh| mesh.positions[0].x += 0.25,
            |mesh| mesh.normals[0].y += 0.25,
            |mesh| mesh.uvs[0].x += 0.25,
            |mesh| mesh.uvs1 = mesh.uvs.clone(),
            |mesh| mesh.indices.swap(0, 1),
        ];
        for (index, change) in changes.iter().enumerate() {
            let mut changed = mesh.clone();
            change(&mut changed);
            assert_ne!(mesh_digest(&mesh), mesh_digest(&changed), "change {index}");
        }
    }

    #[test]
    fn contour_keys_tell_apart_points_and_contour_breaks() {
        let one = vec![vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)]];
        let split = vec![vec![Vec2::new(0.0, 0.0)], vec![Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)]];
        let moved = vec![vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.5)]];
        assert_eq!(contours_key(&one), contours_key(&one.clone()));
        assert_ne!(contours_key(&one), contours_key(&split));
        assert_ne!(contours_key(&one), contours_key(&moved));
    }
}
