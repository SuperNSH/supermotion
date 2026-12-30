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
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let trimmed = bytes.trim_ascii_start();
    let Some(rest) = trimmed.strip_prefix(b"solid") else {
        return false;
    };
    if !rest.first().is_none_or(u8::is_ascii_whitespace) {
        return false;
    }
    let scan = &rest[..rest.len().min(65536)];
    scan.split(|&byte| byte == b'\n').any(|line| {
        let line = line.trim_ascii_start();
        line.starts_with(b"facet") || line.starts_with(b"endsolid")
    })
}

fn binary_facets(bytes: &[u8]) -> Option<&[u8]> {
    let facets = facet_bytes(bytes)?;
    // why: many binary STL headers also start with "solid", so an exact facet count decides first
    if facets.len() + HEADER == bytes.len() || (!facets.is_empty() && !is_ascii(bytes)) { Some(facets) } else { None }
}

pub(crate) fn is_stl(bytes: &[u8]) -> bool {
    binary_facets(bytes).is_some() || is_ascii(bytes)
}

pub(crate) fn load(bytes: &[u8]) -> Result<ModelAsset> {
    let mut mesh = Mesh::default();
    if let Some(facets) = binary_facets(bytes) {
        for facet in facets.as_chunks::<FACET>().0 {
            let number = |at: usize| f32::from_le_bytes([facet[at], facet[at + 1], facet[at + 2], facet[at + 3]]);
            let corners = [12, 24, 36].map(|at| Vec3::new(number(at), number(at + 4), number(at + 8)));
            if corners.iter().any(|corner| !corner.is_finite()) {
                return Err(Error::new("an STL model has a non-finite vertex"));
            }
            push_flat(&mut mesh, corners);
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
                if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                    return Err(Error::new(format!("an STL model has a non-finite vertex on line {}", line + 1)));
                }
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
    if !corners.is_empty() {
        return Err(Error::new(format!("an STL model ends with an unclosed facet of {} corners", corners.len())));
    }
    let name = source.lines().next().and_then(|line| line.trim().strip_prefix("solid")).map(str::trim);
    single_part("an STL model", name.filter(|name| !name.is_empty()), mesh, Material::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binary_triangle(v0: [f32; 3], trailing: &[u8]) -> Vec<u8> {
        let mut bytes = vec![b' '; 80];
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 12]);
        for corner in [v0, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in corner {
                bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&[0; 2]);
        bytes.extend_from_slice(trailing);
        bytes
    }

    #[test]
    fn handles_bom_long_ascii_header_trailing_binary_and_rejects_bad_floats_or_eof() {
        let long_name = "a".repeat(2000);
        let ascii = format!(
            "\u{feff}solid {long_name}\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid\n"
        );
        assert!(is_stl(ascii.as_bytes()));
        assert!(load(ascii.as_bytes()).is_ok());

        let empty_ascii = b"\xEF\xBB\xBFsolid empty\nendsolid empty\n";
        assert!(is_ascii(empty_ascii));

        let padded = binary_triangle([0.0, 0.0, 0.0], b"trailing-meta");
        assert!(is_stl(&padded));
        assert!(load(&padded).is_ok());

        let nan_bin = binary_triangle([f32::NAN, 0.0, 0.0], &[]);
        assert!(load(&nan_bin).err().expect("error").message().contains("non-finite"));

        let nan_ascii =
            b"solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 NaN 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\n";
        assert!(load(nan_ascii).err().expect("error").message().contains("non-finite"));

        let unclosed = b"solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\n";
        assert!(load(unclosed).err().expect("error").message().contains("unclosed facet"));
    }
}
