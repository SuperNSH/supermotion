use std::borrow::Cow;

use draco_core::{DataType, DecodeLimits, DecoderBuffer, MeshDecoder, PointAttribute};
use serde_json::{Value, json};

use crate::error::{Error, Result};

const MAX_ELEMENTS: u64 = 1 << 26;
const MAX_DECODED_BYTES: u64 = 1 << 30;
const MESHOPT_EXTENSIONS: [&str; 2] = ["EXT_meshopt_compression", "KHR_meshopt_compression"];
const DRACO_EXTENSION: &str = "KHR_draco_mesh_compression";
const TRIANGLES: u64 = 4;
const UNSIGNED_INT: u64 = 5125;

pub(crate) fn is_fallback_buffer(buffer: &Value) -> bool {
    MESHOPT_EXTENSIONS.iter().any(|name| {
        buffer.get("extensions").and_then(|extensions| extensions.get(name)?.get("fallback")?.as_bool()) == Some(true)
    })
}

pub(crate) fn unpack<'a>(root: &mut Value, buffers: &mut Vec<Cow<'a, [u8]>>) -> Result<()> {
    let mut unpacker = Unpacker { root, buffers, decoded: 0 };
    unpacker.meshopt_views()?;
    unpacker.draco_primitives()?;
    unpacker.zeroed_accessors()?;
    check_accessors(unpacker.root, unpacker.buffers)
}

struct Unpacker<'a, 'b> {
    root: &'a mut Value,
    buffers: &'a mut Vec<Cow<'b, [u8]>>,
    decoded: u64,
}

impl Unpacker<'_, '_> {
    fn reserve(&mut self, bytes: u64) -> Result<usize> {
        self.decoded = self.decoded.saturating_add(bytes);
        if self.decoded > MAX_DECODED_BYTES {
            return Err(Error::new(format!(
                "a model's compressed buffers decode to more than {} MiB",
                MAX_DECODED_BYTES >> 20
            )));
        }
        Ok(bytes as usize)
    }

    fn meshopt_views(&mut self) -> Result<()> {
        for index in 0..list(self.root, "bufferViews").len() {
            let view = &list(self.root, "bufferViews")[index];
            let Some((name, packed)) =
                MESHOPT_EXTENSIONS.iter().find_map(|name| Some((*name, view.get("extensions")?.get(name)?.clone())))
            else {
                continue;
            };
            let bytes = self
                .meshopt_view(&packed)
                .map_err(|error| Error::new(format!("a model buffer view {index} ({name}): {}", error.message())))?;
            let view = &mut self.root["bufferViews"][index];
            view["buffer"] = json!(self.buffers.len());
            view["byteOffset"] = json!(0);
            view["byteLength"] = json!(bytes.len());
            self.push_buffer(bytes);
        }
        Ok(())
    }

    fn push_buffer(&mut self, bytes: Vec<u8>) {
        push(self.root, "buffers", json!({"byteLength": bytes.len()}));
        self.buffers.push(Cow::Owned(bytes));
    }

    fn meshopt_view(&mut self, packed: &Value) -> Result<Vec<u8>> {
        let (count, stride) = (size(packed, "count")?, size(packed, "byteStride")?);
        if count > MAX_ELEMENTS || !(1..=256).contains(&stride) {
            return Err(Error::new(format!("{count} elements of {stride} bytes are out of range")));
        }
        let mode = packed.get("mode").and_then(Value::as_str).unwrap_or_default();
        let filter = packed.get("filter").and_then(Value::as_str).unwrap_or("NONE");
        if mode != "ATTRIBUTES" && filter != "NONE" {
            return Err(Error::new(format!("mode {mode} takes no filter, not {filter}")));
        }
        let length = self.reserve(count * stride)?;
        let (count, stride) = (count as usize, stride as usize);
        let source = slice(self.buffers, packed)?;
        let failed = |error: meshoptimizer::Error| Error::new(format!("the {mode} data could not be decoded: {error}"));
        match (mode, stride) {
            ("ATTRIBUTES", _) => {
                let mut out = vec![0; length];
                meshoptimizer::decode_vertex_buffer(&mut out, count, stride, source, source.len()).map_err(failed)?;
                match filter {
                    "NONE" => Ok(()),
                    "OCTAHEDRAL" => meshoptimizer::decode_filter_oct(&mut out, count, stride),
                    "QUATERNION" => meshoptimizer::decode_filter_quat(&mut out, count, stride),
                    "EXPONENTIAL" => meshoptimizer::decode_filter_exp(&mut out, count, stride),
                    "COLOR" => meshoptimizer::decode_filter_color(&mut out, count, stride),
                    _ => return Err(Error::new(format!("the filter {filter} is unknown"))),
                }
                .map_err(failed)?;
                Ok(out)
            }
            ("TRIANGLES" | "INDICES", 2 | 4) => {
                let mut indices = vec![0u32; count];
                if mode == "TRIANGLES" {
                    meshoptimizer::decode_index_buffer(&mut indices, count, source, source.len())
                } else {
                    meshoptimizer::decode_index_sequence(&mut indices, count, source, source.len())
                }
                .map_err(failed)?;
                let mut out = Vec::with_capacity(indices.len() * stride);
                if stride == 4 {
                    for &index in &indices {
                        out.extend_from_slice(&index.to_le_bytes());
                    }
                } else {
                    for &index in &indices {
                        out.extend_from_slice(&(index as u16).to_le_bytes());
                    }
                }
                Ok(out)
            }
            _ => Err(Error::new(format!("mode {mode} with a byteStride of {stride} is unknown"))),
        }
    }

    fn draco_primitives(&mut self) -> Result<()> {
        for mesh in 0..list(self.root, "meshes").len() {
            for index in 0..list(&self.root["meshes"][mesh], "primitives").len() {
                let primitive = &self.root["meshes"][mesh]["primitives"][index];
                let Some(packed) = primitive.get("extensions").and_then(|all| all.get(DRACO_EXTENSION)).cloned() else {
                    continue;
                };
                let mut primitive = primitive.clone();
                self.draco_primitive(&mut primitive, &packed).map_err(|error| {
                    Error::new(format!(
                        "a model mesh {mesh} primitive {index} ({DRACO_EXTENSION}): {}",
                        error.message()
                    ))
                })?;
                self.root["meshes"][mesh]["primitives"][index] = primitive;
            }
        }
        Ok(())
    }

    fn draco_primitive(&mut self, primitive: &mut Value, packed: &Value) -> Result<()> {
        let view = list(self.root, "bufferViews")
            .get(size(packed, "bufferView")? as usize)
            .ok_or_else(|| Error::new("its bufferView is missing"))?;
        let source = slice(self.buffers, view)?;
        let limits = DecodeLimits::default()
            .with_max_points(MAX_ELEMENTS)
            .with_max_faces(MAX_ELEMENTS)
            .with_max_decoded_bytes(MAX_DECODED_BYTES - self.decoded);
        let mut mesh = draco_core::Mesh::new();
        MeshDecoder::new()
            .decode(&mut DecoderBuffer::new(source).with_limits(limits), &mut mesh)
            .map_err(|error| Error::new(format!("the data could not be decoded: {error}")))?;
        if mesh.num_faces() == 0 {
            return Err(Error::new("the data holds no triangles"));
        }
        let points = mesh.num_points();
        self.reserve(mesh.num_faces() as u64 * 12)?;
        let indices = mesh.faces().iter().flatten().flat_map(|corner| corner.0.to_le_bytes()).collect();
        let index = primitive.get("indices").and_then(Value::as_u64);
        let accessor = json!({"componentType": UNSIGNED_INT, "type": "SCALAR", "count": mesh.num_faces() * 3});
        primitive["indices"] = json!(self.place_accessor(index, accessor, indices));
        primitive["mode"] = json!(TRIANGLES);
        for (semantic, id) in packed.get("attributes").and_then(Value::as_object).into_iter().flatten() {
            let missing = || Error::new(format!("the attribute {semantic} is missing"));
            let attribute =
                id.as_u64().and_then(|id| mesh.attribute_by_unique_id(u32::try_from(id).ok()?)).ok_or_else(missing)?;
            let index = primitive["attributes"][semantic.as_str()].as_u64();
            let mut accessor = index
                .and_then(|index| list(self.root, "accessors").get(index as usize))
                .cloned()
                .ok_or_else(missing)?;
            let component = size(&accessor, "componentType")?;
            let width = component_bytes(component)?;
            let components = component_count(&accessor)?;
            if components != u64::from(attribute.num_components()) {
                return Err(Error::new(format!(
                    "the attribute {semantic} has {} components where its accessor has {components}",
                    attribute.num_components()
                )));
            }
            self.reserve(points as u64 * width * components)?;
            let bytes = attribute_bytes(attribute, points, component)?;
            if let Some(accessor) = accessor.as_object_mut() {
                accessor.remove("sparse");
                accessor.remove("byteOffset");
            }
            accessor["count"] = json!(points);
            primitive["attributes"][semantic.as_str()] = json!(self.place_accessor(index, accessor, bytes));
        }
        Ok(())
    }

    fn push_view(&mut self, bytes: Vec<u8>) -> usize {
        let view = json!({"buffer": self.buffers.len(), "byteLength": bytes.len()});
        self.push_buffer(bytes);
        push(self.root, "bufferViews", view)
    }

    fn place_accessor(&mut self, index: Option<u64>, mut accessor: Value, bytes: Vec<u8>) -> usize {
        accessor["bufferView"] = json!(self.push_view(bytes));
        let empty = index.map(|index| index as usize).filter(|&index| {
            list(self.root, "accessors").get(index).is_some_and(|old| old.get("bufferView").is_none())
        });
        match empty {
            Some(index) => {
                self.root["accessors"][index] = accessor;
                index
            }
            None => push(self.root, "accessors", accessor),
        }
    }

    fn zeroed_accessors(&mut self) -> Result<()> {
        for index in 0..list(self.root, "accessors").len() {
            let accessor = &list(self.root, "accessors")[index];
            if accessor.get("bufferView").is_none() && accessor.get("sparse").is_none() {
                let count = size(accessor, "count")?.min(MAX_ELEMENTS + 1);
                let length = self.reserve(count * element_bytes(&list(self.root, "accessors")[index])?)?;
                self.root["accessors"][index]["bufferView"] = json!(self.push_view(vec![0; length]));
            }
        }
        Ok(())
    }
}

fn push(root: &mut Value, key: &str, item: Value) -> usize {
    let index = list(root, key).len();
    match root[key].as_array_mut() {
        Some(items) => items.push(item),
        None => root[key] = json!([item]),
    }
    index
}

fn attribute_bytes(attribute: &PointAttribute, points: usize, component: u64) -> Result<Vec<u8>> {
    let failed = |error: draco_core::DracoError| Error::new(format!("an attribute could not be read: {error}"));
    let same = matches!(
        (attribute.data_type(), component),
        (DataType::Int8, 5120)
            | (DataType::Uint8, 5121)
            | (DataType::Int16, 5122)
            | (DataType::Uint16, 5123)
            | (DataType::Uint32, UNSIGNED_INT)
            | (DataType::Float32, 5126)
    );
    if same {
        return attribute.read_packed_bytes(points).map_err(failed);
    }
    let values = attribute.read_f32s(points, usize::from(attribute.num_components()));
    Ok(match component {
        5120 => values.iter().flat_map(|&value| (value as i8).to_le_bytes()).collect(),
        5121 => values.iter().flat_map(|&value| (value as u8).to_le_bytes()).collect(),
        5122 => values.iter().flat_map(|&value| (value as i16).to_le_bytes()).collect(),
        5123 => values.iter().flat_map(|&value| (value as u16).to_le_bytes()).collect(),
        UNSIGNED_INT => values.iter().flat_map(|&value| (value as u32).to_le_bytes()).collect(),
        _ => values.iter().flat_map(|value| value.to_le_bytes()).collect(),
    })
}

fn check_accessors(root: &Value, buffers: &[Cow<'_, [u8]>]) -> Result<()> {
    for (index, accessor) in list(root, "accessors").iter().enumerate() {
        check_accessor(root, buffers, accessor)
            .map_err(|error| Error::new(format!("a model accessor {index}: {}", error.message())))?;
    }
    Ok(())
}

fn check_accessor(root: &Value, buffers: &[Cow<'_, [u8]>], accessor: &Value) -> Result<()> {
    let count = size(accessor, "count")?;
    if count > MAX_ELEMENTS {
        return Err(Error::new(format!("{count} elements are more than {MAX_ELEMENTS}")));
    }
    let element = element_bytes(accessor)?;
    if accessor.get("bufferView").is_some() {
        view_elements(root, buffers, accessor, element, count)?;
    }
    let Some(sparse) = accessor.get("sparse") else { return Ok(()) };
    let changed = size(sparse, "count")?;
    if changed == 0 {
        return Err(Error::new("it has 0 sparse values"));
    }
    if changed > count {
        return Err(Error::new(format!("{changed} sparse values are more than its {count} elements")));
    }
    let (indices, values) = (&sparse["indices"], &sparse["values"]);
    view_elements(root, buffers, values, element, changed)?;
    let width = component_bytes(size(indices, "componentType")?)?;
    let bytes = view_elements(root, buffers, indices, width, changed)?;
    let mut next = 0;
    for index in bytes.chunks(width as usize).take(changed as usize) {
        let index = index.iter().rev().fold(0, |value, &byte| value << 8 | u64::from(byte));
        // why: glTF requires increasing sparse indices, and the gltf crate drops every value after one that is not
        if index < next || index >= count {
            return Err(Error::new(format!("the sparse index {index} is out of order or past its {count} elements")));
        }
        next = index + 1;
    }
    Ok(())
}

fn view_elements<'a>(
    root: &Value,
    buffers: &'a [Cow<'_, [u8]>],
    holder: &Value,
    element: u64,
    count: u64,
) -> Result<&'a [u8]> {
    let view = list(root, "bufferViews")
        .get(size(holder, "bufferView")? as usize)
        .ok_or_else(|| Error::new("its bufferView is missing"))?;
    let bytes = slice(buffers, view)?;
    let stride = view.get("byteStride").and_then(Value::as_u64).unwrap_or(element);
    if stride < element {
        return Err(Error::new(format!("a byteStride of {stride} is smaller than its {element} byte elements")));
    }
    let offset = optional_size(holder, "byteOffset")?;
    let end = count.checked_sub(1).and_then(|last| last.checked_mul(stride)?.checked_add(offset)?.checked_add(element));
    if count > 0 && end.is_none_or(|end| end > bytes.len() as u64) {
        return Err(Error::new(format!("{count} elements run past the end of its buffer view")));
    }
    Ok(bytes.get(offset as usize..).unwrap_or_default())
}

fn slice<'a>(buffers: &'a [Cow<'_, [u8]>], view: &Value) -> Result<&'a [u8]> {
    let buffer = size(view, "buffer")?;
    let bytes = buffers.get(buffer as usize).ok_or_else(|| Error::new(format!("the buffer {buffer} is missing")))?;
    let (start, length) = (optional_size(view, "byteOffset")?, size(view, "byteLength")?);
    start
        .checked_add(length)
        .and_then(|end| bytes.get(start as usize..end as usize))
        .ok_or_else(|| Error::new(format!("{length} bytes at {start} run past the end of the buffer {buffer}")))
}

fn element_bytes(accessor: &Value) -> Result<u64> {
    let width = component_bytes(size(accessor, "componentType")?)?;
    // why: glTF 2.0 pads each column of MAT2 and MAT3 accessors to a 4-byte boundary
    match accessor.get("type").and_then(Value::as_str).unwrap_or_default() {
        "MAT2" => Ok(2 * (2 * width).next_multiple_of(4)),
        "MAT3" => Ok(3 * (3 * width).next_multiple_of(4)),
        _ => Ok(width * component_count(accessor)?),
    }
}

fn component_bytes(component: u64) -> Result<u64> {
    match component {
        5120 | 5121 => Ok(1),
        5122 | 5123 => Ok(2),
        UNSIGNED_INT | 5126 => Ok(4),
        _ => Err(Error::new(format!("the componentType {component} is unknown"))),
    }
}

fn component_count(accessor: &Value) -> Result<u64> {
    match accessor.get("type").and_then(Value::as_str).unwrap_or_default() {
        "SCALAR" => Ok(1),
        "VEC2" => Ok(2),
        "VEC3" => Ok(3),
        "VEC4" | "MAT2" => Ok(4),
        "MAT3" => Ok(9),
        "MAT4" => Ok(16),
        other => Err(Error::new(format!("the type {other:?} is unknown"))),
    }
}

pub(crate) fn list<'a>(holder: &'a Value, key: &str) -> &'a [Value] {
    holder.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn size(holder: &Value, key: &str) -> Result<u64> {
    holder.get(key).and_then(Value::as_u64).ok_or_else(|| Error::new(format!("{key} must be a whole number")))
}

fn optional_size(holder: &Value, key: &str) -> Result<u64> {
    if holder.get(key).is_none() { Ok(0) } else { size(holder, key) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mat2_and_mat3_element_bytes_follow_gltf_4_byte_column_alignment() {
        assert_eq!(element_bytes(&json!({"componentType": 5121, "type": "MAT2"})).unwrap(), 8);
        assert_eq!(element_bytes(&json!({"componentType": 5123, "type": "MAT2"})).unwrap(), 8);
        assert_eq!(element_bytes(&json!({"componentType": 5126, "type": "MAT2"})).unwrap(), 16);
        assert_eq!(element_bytes(&json!({"componentType": 5121, "type": "MAT3"})).unwrap(), 12);
        assert_eq!(element_bytes(&json!({"componentType": 5123, "type": "MAT3"})).unwrap(), 24);
        assert_eq!(element_bytes(&json!({"componentType": 5126, "type": "MAT3"})).unwrap(), 36);
        assert_eq!(element_bytes(&json!({"componentType": 5121, "type": "MAT4"})).unwrap(), 16);

        let too_small = json!({
            "buffers": [{"byteLength": 18}],
            "bufferViews": [{"buffer": 0, "byteLength": 18}],
            "accessors": [{"bufferView": 0, "componentType": 5123, "type": "MAT3", "count": 1}]
        });
        assert!(check_accessors(&too_small, &[Cow::Borrowed(&[0u8; 18])]).is_err());

        let aligned = json!({
            "buffers": [{"byteLength": 24}],
            "bufferViews": [{"buffer": 0, "byteLength": 24}],
            "accessors": [{"bufferView": 0, "componentType": 5123, "type": "MAT3", "count": 1}]
        });
        assert!(check_accessors(&aligned, &[Cow::Borrowed(&[0u8; 24])]).is_ok());
    }
}
