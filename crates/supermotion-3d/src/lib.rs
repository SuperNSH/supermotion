mod attach;
pub mod bake;
mod cache;
mod caustics;
mod contact;
mod data;
mod decal;
mod deform;
mod emitter;
mod env_map;
mod equirect;
mod error;
mod extrude;
mod fracture;
mod fur;
mod geometry;
mod gltf_buffers;
mod gltf_material;
mod gltf_model;
#[cfg(feature = "gpu")]
pub mod gpu;
#[cfg(all(test, feature = "gpu"))]
extern crate self as supermotion_3d;
#[cfg(all(test, feature = "gpu"))]
#[path = "../tests/support/graphics_card.rs"]
mod graphics_card;
mod grid;
mod icc;
mod ik;
mod json;
mod lens;
mod lut;
mod mesh_files;
mod model;
mod node_pick;
pub mod noise;
mod obj;
mod parallel;
mod path;
mod ply;
mod procedural;
mod raster;
mod rays;
mod refraction;
mod render;
mod scatter;
mod scene;
mod sdf;
mod shade;
mod shadow;
mod skeleton;
mod sky;
mod slice;
mod stl;
mod surface_maps;
mod text3d;
mod volume;
mod water;
mod world;

pub use attach::{flatten_children, posed_nodes};
pub use cache::{MeshCache, MeshKey, contours_key};
pub use env_map::EnvMap;
pub use error::{Error, Result};
pub use extrude::{extrusion, extrusion_beveled};
pub use fracture::{FractureOptions, FracturePiece, fracture};
pub use geometry::{edges, lathe_mesh, polygon, primitive, ring, surface, tube};
pub use gltf_model::{
    ReadFile, external_files as gltf_external_files, load as load_gltf, load_asset as load_gltf_asset,
    load_asset_with as load_gltf_asset_with, load_from_path as load_gltf_from_path,
    resolve_beside as resolve_gltf_file,
};
pub use grid::{ImageGrid, image_grid};
pub use ik::{LookAt, Reach};
pub use json::{Assets, KeyedOutline, ModelPart, PartNames, SvgEmbed, parse_scene};
pub use lut::Lut3D;
pub use mesh_files::load_model_asset_with;
pub use model::{Bind, ClipInfo, ClipLayer, Cut, ModelAsset, ModelInfo, Posing, RigNode, Selector};
pub use node_pick::NodeShare;
pub use render::{Image, Window, map_tone, render, render_outputs, render_scenes, render_window};
pub use scatter::{Clumps, ScatterOptions, scatter, triangles};
pub use scene::{
    AlphaMode, Blending, Bloom, Camera, Dof, Environment, Fog, GodRays, Instance, LensBend, Light, LightKind,
    MAX_CLIP_PLANES, MAX_PATH_BOUNCES, MAX_PATH_SAMPLES, MAX_POINT_ATTRIBUTES, MAX_SHADER_BYTES, MAX_SHADER_MAPS,
    MAX_SHADER_UNIFORMS, Material, Mesh, MotionBlur, Object, Output, OutputColorSpace, PathTrace, PostFx, Scene,
    ShaderMaterial, ShaderUniformKind, ShadowMapType, Ssao, StencilFunc, StencilOp, StencilState, Texture,
    TextureFilter, TextureWrap, ToneMapping, linear_to_srgb, srgb_color, srgb_to_linear,
};
pub use sdf::{
    DEFAULT_SDF_RESOLUTION, MAX_SDF_RESOLUTION, MIN_SDF_RESOLUTION, SdfColor, SdfColorZone, SdfNode, SdfOptions,
    TwistAxis, sdf_to_mesh,
};
pub use skeleton::{NodeLocal, NodePoses};
pub use surface_maps::{SurfaceMap, SurfaceMaps};
pub use text3d::{FontBook, Glyph3D, Text3DOptions, TextAlign, text_contours, text_glyphs, text_mesh};
pub use volume::{Ramp, Volume, VolumeKind};
