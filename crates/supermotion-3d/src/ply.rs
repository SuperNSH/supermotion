use glam::{Vec2, Vec3};

use crate::error::{Error, Result};
use crate::gltf_model::ReadFile;
use crate::mesh_files::{single_part, smooth_normals, text, triangulate, vertex_color};
use crate::model::ModelAsset;
use crate::scene::{Material, Mesh, Texture};

pub(crate) fn is_ply(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    bytes.starts_with(b"ply\n") || bytes.starts_with(b"ply\r")
}

#[derive(Clone, Copy, PartialEq)]
enum Encoding {
    Ascii,
    Little,
    Big,
}

#[derive(Clone, Copy)]
enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Scalar {
    fn named(name: &str) -> Result<Self> {
        Ok(match name {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            other => return Err(Error::new(format!("a PLY model has the unknown type {other:?}"))),
        })
    }

    fn full_scale(self) -> f64 {
        match self {
            Self::I8 => f64::from(i8::MAX),
            Self::U8 => f64::from(u8::MAX),
            Self::I16 => f64::from(i16::MAX),
            Self::U16 => f64::from(u16::MAX),
            Self::I32 => f64::from(i32::MAX),
            Self::U32 => f64::from(u32::MAX),
            Self::F32 | Self::F64 => 1.0,
        }
    }
}

struct Property {
    name: String,
    count: Option<Scalar>,
    scalar: Scalar,
}

struct Element {
    name: String,
    rows: usize,
    properties: Vec<Property>,
}

struct Header {
    encoding: Encoding,
    elements: Vec<Element>,
    texture: Option<String>,
    body: usize,
}

fn header(bytes: &[u8]) -> Result<Header> {
    let mut encoding = None;
    let mut elements: Vec<Element> = Vec::new();
    let mut texture = None;
    let mut at = 0;
    loop {
        let rest = &bytes[at..];
        let end = rest.iter().position(|byte| *byte == b'\n').ok_or_else(|| Error::new("a PLY header has no end"))?;
        at += end + 1;
        let line = text(&rest[..end]);
        let line = line.trim();
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["end_header"] => break,
            ["format", name, ..] => {
                encoding = Some(match *name {
                    "ascii" => Encoding::Ascii,
                    "binary_little_endian" => Encoding::Little,
                    "binary_big_endian" => Encoding::Big,
                    other => return Err(Error::new(format!("a PLY model has the unknown format {other:?}"))),
                });
            }
            ["comment", "TextureFile", ..] => {
                texture = line.split_once("TextureFile").map(|(_, name)| name.trim().to_owned());
            }
            ["element", name, rows] => {
                let rows = rows.parse().map_err(|_| Error::new(format!("a PLY element {name} has no row count")))?;
                elements.push(Element { name: (*name).to_owned(), rows, properties: Vec::new() });
            }
            ["property", kind @ .., name] => {
                let (count, scalar) = match kind {
                    ["list", count, scalar] => (Some(Scalar::named(count)?), Scalar::named(scalar)?),
                    [scalar] => (None, Scalar::named(scalar)?),
                    _ => return Err(Error::new(format!("a PLY header has the broken line {line:?}"))),
                };
                let element = elements.last_mut().ok_or_else(|| Error::new("a PLY property has no element"))?;
                element.properties.push(Property { name: (*name).to_owned(), count, scalar });
            }
            _ => {}
        }
    }
    let encoding = encoding.ok_or_else(|| Error::new("a PLY header names no format"))?;
    Ok(Header { encoding, elements, texture, body: at })
}

struct Body<'a> {
    bytes: &'a [u8],
    encoding: Encoding,
}

impl Body<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (head, rest) = self.bytes.split_first_chunk::<N>().ok_or_else(|| Error::new("a PLY model ends early"))?;
        self.bytes = rest;
        let mut head = *head;
        if self.encoding == Encoding::Big {
            head.reverse();
        }
        Ok(head)
    }

    fn number(&mut self, scalar: Scalar) -> Result<f64> {
        let value = if self.encoding == Encoding::Ascii {
            let word = self.bytes.trim_ascii_start();
            let end = word.iter().position(u8::is_ascii_whitespace).unwrap_or(word.len());
            let (word, rest) = word.split_at(end);
            self.bytes = rest;
            let number = std::str::from_utf8(word).ok().and_then(|word| word.parse::<f64>().ok());
            number.ok_or_else(|| Error::new("a PLY model ends early or has a word where a number is needed"))?
        } else {
            match scalar {
                Scalar::I8 => f64::from(i8::from_le_bytes(self.take()?)),
                Scalar::U8 => f64::from(u8::from_le_bytes(self.take()?)),
                Scalar::I16 => f64::from(i16::from_le_bytes(self.take()?)),
                Scalar::U16 => f64::from(u16::from_le_bytes(self.take()?)),
                Scalar::I32 => f64::from(i32::from_le_bytes(self.take()?)),
                Scalar::U32 => f64::from(u32::from_le_bytes(self.take()?)),
                Scalar::F32 => f64::from(f32::from_le_bytes(self.take()?)),
                Scalar::F64 => f64::from_le_bytes(self.take()?),
            }
        };
        if !value.is_finite() {
            return Err(Error::new("a PLY model has a non-finite number"));
        }
        Ok(value)
    }

    fn list(&mut self, count: Scalar, scalar: Scalar) -> Result<Vec<f64>> {
        let count = self.number(count)?;
        if !(count >= 0.0 && count <= self.bytes.len() as f64) {
            return Err(Error::new(format!("a PLY list has {count} entries, more than the file holds")));
        }
        (0..count as usize).map(|_| self.number(scalar)).collect()
    }
}

const POSITION: [&str; 3] = ["x", "y", "z"];
const NORMAL: [&str; 3] = ["nx", "ny", "nz"];
const COLOR: [&str; 4] = ["red", "green", "blue", "alpha"];
const UV: [[&str; 2]; 4] = [["s", "t"], ["u", "v"], ["texture_u", "texture_v"], ["texture_s", "texture_t"]];

fn read_vertices(element: &Element, body: &mut Body<'_>, mesh: &mut Mesh) -> Result<()> {
    if element.properties.is_empty() {
        return Err(Error::new("a PLY model has vertices without properties"));
    }
    let find = |name: &str| element.properties.iter().position(|property| property.name == name);
    let position = POSITION.map(find);
    let normal = NORMAL.map(find);
    let color = COLOR.map(find);
    let uv = UV.iter().map(|names| names.map(find)).find(|found| found.iter().all(Option::is_some));
    let [Some(x), Some(y), Some(z)] = position else {
        return Err(Error::new("a PLY model has vertices without x, y and z"));
    };
    let mut row = vec![0.0; element.properties.len()];
    for _ in 0..element.rows {
        for (value, property) in row.iter_mut().zip(&element.properties) {
            *value = match property.count {
                Some(count) => {
                    body.list(count, property.scalar)?;
                    0.0
                }
                None => body.number(property.scalar)?,
            };
        }
        let at = |index: usize| row[index] as f32;
        let pos = Vec3::new(at(x), at(y), at(z));
        if !pos.is_finite() {
            return Err(Error::new("a PLY model has a non-finite vertex"));
        }
        mesh.positions.push(pos);
        if let [Some(x), Some(y), Some(z)] = normal {
            let norm = Vec3::new(at(x), at(y), at(z));
            if !norm.is_finite() {
                return Err(Error::new("a PLY model has a non-finite normal"));
            }
            mesh.normals.push(norm.normalize_or(Vec3::Y));
        }
        if let [Some(red), Some(green), Some(blue), alpha] = color {
            let channel = |index: usize| (row[index] / element.properties[index].scalar.full_scale()) as f32;
            let channels = [channel(red), channel(green), channel(blue), alpha.map_or(1.0, channel)];
            if !channels.iter().all(|c| c.is_finite()) {
                return Err(Error::new("a PLY model has a non-finite vertex color"));
            }
            mesh.colors.push(vertex_color(channels));
        }
        if let Some([Some(u), Some(v)]) = uv {
            let uv = Vec2::new(at(u), 1.0 - at(v));
            if !uv.is_finite() {
                return Err(Error::new("a PLY model has a non-finite UV"));
            }
            mesh.uvs.push(uv);
        }
    }
    Ok(())
}

fn read_faces(element: &Element, body: &mut Body<'_>, faces: &mut Vec<Vec<f64>>) -> Result<()> {
    let rows = if element.properties.is_empty() { 0 } else { element.rows };
    for _ in 0..rows {
        for property in &element.properties {
            let Some(count) = property.count else {
                body.number(property.scalar)?;
                continue;
            };
            let list = body.list(count, property.scalar)?;
            if matches!(property.name.as_str(), "vertex_indices" | "vertex_index") {
                faces.push(list);
            }
        }
    }
    Ok(())
}

pub(crate) fn load(bytes: &[u8], read: &mut ReadFile<'_>) -> Result<ModelAsset> {
    let Header { encoding, elements, texture, body } = header(bytes)?;
    let mut body = Body { bytes: &bytes[body..], encoding };
    let mut mesh = Mesh::default();
    let mut faces = Vec::new();
    for element in &elements {
        match element.name.as_str() {
            "vertex" => read_vertices(element, &mut body, &mut mesh)?,
            "face" => read_faces(element, &mut body, &mut faces)?,
            _ => {
                for property in
                    element.properties.iter().cycle().take(element.properties.len().saturating_mul(element.rows))
                {
                    match property.count {
                        Some(count) => drop(body.list(count, property.scalar)?),
                        None => drop(body.number(property.scalar)?),
                    }
                }
            }
        }
    }
    let mut triangles = Vec::new();
    let vertices = mesh.positions.len();
    for list in faces {
        if let Some(index) =
            list.iter().find(|&&index| !(index >= 0.0 && index < vertices as f64 && index.fract() == 0.0))
        {
            return Err(Error::new(format!("a PLY face names vertex {index} of {vertices}")));
        }
        if list.len() < 3 {
            continue;
        }
        let corners: Vec<Vec3> = list.iter().map(|&index| mesh.positions[index as usize]).collect();
        triangles.clear();
        triangulate(&corners, &mut triangles);
        mesh.indices.extend(triangles.iter().flatten().map(|&corner| list[corner] as u32));
    }
    if mesh.normals.is_empty() {
        mesh.normals = smooth_normals(&mesh.positions, &mesh.indices);
    }
    let mut material = Material::default();
    if let Some(name) = texture.filter(|_| !mesh.uvs.is_empty()) {
        material.texture = Some(std::sync::Arc::new(Texture::from_encoded(&read(&name)?)?));
    }
    single_part("a PLY model", None, mesh, material)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ply_handles_bom_face_before_vertex_and_rejects_non_finite() {
        let bom_face_first = "\u{feff}ply\nformat ascii 1.0\nelement face 1\nproperty list uchar int vertex_indices\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nend_header\n3 0 1 2\n0 0 0\n1 0 0\n0 1 0\n";
        assert!(is_ply(bom_face_first.as_bytes()));
        let asset = load(bom_face_first.as_bytes(), &mut |_| unreachable!()).expect("face before vertex loads");
        let parts = asset.evaluate(None, 0.0, false).expect("evaluates");
        assert_eq!(parts[0].mesh.indices, [0, 1, 2]);

        let nan_ply = "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 NaN 0\n1 0 0\n0 1 0\n3 0 1 2\n";
        assert!(
            load(nan_ply.as_bytes(), &mut |_| unreachable!()).err().expect("error").message().contains("non-finite")
        );
    }
}
