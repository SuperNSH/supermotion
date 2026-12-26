use std::sync::Arc;

use glam::{Vec2, Vec3, Vec4};
use rustc_hash::FxHashMap;

use crate::error::{Error, Result};
use crate::gltf_model::ReadFile;
use crate::json::PartNames;
use crate::mesh_files::{srgb, text, triangulate, vertex_color};
use crate::model::{Look, ModelAsset, face_normal};
use crate::scene::{AlphaMode, Material, Mesh, Texture, TextureWrap};
use crate::surface_maps::normal_from_height;

const LEADING_LINES: usize = 4096;

pub(crate) fn is_obj(bytes: &[u8]) -> bool {
    let start = &bytes[..bytes.len().min(1 << 20)];
    let is_vertex = |line: &[u8]| {
        let line = line.trim_ascii_start();
        line.starts_with(b"v ") || line.starts_with(b"v\t")
    };
    start.split(|byte| *byte == b'\n').take(LEADING_LINES).any(is_vertex)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Corner {
    position: u32,
    uv: Option<u32>,
    normal: CornerNormal,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum CornerNormal {
    Given(u32),
    Smoothed(u32),
    Facet(u32),
}

struct Group {
    object: Option<Arc<str>>,
    material: Option<Arc<str>>,
    corners: Vec<Corner>,
}

#[derive(Default)]
struct Source {
    positions: Vec<Vec3>,
    colors: Vec<Vec4>,
    uvs: Vec<Vec2>,
    normals: Vec<Vec3>,
    facets: Vec<Vec3>,
    smoothed: FxHashMap<(u32, u32), Vec3>,
    groups: Vec<Group>,
    scratch_corners: Vec<Corner>,
    scratch_points: Vec<Vec3>,
    scratch_triangles: Vec<[usize; 3]>,
}

fn joined_lines(source: &str) -> impl Iterator<Item = (usize, String)> + '_ {
    let mut lines = source.lines().enumerate();
    std::iter::from_fn(move || {
        let (index, line) = lines.next()?;
        let mut joined = line.to_owned();
        while joined.ends_with('\\') {
            joined.pop();
            joined.push(' ');
            joined.push_str(lines.next().map_or("", |(_, line)| line));
        }
        Some((index + 1, joined))
    })
}

fn index(word: &str, count: usize) -> Option<u32> {
    let number: i64 = word.parse().ok()?;
    let index = if number < 0 { count as i64 + number } else { number - 1 };
    (index >= 0 && index < count as i64).then_some(index as u32)
}

impl Source {
    fn face(&mut self, words: &[&str], smoothing: u32, group: usize) -> Option<()> {
        self.scratch_corners.clear();
        self.scratch_points.clear();
        self.scratch_triangles.clear();
        for word in words {
            let mut parts = word.split('/');
            let position = index(parts.next()?, self.positions.len())?;
            let mut optional = |count: usize| match parts.next() {
                None | Some("") => Some(None),
                Some(word) => index(word, count).map(Some),
            };
            let uv = optional(self.uvs.len())?;
            let normal = optional(self.normals.len())?;
            let normal = normal.map_or(CornerNormal::Smoothed(smoothing), CornerNormal::Given);
            self.scratch_corners.push(Corner { position, uv, normal });
            self.scratch_points.push(self.positions[position as usize]);
        }
        let origin = self.scratch_points[0];
        let area: Vec3 = self.scratch_points.windows(2).map(|edge| (edge[0] - origin).cross(edge[1] - origin)).sum();
        if smoothing != 0 {
            for corner in &self.scratch_corners {
                if let CornerNormal::Smoothed(1..) = corner.normal {
                    *self.smoothed.entry((corner.position, smoothing)).or_default() += area;
                }
            }
        }
        if self.scratch_points.len() == 3 {
            self.scratch_triangles.push([0, 1, 2]);
        } else {
            triangulate(&self.scratch_points, &mut self.scratch_triangles);
        }
        for &triangle in &self.scratch_triangles {
            let [a, b, c] = triangle.map(|corner| self.scratch_points[corner]);
            let facet = self.facets.len() as u32;
            for corner in triangle {
                let mut corner = self.scratch_corners[corner];
                if corner.normal == CornerNormal::Smoothed(0) {
                    corner.normal = CornerNormal::Facet(facet);
                }
                self.groups[group].corners.push(corner);
            }
            self.facets.push(face_normal([a, b, c]));
        }
        Some(())
    }

    fn mesh(&self, corners: &[Corner]) -> Mesh {
        let mut mesh = Mesh::default();
        let mut vertices: FxHashMap<Corner, u32> = FxHashMap::default();
        let textured = corners.iter().any(|corner| corner.uv.is_some());
        let colored = self.colors.len() == self.positions.len();
        for &corner in corners {
            let vertex = *vertices.entry(corner).or_insert_with(|| {
                mesh.positions.push(self.positions[corner.position as usize]);
                mesh.normals.push(match corner.normal {
                    CornerNormal::Given(normal) => self.normals[normal as usize],
                    CornerNormal::Facet(facet) => self.facets[facet as usize],
                    CornerNormal::Smoothed(smoothing) => {
                        self.smoothed[&(corner.position, smoothing)].normalize_or(Vec3::Y)
                    }
                });
                if textured {
                    mesh.uvs.push(corner.uv.map_or(Vec2::ZERO, |uv| self.uvs[uv as usize]));
                }
                if colored {
                    mesh.colors.push(self.colors[corner.position as usize]);
                }
                mesh.positions.len() as u32 - 1
            });
            mesh.indices.push(vertex);
        }
        mesh
    }
}

fn numbers<const N: usize>(words: &[&str]) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    for (out, word) in out.iter_mut().zip(words.get(..N)?) {
        *out = word.parse().ok().filter(|number: &f32| number.is_finite())?;
    }
    Some(out)
}

type GroupKey = (Option<Arc<str>>, Option<Arc<str>>);

pub(crate) fn load(bytes: &[u8], read: &mut ReadFile<'_>) -> Result<ModelAsset> {
    let mut source = Source::default();
    let mut library = Library::default();
    let mut object: Option<Arc<str>> = None;
    let mut material: Option<Arc<str>> = None;
    let mut smoothing = 0;
    let mut group = None;
    let mut group_indexes: FxHashMap<GroupKey, usize> = FxHashMap::default();
    let mut skipped_lines = false;
    for (number, line) in joined_lines(&text(bytes)) {
        let line = line.split('#').next().unwrap_or("").trim();
        let (keyword, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let words: Vec<&str> = rest.split_whitespace().collect();
        let broken = || Error::new(format!("an OBJ model has a broken {keyword:?} on line {number}"));
        match keyword {
            "v" => {
                source.positions.push(Vec3::from_array(numbers(&words).ok_or_else(broken)?));
                if let Some([r, g, b]) = words.get(3..).and_then(numbers) {
                    source.colors.push(vertex_color([r, g, b, 1.0]));
                }
            }
            "vt" => {
                let u = numbers::<1>(&words).ok_or_else(broken)?[0];
                let v = numbers::<2>(&words).map_or(0.0, |[_, v]| v);
                source.uvs.push(Vec2::new(u, 1.0 - v));
            }
            "vn" => {
                let normal = Vec3::from_array(numbers(&words).ok_or_else(broken)?);
                source.normals.push(normal.normalize_or(Vec3::Y));
            }
            "f" => {
                if words.len() < 3 {
                    return Err(broken());
                }
                let index = *group.get_or_insert_with(|| {
                    *group_indexes.entry((object.clone(), material.clone())).or_insert_with(|| {
                        let (object, material) = (object.clone(), material.clone());
                        source.groups.push(Group { object, material, corners: Vec::new() });
                        source.groups.len() - 1
                    })
                });
                source.face(&words, smoothing, index).ok_or_else(broken)?;
            }
            "o" | "g" => {
                object = (!rest.is_empty()).then(|| Arc::from(rest));
                group = None;
            }
            "usemtl" => {
                material = (!rest.is_empty()).then(|| Arc::from(rest));
                group = None;
            }
            "s" => smoothing = rest.parse().unwrap_or(0),
            "mtllib" => library.read(rest, read),
            "l" | "p" => skipped_lines = true,
            _ => {}
        }
    }
    if source.groups.is_empty() {
        return Err(Error::new("an OBJ model has no faces"));
    }
    if skipped_lines {
        library.warnings.push("the model has points or lines, which are not drawn".to_owned());
    }
    let mut looks = Vec::with_capacity(source.groups.len());
    for Group { object, material, corners } in &source.groups {
        let mesh = source.mesh(corners);
        mesh.check()?;
        let names = PartNames { material: material.clone(), node: object.clone(), mesh: None };
        let found = material.as_deref().and_then(|name| library.materials.get(name));
        let material = found.cloned().unwrap_or_default();
        material.check()?;
        looks.push(Look { mesh: Arc::new(mesh), material, names });
    }
    Ok(ModelAsset::still(looks, library.warnings))
}

#[derive(Default)]
struct Library {
    materials: FxHashMap<String, Material>,
    textures: FxHashMap<(String, bool), Arc<Texture>>,
    warnings: Vec<String>,
}

#[derive(Default)]
struct Entry {
    material: Material,
    name: String,
    roughness_file: Option<String>,
    color_file: Option<String>,
}

struct MapLine {
    file: String,
    repeat: Vec2,
    offset: Vec2,
    clamp: bool,
    strength: f32,
}

fn map_line(rest: &str) -> MapLine {
    let mut map = MapLine { file: String::new(), repeat: Vec2::ONE, offset: Vec2::ZERO, clamp: false, strength: 1.0 };
    let mut rest = rest.trim();
    while let Some(option) = rest.strip_prefix('-') {
        let (option, mut tail) = option.split_once(char::is_whitespace).unwrap_or((option, ""));
        let mut next = |numeric: bool| -> Option<&str> {
            let (word, after) = tail.trim_start().split_once(char::is_whitespace)?;
            if numeric && word.parse::<f32>().is_err() {
                return None;
            }
            tail = after;
            Some(word)
        };
        match option {
            "s" | "o" | "t" | "mm" => {
                let limit = if option == "mm" { 2 } else { 3 };
                let values: Vec<f32> = std::iter::from_fn(|| next(true)?.parse().ok())
                    .take(limit)
                    .filter(|value: &f32| value.is_finite())
                    .collect();
                let pair = |default: f32| {
                    Vec2::new(values.first().copied().unwrap_or(default), values.get(1).copied().unwrap_or(default))
                };
                match option {
                    "s" => map.repeat = pair(1.0),
                    "o" => map.offset = pair(0.0),
                    _ => {}
                }
            }
            "bm" => map.strength = next(true).and_then(|word| word.parse().ok()).unwrap_or(1.0),
            "clamp" => map.clamp = next(false) == Some("on"),
            _ => drop(next(false)),
        }
        rest = tail.trim_start();
    }
    map.file = rest.replace('\\', "/");
    map
}

fn is_coloured(texture: &Texture) -> bool {
    if let Some(raw) = &texture.raw_rgba8 {
        return raw.as_chunks::<4>().0.iter().any(|&[r, g, b, _]| r.abs_diff(b) > 5 || g.abs_diff(b) > 5);
    }
    texture.texels().iter().any(|texel| (texel.x - texel.z).abs() > 0.02 || (texel.y - texel.z).abs() > 0.02)
}

impl Library {
    fn read(&mut self, name: &str, read: &mut ReadFile<'_>) {
        let bytes = match read(&name.replace('\\', "/")) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.warnings.push(format!("materials of {name} are missing: {}", error.message()));
                return;
            }
        };
        let mut entry: Option<Entry> = None;
        for (_, line) in joined_lines(&text(&bytes)) {
            let line = line.split('#').next().unwrap_or("").trim();
            let (keyword, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            if keyword == "newmtl" {
                self.store(entry.take());
                entry = Some(Entry { name: rest.trim().to_owned(), ..Entry::default() });
            } else if let Some(entry) = &mut entry {
                self.apply(entry, keyword, rest.trim(), read);
            }
        }
        self.store(entry);
    }

    fn store(&mut self, entry: Option<Entry>) {
        if let Some(entry) = entry {
            self.materials.insert(entry.name, entry.material);
        }
    }

    fn apply(&mut self, entry: &mut Entry, keyword: &str, rest: &str, read: &mut ReadFile<'_>) {
        let words: Vec<&str> = rest.split_whitespace().collect();
        let number = numbers::<1>(&words).map(|[number]| number);
        let color = || numbers::<3>(&words).or_else(|| number.map(|grey| [grey; 3])).map(Vec3::from_array);
        let unit = |default: f32| number.unwrap_or(default).clamp(0.0, 1.0);
        let material = &mut entry.material;
        match keyword {
            "Kd" => {
                if let Some(color) = color() {
                    material.color = srgb(color).extend(material.color.w);
                }
            }
            "Ke" => {
                material.emissive =
                    color().map_or(Vec3::ZERO, |color| srgb(color.min(Vec3::ONE)) * color.max_element().max(1.0))
            }
            // why: Blinn-Phong exponent n matches a GGX alpha of sqrt(2 / (n + 2)), and alpha is roughness squared
            "Ns" => material.roughness = (2.0 / (number.unwrap_or(0.0).max(0.0) + 2.0)).powf(0.25).max(0.04),
            "Ni" => material.ior = number.filter(|ior| (1.0..=2.5).contains(ior)).unwrap_or(material.ior),
            "d" => set_opacity(material, unit(1.0)),
            "Tr" => set_opacity(material, 1.0 - unit(0.0)),
            "Pr" => material.roughness = unit(1.0).max(0.04),
            "Pm" => material.metalness = unit(0.0),
            "Pc" => material.clearcoat = unit(0.0),
            "Pcr" => material.clearcoat_roughness = unit(0.0),
            "Ps" => material.sheen = unit(0.0),
            "map_Kd" => {
                entry.color_file = Some(map_line(rest).file);
                material.texture = self.texture(rest, false, read);
            }
            "map_Ke" => {
                material.emissive_map = self.texture(rest, false, read);
                if material.emissive_map.is_some() && material.emissive == Vec3::ZERO {
                    material.emissive = Vec3::ONE;
                }
            }
            "map_d" => {
                if entry.color_file.as_ref() == Some(&map_line(rest).file) {
                    material.alpha_mode = AlphaMode::Blend;
                } else {
                    self.warnings.push(format!("material {:?} ignores map_d", entry.name));
                }
            }
            "map_Pr" => {
                entry.roughness_file = Some(map_line(rest).file);
                material.roughness = 1.0;
                material.roughness_map = self.texture(rest, true, read);
            }
            "map_Pm" => {
                if entry.roughness_file.as_ref() == Some(&map_line(rest).file) {
                    material.metalness = 1.0;
                    material.metalness_from_roughness = true;
                } else {
                    self.warnings.push(format!("material {:?} ignores map_Pm", entry.name));
                }
            }
            "norm" | "map_Bump" | "map_bump" | "bump" => {
                let map = self.texture(rest, true, read);
                if keyword == "norm" || map.as_deref().is_some_and(is_coloured) {
                    material.normal_scale = map_line(rest).strength;
                    material.normal_map = map;
                } else if let Some(heights) = map
                    && material.normal_map.is_none()
                {
                    match normal_from_height(&heights, map_line(rest).strength) {
                        Ok(baked) => {
                            material.normal_scale = 1.0;
                            material.normal_map = Some(Arc::new(baked));
                        }
                        Err(error) => self.warnings.push(error.message().to_owned()),
                    }
                }
            }
            _ => {}
        }
    }

    fn texture(&mut self, rest: &str, linear: bool, read: &mut ReadFile<'_>) -> Option<Arc<Texture>> {
        let map = map_line(rest);
        let key = (rest.to_owned(), linear);
        if let Some(texture) = self.textures.get(&key) {
            return Some(texture.clone());
        }
        let decode = if linear { Texture::from_encoded_linear } else { Texture::from_encoded };
        match read(&map.file).and_then(|bytes| decode(&bytes)) {
            Ok(mut texture) => {
                texture.repeat = map.repeat;
                // why: MTL offsets count from the bottom of the image, and v here grows down from its top
                texture.offset = Vec2::new(map.offset.x, 1.0 - map.repeat.y - map.offset.y);
                if map.clamp {
                    texture.wrap_u = TextureWrap::ClampToEdge;
                    texture.wrap_v = TextureWrap::ClampToEdge;
                }
                let texture = Arc::new(texture);
                self.textures.insert(key, texture.clone());
                Some(texture)
            }
            Err(error) => {
                self.warnings.push(format!("the texture {} is missing: {}", map.file, error.message()));
                None
            }
        }
    }
}

fn set_opacity(material: &mut Material, opacity: f32) {
    material.color.w = opacity;
    material.alpha_mode = if opacity < 1.0 { AlphaMode::Blend } else { AlphaMode::Auto };
}
