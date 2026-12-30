use std::borrow::Cow;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use glam::{Vec2, Vec3, Vec4};

use crate::error::{Error, Result};
use crate::gltf_model::{self, ReadFile};
use crate::json::PartNames;
use crate::model::{Look, ModelAsset, face_normal};
use crate::scene::{Material, Mesh, srgb_to_linear};
use crate::{obj, ply, stl};

const EAR_CLIPPED_CORNERS: usize = 128;
const CONVERT_OPT_IN_ENV: &str = "SUPERMOTION_CONVERT_ASSETS";
const CONVERT_CACHE_ENV: &str = "SUPERMOTION_ASSET_CACHE_DIR";
const CACHE_KEY_VERSION: &[u8] = b"supermotion-asset-convert-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExternalFormat {
    Blend,
    Fbx,
    Usdz,
    Dae,
}

impl ExternalFormat {
    pub(crate) fn ext(self) -> &'static str {
        match self {
            Self::Blend => "blend",
            Self::Fbx => "fbx",
            Self::Usdz => "usdz",
            Self::Dae => "dae",
        }
    }

    pub(crate) fn tool(self) -> &'static str {
        match self {
            Self::Blend | Self::Usdz => "blender",
            Self::Fbx | Self::Dae => "assimp",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ConvertOptions {
    pub(crate) enabled: bool,
    pub(crate) cache_dir: Option<PathBuf>,
    pub(crate) path_env: Option<OsString>,
}

impl ConvertOptions {
    pub(crate) fn from_env() -> Self {
        let enabled = std::env::var(CONVERT_OPT_IN_ENV)
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);
        let cache_dir = std::env::var_os(CONVERT_CACHE_ENV).filter(|s| !s.is_empty()).map(PathBuf::from);
        let path_env = std::env::var_os("PATH");
        Self { enabled, cache_dir, path_env }
    }

    fn resolved_cache_dir(&self) -> PathBuf {
        if let Some(dir) = &self.cache_dir {
            return dir.clone();
        }
        if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|s| !s.is_empty()) {
            return PathBuf::from(xdg).join("supermotion").join("assets");
        }
        #[cfg(target_os = "macos")]
        if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
            return PathBuf::from(home).join("Library/Caches/supermotion/assets");
        }
        #[cfg(target_os = "windows")]
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|s| !s.is_empty()) {
            return PathBuf::from(local).join("supermotion").join("assets");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
            return PathBuf::from(home).join(".cache/supermotion/assets");
        }
        std::env::temp_dir().join("supermotion-asset-cache")
    }
}

pub fn load_model_asset_with(bytes: &[u8], read: &mut ReadFile<'_>) -> Result<ModelAsset> {
    load_model_asset_with_options(bytes, read, &ConvertOptions::from_env())
}

pub(crate) fn load_model_asset_with_options(
    bytes: &[u8],
    read: &mut ReadFile<'_>,
    options: &ConvertOptions,
) -> Result<ModelAsset> {
    if ply::is_ply(bytes) {
        ply::load(bytes, read)
    } else if let Some(format) = detect_external_format(bytes) {
        let glb = convert_to_glb_cached(bytes, format, options)?;
        gltf_model::load_asset_with(&glb, read)
    } else if !bytes.starts_with(b"glTF") && !starts_with_json(bytes) && stl::is_stl(bytes) {
        stl::load(bytes)
    } else if !bytes.starts_with(b"glTF") && !starts_with_json(bytes) && obj::is_obj(bytes) {
        obj::load(bytes, read)
    } else {
        gltf_model::load_asset_with(bytes, read)
    }
}

pub(crate) fn detect_external_format(bytes: &[u8]) -> Option<ExternalFormat> {
    if bytes.starts_with(b"BLENDER") || bytes.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) || bytes.starts_with(&[0x1F, 0x8B])
    {
        return Some(ExternalFormat::Blend);
    }
    if bytes.starts_with(b"Kaydara FBX Binary  \x00") {
        return Some(ExternalFormat::Fbx);
    }
    if bytes.starts_with(b"PXR-USDC") {
        return Some(ExternalFormat::Usdz);
    }
    if bytes.starts_with(b"PK\x03\x04") && contains_bytes(bytes, b".usd") {
        return Some(ExternalFormat::Usdz);
    }
    let head = &bytes[..bytes.len().min(4096)];
    let head_text = text(head);
    let trimmed = head_text.trim_start();
    if trimmed.starts_with("; FBX ") || head_text.contains("FBXHeaderExtension:") {
        return Some(ExternalFormat::Fbx);
    }
    if trimmed.starts_with("#usda ") {
        return Some(ExternalFormat::Usdz);
    }
    if head_text.contains("<COLLADA") {
        return Some(ExternalFormat::Dae);
    }
    None
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|window| window == needle)
}

pub(crate) fn cache_key_for(format: ExternalFormat, bytes: &[u8]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(CACHE_KEY_VERSION);
    hasher.update(format.ext().as_bytes());
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
    hasher.finalize().to_hex().to_string()
}

fn stage_ext(bytes: &[u8], format: ExternalFormat) -> &'static str {
    if format == ExternalFormat::Usdz {
        if bytes.starts_with(b"PXR-USDC") {
            return "usdc";
        }
        let head = &bytes[..bytes.len().min(64)];
        if text(head).trim_start().starts_with("#usda ") {
            return "usda";
        }
    }
    format.ext()
}

pub(crate) fn convert_to_glb_cached(bytes: &[u8], format: ExternalFormat, options: &ConvertOptions) -> Result<Vec<u8>> {
    let ext = format.ext();
    let tool = format.tool();
    if !options.enabled {
        return Err(Error::new(format!(
            "cannot load .{ext} model: external conversion via '{tool}' is disabled (set {CONVERT_OPT_IN_ENV}=1 to opt in or convert to .glb)"
        )));
    }
    let cache_dir = options.resolved_cache_dir();
    let key = cache_key_for(format, bytes);
    let cached_path = cache_dir.join(format!("{key}.glb"));
    if let Ok(cached) = fs::read(&cached_path)
        && cached.starts_with(b"glTF")
    {
        return Ok(cached);
    }

    let binary = find_tool(tool, options.path_env.as_deref()).ok_or_else(|| {
        let purpose = if format == ExternalFormat::Usdz { " for USD-to-GLB conversion" } else { "" };
        Error::new(format!(
            "cannot convert .{ext} asset: required converter tool '{tool}'{purpose} was not found on PATH; install '{tool}' or convert the asset to .glb"
        ))
    })?;

    let temp_dir = TempDir::new(&format!("supermotion-convert-{key}"))?;
    let staged_ext = stage_ext(bytes, format);
    let input_path = temp_dir.path.join(format!("input.{staged_ext}"));
    let output_path = temp_dir.path.join("output.glb");
    fs::write(&input_path, bytes)
        .map_err(|error| Error::new(format!("cannot stage .{ext} asset for '{tool}': {error}")))?;

    run_converter(&binary, format, &input_path, &output_path)?;

    let glb = fs::read(&output_path).map_err(|error| {
        Error::new(format!("converter '{tool}' did not produce {}: {error}", output_path.display()))
    })?;
    if !glb.starts_with(b"glTF") {
        return Err(Error::new(format!("converter '{tool}' produced invalid GLB output for .{ext} asset")));
    }

    fs::create_dir_all(&cache_dir)
        .map_err(|error| Error::new(format!("cannot create asset cache directory {}: {error}", cache_dir.display())))?;
    let staging = cache_dir.join(format!(".{key}.{}.tmp", std::process::id()));
    fs::write(&staging, &glb)
        .map_err(|error| Error::new(format!("cannot write asset cache {}: {error}", staging.display())))?;
    if let Err(error) = fs::rename(&staging, &cached_path) {
        let _ = fs::remove_file(&staging);
        if !cached_path.is_file() {
            return Err(Error::new(format!("cannot commit asset cache {}: {error}", cached_path.display())));
        }
    }
    Ok(glb)
}

fn find_tool(tool: &str, path_env: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path_env = path_env?;
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        #[cfg(windows)]
        let candidates = [
            dir.join(format!("{tool}.exe")),
            dir.join(format!("{tool}.cmd")),
            dir.join(format!("{tool}.bat")),
            dir.join(tool),
        ];
        #[cfg(not(windows))]
        let candidates = [dir.join(tool)];
        for candidate in candidates {
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

const BLENDER_BLEND_TO_GLB: &str = "import os, bpy; bpy.ops.wm.open_mainfile(filepath=os.environ['SM_IN']); bpy.ops.export_scene.gltf(filepath=os.environ['SM_OUT'], export_format='GLB')";
const BLENDER_USD_TO_GLB: &str = "import os, bpy; bpy.ops.wm.read_factory_settings(use_empty=True); bpy.ops.wm.usd_import(filepath=os.environ['SM_IN']); bpy.ops.export_scene.gltf(filepath=os.environ['SM_OUT'], export_format='GLB')";

fn converter_command(binary: &Path, format: ExternalFormat, input: &Path, output: &Path) -> Command {
    let mut cmd = Command::new(binary);
    match format {
        ExternalFormat::Blend => {
            cmd.arg("-b")
                .arg("--factory-startup")
                .arg("--python-expr")
                .arg(BLENDER_BLEND_TO_GLB)
                .env("SM_IN", input)
                .env("SM_OUT", output);
        }
        ExternalFormat::Usdz => {
            cmd.arg("-b")
                .arg("--factory-startup")
                .arg("--python-expr")
                .arg(BLENDER_USD_TO_GLB)
                .env("SM_IN", input)
                .env("SM_OUT", output);
        }
        ExternalFormat::Fbx | ExternalFormat::Dae => {
            cmd.arg("export").arg(input).arg(output).arg("-f").arg("glb2");
        }
    }
    cmd
}

fn run_converter(binary: &Path, format: ExternalFormat, input: &Path, output: &Path) -> Result<()> {
    let tool = format.tool();
    let mut cmd = converter_command(binary, format, input, output);
    let out = cmd.output().map_err(|error| Error::new(format!("failed to launch '{tool}': {error}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(Error::new(format!("converter '{tool}' failed for .{}: {detail}", format.ext())));
    }
    Ok(())
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Result<Self> {
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let path = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path)
            .map_err(|error| Error::new(format!("cannot create temp dir {}: {error}", path.display())))?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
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

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use serde_json::json;

    use super::*;

    #[cfg(unix)]
    fn minimal_glb() -> Vec<u8> {
        let positions: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let mut bin: Vec<u8> = positions.iter().flat_map(|v| v.to_le_bytes()).collect();
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let doc = json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "mode": 4}]}],
            "materials": [{"pbrMetallicRoughness": {"baseColorFactor": [1.0, 0.0, 0.0, 1.0]}}],
            "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0]}],
            "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": bin.len()}],
            "buffers": [{"byteLength": bin.len()}]
        });
        let mut json_bytes = doc.to_string().into_bytes();
        while !json_bytes.len().is_multiple_of(4) {
            json_bytes.push(b' ');
        }
        let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(&0x4654_6C67u32.to_le_bytes());
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(&json_bytes);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
        glb.extend_from_slice(&bin);
        glb
    }

    #[test]
    fn detects_all_supported_external_formats() {
        assert_eq!(detect_external_format(b"BLENDER-v304"), Some(ExternalFormat::Blend));
        assert_eq!(detect_external_format(&[0x28, 0xB5, 0x2F, 0xFD, 0x20, 0x00]), Some(ExternalFormat::Blend));
        assert_eq!(detect_external_format(&[0x1F, 0x8B, 0x08, 0x00]), Some(ExternalFormat::Blend));
        assert_eq!(detect_external_format(b"Kaydara FBX Binary  \x00\x1a\x00"), Some(ExternalFormat::Fbx));
        assert_eq!(detect_external_format(b"; FBX 7.4.0 project file"), Some(ExternalFormat::Fbx));
        assert_eq!(detect_external_format(b"PXR-USDC\x00\x08\x00"), Some(ExternalFormat::Usdz));
        assert_eq!(detect_external_format(b"#usda 1.0\n"), Some(ExternalFormat::Usdz));
        assert_eq!(detect_external_format(b"PK\x03\x04\x14\x00asset.usdc"), Some(ExternalFormat::Usdz));
        assert_eq!(
            detect_external_format(b"<?xml version=\"1.0\"?><COLLADA xmlns=\"http://www.collada.org\"/>"),
            Some(ExternalFormat::Dae)
        );
        assert_eq!(detect_external_format(b"glTF\x02\x00\x00\x00"), None);
    }

    #[test]
    fn external_format_detection_runs_before_obj_sniffing() {
        let dir = TempDir::new("mesh-convert-precedence").unwrap();
        let usda_with_obj_lines = b"#usda 1.0\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
        let err = load_model_asset_with_options(
            usda_with_obj_lines,
            &mut |_| unreachable!(),
            &ConvertOptions { enabled: false, cache_dir: Some(dir.path.clone()), path_env: None },
        )
        .err()
        .expect("usda is routed to external converter, not obj")
        .message()
        .to_owned();
        assert!(err.contains(".usdz") && err.contains("blender"), "{err}");
    }

    #[test]
    fn missing_converter_and_disabled_opt_in_name_the_tool() {
        let dir = TempDir::new("mesh-convert-missing").unwrap();
        let blend = b"BLENDER-v304payload";
        let err = load_model_asset_with_options(
            blend,
            &mut |_| unreachable!(),
            &ConvertOptions { enabled: false, cache_dir: Some(dir.path.clone()), path_env: None },
        )
        .err()
        .expect("disabled opt-in fails")
        .message()
        .to_owned();
        assert!(err.contains("blender") && err.contains(CONVERT_OPT_IN_ENV), "{err}");

        for (bytes, expected_tool, extra) in [
            (&b"BLENDER-v304"[..], "blender", ""),
            (&[0x28, 0xB5, 0x2F, 0xFD, 0x20][..], "blender", ""),
            (&[0x1F, 0x8B, 0x08, 0x00][..], "blender", ""),
            (&b"Kaydara FBX Binary  \x00\x1a"[..], "assimp", ""),
            (&b"PXR-USDC\x00"[..], "blender", "USD-to-GLB"),
            (&b"<COLLADA/>"[..], "assimp", ""),
        ] {
            let err = load_model_asset_with_options(
                bytes,
                &mut |_| unreachable!(),
                &ConvertOptions {
                    enabled: true,
                    cache_dir: Some(dir.path.clone()),
                    path_env: Some(dir.path.as_os_str().to_owned()),
                },
            )
            .err()
            .expect("missing tool fails")
            .message()
            .to_owned();
            assert!(err.contains(expected_tool), "expected {expected_tool} in: {err}");
            if !extra.is_empty() {
                assert!(err.contains(extra), "expected {extra} in: {err}");
            }
        }
    }

    #[test]
    fn converter_command_builds_valid_tool_arguments() {
        let inp = Path::new("/tmp/in.usdc");
        let out = Path::new("/tmp/out.glb");
        let usd_cmd = converter_command(Path::new("/usr/bin/blender"), ExternalFormat::Usdz, inp, out);
        let usd_args: Vec<&std::ffi::OsStr> = usd_cmd.get_args().collect();
        assert_eq!(usd_args, ["-b", "--factory-startup", "--python-expr", BLENDER_USD_TO_GLB]);

        let blend_cmd =
            converter_command(Path::new("/usr/bin/blender"), ExternalFormat::Blend, Path::new("/tmp/a.blend"), out);
        let blend_args: Vec<&std::ffi::OsStr> = blend_cmd.get_args().collect();
        assert_eq!(blend_args, ["-b", "--factory-startup", "--python-expr", BLENDER_BLEND_TO_GLB]);

        let fbx_cmd =
            converter_command(Path::new("/usr/bin/assimp"), ExternalFormat::Fbx, Path::new("/tmp/a.fbx"), out);
        let fbx_args: Vec<&std::ffi::OsStr> = fbx_cmd.get_args().collect();
        assert_eq!(fbx_args, ["export", "/tmp/a.fbx", "/tmp/out.glb", "-f", "glb2"]);
    }

    #[cfg(unix)]
    #[test]
    fn mock_converter_verifies_argument_grammar_and_caches_by_blake3_hash() {
        use std::os::unix::fs::PermissionsExt;

        let tools = TempDir::new("mesh-convert-tools").unwrap();
        let cache = TempDir::new("mesh-convert-cache").unwrap();
        let glb = minimal_glb();
        let glb_path = tools.path.join("fixture.glb");
        let count_path = tools.path.join("invocations.txt");
        fs::write(&glb_path, &glb).unwrap();

        let blender_script = tools.path.join("blender");
        fs::write(
            &blender_script,
            format!(
                "#!/bin/sh\nset -eu\n[ \"$#\" -eq 4 ] || exit 11\n[ \"$1\" = \"-b\" ] || exit 12\n[ \"$2\" = \"--factory-startup\" ] || exit 13\n[ \"$3\" = \"--python-expr\" ] || exit 14\n[ -f \"$SM_IN\" ] || exit 15\ncase \"$SM_OUT\" in *.glb) ;; *) exit 16 ;; esac\ncase \"$SM_IN\" in\n  *.blend) case \"$4\" in *open_mainfile*export_scene.gltf*) ;; *) exit 17 ;; esac ;;\n  *.usdz|*.usdc|*.usda) case \"$4\" in *usd_import*export_scene.gltf*) ;; *) exit 18 ;; esac ;;\n  *) exit 19 ;;\nesac\necho x >> \"{}\"\ncp \"{}\" \"$SM_OUT\"\n",
                count_path.display(),
                glb_path.display()
            ),
        )
        .unwrap();
        let mut perms = fs::metadata(&blender_script).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&blender_script, perms).unwrap();

        let assimp_script = tools.path.join("assimp");
        fs::write(
            &assimp_script,
            format!(
                "#!/bin/sh\nset -eu\n[ \"$#\" -eq 5 ] || exit 21\n[ \"$1\" = \"export\" ] || exit 22\n[ -f \"$2\" ] || exit 23\ncase \"$2\" in *.fbx|*.dae) ;; *) exit 24 ;; esac\ncase \"$3\" in *.glb) ;; *) exit 25 ;; esac\n[ \"$4\" = \"-f\" ] || exit 26\n[ \"$5\" = \"glb2\" ] || exit 27\necho x >> \"{}\"\ncp \"{}\" \"$3\"\n",
                count_path.display(),
                glb_path.display()
            ),
        )
        .unwrap();
        let mut perms = fs::metadata(&assimp_script).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&assimp_script, perms).unwrap();

        let options = ConvertOptions {
            enabled: true,
            cache_dir: Some(cache.path.clone()),
            path_env: Some(tools.path.as_os_str().to_owned()),
        };

        let payloads: [(&[u8], ExternalFormat); 6] = [
            (&b"BLENDER-v304-test"[..], ExternalFormat::Blend),
            (&[0x28, 0xB5, 0x2F, 0xFD, 0x20, 0x01][..], ExternalFormat::Blend),
            (&b"Kaydara FBX Binary  \x00test"[..], ExternalFormat::Fbx),
            (&b"PXR-USDC-test"[..], ExternalFormat::Usdz),
            (&b"#usda 1.0\ndef Xform \"Root\" {}\n"[..], ExternalFormat::Usdz),
            (&b"<COLLADA>test</COLLADA>"[..], ExternalFormat::Dae),
        ];

        for &(payload, fmt) in &payloads {
            let asset = load_model_asset_with_options(payload, &mut |_| unreachable!(), &options).expect("converts");
            assert_eq!(asset.evaluate(None, 0.0, false).unwrap().len(), 1);
            let key = cache_key_for(fmt, payload);
            assert!(cache.path.join(format!("{key}.glb")).is_file());
        }
        assert_eq!(fs::read_to_string(&count_path).unwrap().lines().count(), payloads.len());

        let no_tools =
            ConvertOptions { enabled: true, cache_dir: Some(cache.path.clone()), path_env: Some(OsString::new()) };
        for &(payload, _) in &payloads {
            let asset = load_model_asset_with_options(payload, &mut |_| unreachable!(), &no_tools).expect("cache hit");
            assert_eq!(asset.evaluate(None, 0.0, false).unwrap()[0].mesh.positions.len(), 3);
        }
        assert_eq!(fs::read_to_string(&count_path).unwrap().lines().count(), payloads.len());
    }
}
