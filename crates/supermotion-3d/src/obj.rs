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

fn is_directive(line: &[u8], keyword: &[u8]) -> bool {
    line.strip_prefix(keyword).is_some_and(|rest| rest.first().is_some_and(|&byte| byte == b' ' || byte == b'\t'))
}

fn is_face_directive(line: &[u8]) -> bool {
    let Some(rest) = line.strip_prefix(b"f") else {
        return false;
    };
    if !rest.first().is_some_and(|&byte| byte == b' ' || byte == b'\t') {
        return false;
    }
    rest.trim_ascii_start().first().is_some_and(|&byte| byte.is_ascii_digit() || byte == b'-')
}

pub(crate) fn is_obj(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut non_comment_lines = 0usize;
    let mut seen_grouping = false;
    for raw in bytes.split(|byte| *byte == b'\n') {
        if raw.contains(&0) {
            return false;
        }
        let line = raw.trim_ascii_start();
        if line.is_empty() || line.starts_with(b"#") {
            continue;
        }
        if is_directive(line, b"v")
            || is_directive(line, b"vt")
            || is_directive(line, b"vn")
            || is_directive(line, b"mtllib")
            || is_directive(line, b"usemtl")
            || is_face_directive(line)
        {
            return true;
        }
        if is_directive(line, b"o") || is_directive(line, b"g") {
            seen_grouping = true;
        }
        non_comment_lines += 1;
        if non_comment_lines >= LEADING_LINES {
            return seen_grouping;
        }
    }
    seen_grouping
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
    group_name: Option<Arc<str>>,
    material: Option<Arc<str>>,
    corners: Vec<Corner>,
}

#[derive(Default)]
struct Source {
    positions: Vec<Vec3>,
    colors: Vec<Vec4>,
    has_colors: bool,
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
        let colored = self.has_colors;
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

fn parse_vertex(words: &[&str]) -> Option<(Vec3, Option<Vec4>)> {
    let scaled = |x: f32, y: f32, z: f32, w: f32| -> Option<Vec3> {
        if w == 0.0 {
            return None;
        }
        let pos = Vec3::new(x / w, y / w, z / w);
        pos.is_finite().then_some(pos)
    };
    match words.len() {
        3 => Some((Vec3::from_array(numbers::<3>(words)?), None)),
        4 => {
            let [x, y, z, w] = numbers::<4>(words)?;
            Some((scaled(x, y, z, w)?, None))
        }
        6 => {
            let [x, y, z, r, g, b] = numbers::<6>(words)?;
            Some((Vec3::new(x, y, z), Some(vertex_color([r, g, b, 1.0]))))
        }
        7 => {
            let [x, y, z, w, r, g, b] = numbers::<7>(words)?;
            Some((scaled(x, y, z, w)?, Some(vertex_color([r, g, b, 1.0]))))
        }
        _ => None,
    }
}

type GroupKey = (Option<Arc<str>>, Option<Arc<str>>, Option<Arc<str>>);

pub(crate) fn load(bytes: &[u8], read: &mut ReadFile<'_>) -> Result<ModelAsset> {
    let mut source = Source::default();
    let mut library = Library::default();
    let mut object: Option<Arc<str>> = None;
    let mut group_name: Option<Arc<str>> = None;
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
                let (pos, color) = parse_vertex(&words).ok_or_else(broken)?;
                source.positions.push(pos);
                if let Some(color) = color {
                    if !source.has_colors {
                        source.colors.resize(source.positions.len() - 1, Vec4::ONE);
                        source.has_colors = true;
                    }
                    source.colors.push(color);
                } else if source.has_colors {
                    source.colors.push(Vec4::ONE);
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
                    *group_indexes.entry((object.clone(), group_name.clone(), material.clone())).or_insert_with(|| {
                        let (object, group_name, material) = (object.clone(), group_name.clone(), material.clone());
                        source.groups.push(Group { object, group_name, material, corners: Vec::new() });
                        source.groups.len() - 1
                    })
                });
                source.face(&words, smoothing, index).ok_or_else(broken)?;
            }
            "o" => {
                object = (!rest.is_empty()).then(|| Arc::from(rest));
                group_name = None;
                group = None;
            }
            "g" => {
                group_name = (!rest.is_empty()).then(|| Arc::from(rest));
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
    for Group { object, group_name, material, corners } in &source.groups {
        let mesh = source.mesh(corners);
        mesh.check()?;
        let (node, mesh_name) = match (object, group_name) {
            (Some(object), group_name) => (Some(object.clone()), group_name.clone()),
            (None, Some(group_name)) => (Some(group_name.clone()), None),
            (None, None) => (None, None),
        };
        let names = PartNames { material: material.clone(), node, mesh: mesh_name };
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
    textures: FxHashMap<(String, String, bool), Arc<Texture>>,
    warnings: Vec<String>,
}

#[derive(Default)]
struct Entry {
    material: Material,
    name: String,
    roughness_file: Option<String>,
    color_file: Option<String>,
    alpha_map_rest: Option<String>,
    metalness_file: Option<String>,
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
    let file = strip_quotes(rest);
    map.file = file.replace('\\', "/");
    map
}

fn strip_quotes(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| text.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(text)
}

fn split_quoted(rest: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in rest.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
                quote = Some(ch);
            }
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn resolve_mtl_path(mtl_dir: Option<&str>, file: &str) -> String {
    let Some(dir) = mtl_dir.filter(|dir| !dir.is_empty()) else {
        return file.to_owned();
    };
    if file.starts_with('/') {
        return file.to_owned();
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in dir.split('/').chain(file.split('/')) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|&prev| prev != "..") => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn is_coloured(texture: &Texture) -> bool {
    if let Some(raw) = &texture.raw_rgba8 {
        return raw.as_chunks::<4>().0.iter().any(|&[r, g, b, _]| r.abs_diff(b) > 5 || g.abs_diff(b) > 5);
    }
    texture.texels().iter().any(|texel| (texel.x - texel.z).abs() > 0.02 || (texel.y - texel.z).abs() > 0.02)
}

impl Library {
    fn read(&mut self, rest: &str, read: &mut ReadFile<'_>) {
        let rest = rest.trim();
        if rest.is_empty() {
            return;
        }
        if rest.contains('"') || rest.contains('\'') {
            for name in split_quoted(rest) {
                self.read_one(&name, read);
            }
            return;
        }
        if !rest.chars().any(char::is_whitespace) {
            self.read_one(rest, read);
            return;
        }
        let normalized = rest.replace('\\', "/");
        match read(&normalized) {
            Ok(bytes) => self.parse_mtl(&normalized, &bytes, read),
            Err(full_err) => {
                let mut loaded = Vec::new();
                let mut missing = Vec::new();
                for name in rest.split_whitespace() {
                    let norm = name.replace('\\', "/");
                    match read(&norm) {
                        Ok(bytes) => loaded.push((norm, bytes)),
                        Err(error) => missing.push((name, error)),
                    }
                }
                if loaded.is_empty() {
                    self.warnings.push(format!("materials of {rest} are missing: {}", full_err.message()));
                } else {
                    for (norm, bytes) in loaded {
                        self.parse_mtl(&norm, &bytes, read);
                    }
                    for (name, error) in missing {
                        self.warnings.push(format!("materials of {name} are missing: {}", error.message()));
                    }
                }
            }
        }
    }

    fn read_one(&mut self, name: &str, read: &mut ReadFile<'_>) {
        let normalized = name.replace('\\', "/");
        match read(&normalized) {
            Ok(bytes) => self.parse_mtl(&normalized, &bytes, read),
            Err(error) => self.warnings.push(format!("materials of {name} are missing: {}", error.message())),
        }
    }

    fn parse_mtl(&mut self, mtl_path: &str, bytes: &[u8], read: &mut ReadFile<'_>) {
        let mtl_dir = mtl_path.rsplit_once('/').map(|(dir, _)| dir).filter(|dir| !dir.is_empty());
        let mut entry: Option<Entry> = None;
        for (_, line) in joined_lines(&text(bytes)) {
            let line = line.split('#').next().unwrap_or("").trim();
            let (keyword, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            if keyword == "newmtl" {
                self.store(entry.take(), mtl_dir, read);
                entry = Some(Entry { name: rest.trim().to_owned(), ..Entry::default() });
            } else if let Some(entry) = &mut entry {
                self.apply(entry, keyword, rest.trim(), mtl_dir, read);
            }
        }
        self.store(entry, mtl_dir, read);
    }

    fn store(&mut self, entry: Option<Entry>, mtl_dir: Option<&str>, read: &mut ReadFile<'_>) {
        let Some(mut entry) = entry else {
            return;
        };
        if let Some(rest) = entry.alpha_map_rest.take() {
            let resolved = resolve_mtl_path(mtl_dir, &map_line(&rest).file);
            if entry.color_file.as_deref() == Some(resolved.as_str()) {
                entry.material.alpha_mode = AlphaMode::Blend;
            } else if let Some(alpha_tex) = self.texture(mtl_dir, &rest, true, read) {
                entry.material.set_alpha_map(Some(alpha_tex));
            }
        }
        if let Some(metal_file) = entry.metalness_file.take() {
            if entry.roughness_file.as_deref() == Some(metal_file.as_str()) {
                entry.material.metalness = 1.0;
                entry.material.metalness_from_roughness = true;
            } else {
                self.warnings.push(format!("material {:?} ignores map_Pm", entry.name));
            }
        }
        self.materials.insert(entry.name, entry.material);
    }

    fn apply(&mut self, entry: &mut Entry, keyword: &str, rest: &str, mtl_dir: Option<&str>, read: &mut ReadFile<'_>) {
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
            "d" => {
                let factor = if words.first() == Some(&"-halo") {
                    numbers::<1>(words.get(1..).unwrap_or(&[])).map(|[n]| n)
                } else {
                    number
                };
                set_opacity(material, factor.unwrap_or(1.0).clamp(0.0, 1.0));
            }
            "Tr" => set_opacity(material, 1.0 - unit(0.0)),
            "Pr" => material.roughness = unit(1.0).max(0.04),
            "Pm" => material.metalness = unit(0.0),
            "Pc" => material.clearcoat = unit(0.0),
            "Pcr" => material.clearcoat_roughness = unit(0.0),
            "Ps" => material.sheen = unit(0.0),
            "map_Kd" => {
                entry.color_file = Some(resolve_mtl_path(mtl_dir, &map_line(rest).file));
                material.texture = self.texture(mtl_dir, rest, false, read);
            }
            "map_Ke" => {
                material.emissive_map = self.texture(mtl_dir, rest, false, read);
                if material.emissive_map.is_some() && material.emissive == Vec3::ZERO {
                    material.emissive = Vec3::ONE;
                }
            }
            "map_d" => {
                entry.alpha_map_rest = Some(rest.to_owned());
            }
            "map_Pr" => {
                entry.roughness_file = Some(resolve_mtl_path(mtl_dir, &map_line(rest).file));
                material.roughness = 1.0;
                material.roughness_map = self.texture(mtl_dir, rest, true, read);
            }
            "map_Pm" => {
                entry.metalness_file = Some(resolve_mtl_path(mtl_dir, &map_line(rest).file));
            }
            "norm" | "map_Bump" | "map_bump" | "bump" => {
                let map = self.texture(mtl_dir, rest, true, read);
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

    fn texture(
        &mut self,
        mtl_dir: Option<&str>,
        rest: &str,
        linear: bool,
        read: &mut ReadFile<'_>,
    ) -> Option<Arc<Texture>> {
        let map = map_line(rest);
        let resolved = resolve_mtl_path(mtl_dir, &map.file);
        let key = (resolved.clone(), rest.to_owned(), linear);
        if let Some(texture) = self.textures.get(&key) {
            return Some(texture.clone());
        }
        let decode = if linear { Texture::from_encoded_linear } else { Texture::from_encoded };
        let loaded = match read(&resolved) {
            Ok(bytes) => Ok(bytes),
            Err(err) if resolved != map.file => read(&map.file).map_err(|_| err),
            Err(err) => Err(err),
        };
        match loaded.and_then(|bytes| decode(&bytes)) {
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
                self.warnings.push(format!("the texture {} is missing: {}", resolved, error.message()));
                None
            }
        }
    }
}

fn set_opacity(material: &mut Material, opacity: f32) {
    material.color.w = opacity;
    material.alpha_mode = if opacity < 1.0 { AlphaMode::Blend } else { AlphaMode::Auto };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_1x1(rgba: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&rgba).unwrap();
        out
    }

    #[test]
    fn is_obj_recognizes_long_headers_bom_and_non_v_directives() {
        let mut big = String::new();
        for i in 0..5000 {
            big.push_str(&format!("# comment line {i}\n"));
        }
        big.push_str("v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
        assert!(is_obj(big.as_bytes()));
        assert!(is_obj(b"\xEF\xBB\xBFmtllib a.mtl\n"));
        assert!(is_obj(b"vt 0 0\n"));
        assert!(!is_obj(b"neither"));
    }

    #[test]
    fn obj_handles_multi_mtllib_quoted_relative_maps_halo_order_groups_w_and_partial_colors() {
        let obj = "\
mtllib mats/a.mtl mats/b.mtl
v 0 0 0 1 0 0
v 2 0 0 2
v 0 2 0 2 0 1 0
vt 0 0
vt 1 0
vt 0 1
o Car
g Wheel
usemtl M1
f 1/1 2/2 3/3
g Door
usemtl M2
f 1/1 2/2 3/3
";
        let mtl_a = "\
newmtl M1
map_d \"tex/albedo.png\"
map_Kd \"tex/albedo.png\"
map_Pm orm.png
map_Pr orm.png
d -halo 0.5
";
        let mtl_b = "\
newmtl M2
map_d mask.png
";
        let white = png_1x1([255, 255, 255, 255]);
        let asset = load(obj.as_bytes(), &mut |path| match path {
            "mats/a.mtl" => Ok(mtl_a.as_bytes().to_vec()),
            "mats/b.mtl" => Ok(mtl_b.as_bytes().to_vec()),
            "mats/tex/albedo.png" | "mats/orm.png" | "mats/mask.png" => Ok(white.clone()),
            other => Err(Error::new(format!("missing {other}"))),
        })
        .expect("loads");
        assert!(asset.warnings().is_empty(), "{:?}", asset.warnings());
        let parts = asset.evaluate(None, 0.0, false).expect("evaluates");
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].names.node.as_deref(), Some("Car"));
        assert_eq!(parts[0].names.mesh.as_deref(), Some("Wheel"));
        assert_eq!(parts[1].names.node.as_deref(), Some("Car"));
        assert_eq!(parts[1].names.mesh.as_deref(), Some("Door"));

        assert_eq!(parts[0].mesh.positions[1], Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(parts[0].mesh.positions[2], Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(parts[0].mesh.colors.len(), 3);
        assert_eq!(parts[0].mesh.colors[1], Vec4::ONE);
        assert!(parts[0].mesh.colors[2].y > 0.9);

        let m1 = &parts[0].material;
        assert_eq!(m1.color.w, 0.5);
        assert_eq!(m1.alpha_mode, AlphaMode::Blend);
        assert!(m1.metalness_from_roughness);
        assert_eq!(m1.metalness, 1.0);
        assert!(m1.texture.is_some());

        let m2 = &parts[1].material;
        assert!(m2.alpha_map().is_some());
    }
}
