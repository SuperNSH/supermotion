use super::*;
use supermotion_3d::load_model_asset_with;

const QUADS_OBJ: &str = "\u{feff}# two quads side by side
mtllib my shop.mtl
v -0.5 0.5 0
v 0 0.5 0
v 0 -0.5 0
v -0.5 -0.5 0
v 0.5 0.5 0
v 0.5 -0.5 0
vt 0 1
vt 1 1
vt 1 0
vt 0 0
vn 0 0 1
o Left
usemtl Painted
f 1/1/1 4/4/1 \\
  3/3/1 2/2/1
o Right
usemtl Glow
f -5//1 -4//1 -1//1 -2//1
l 1 2
";

const SHOP_MTL: &str = "newmtl Painted
Kd 1 1 1
map_Kd -clamp on tex\\wood.png
newmtl Glow
Kd 0 1 0
Ns 0
Pm 0.25
d 0.5
map_Bump missing.png
";

fn shop(name: &str) -> Result<Vec<u8>> {
    match name {
        "my shop.mtl" => Ok(SHOP_MTL.as_bytes().to_vec()),
        "tex/wood.png" => Ok(png(1, 2, &[255, 0, 0, 255, 0, 0, 255, 255])),
        other => Err(supermotion_3d::Error::new(format!("no file {other}"))),
    }
}

fn load(bytes: &[u8]) -> Result<ModelAsset> {
    load_model_asset_with(bytes, &mut |name| shop(name))
}

fn still(asset: &ModelAsset) -> Result<Vec<ModelPart>> {
    asset.evaluate(None, 0.0, false)
}

#[test]
fn an_obj_takes_its_objects_uvs_and_mtl_materials() -> Result<()> {
    let asset = load(QUADS_OBJ.as_bytes())?;
    let parts = still(&asset)?;
    let names: Vec<_> = parts.iter().map(|part| (part.names.node.as_deref(), part.names.material.as_deref())).collect();
    assert_eq!(names, [(Some("Left"), Some("Painted")), (Some("Right"), Some("Glow"))]);
    assert_eq!(parts[0].mesh.positions.len(), 4, "corners that repeat share a vertex");
    assert_eq!((parts[1].material.metalness, parts[1].material.roughness), (0.25, 1.0));
    let warnings = asset.warnings().join("; ");
    assert!(warnings.contains("missing.png") && warnings.contains("points or lines"), "{warnings}");
    for (renderer, image) in pictures(&flat(parts))? {
        let (top, bottom, glow) = (at(&image, 22, 18), at(&image, 22, 46), at(&image, 42, 32));
        assert!(top[0] > 250 && top[2] < 5, "{renderer}: vt 1 is the top of the image: {top:?}");
        assert!(bottom[2] > 250 && bottom[0] < 5, "{renderer}: {bottom:?}");
        assert!(glow[1] > 100 && glow[0] < 5 && glow[3].abs_diff(128) <= 1, "{renderer}: half opaque green: {glow:?}");
    }
    Ok(())
}

#[test]
fn an_mtl_height_map_shades_the_surface_and_warns_nothing() -> Result<()> {
    let lit = |mtl: &str| -> Result<(Vec<String>, Image)> {
        let obj = "mtllib m.mtl\nv -0.5 0.5 0\nv -0.5 -0.5 0\nv 0.5 -0.5 0\nv 0.5 0.5 0\n\
                   vt 0 1\nvt 0 0\nvt 1 0\nvt 1 1\nusemtl M\nf 1/1 2/2 3/3 4/4\n";
        let ramp = [[0, 0, 0, 255], [80, 80, 80, 255], [160, 160, 160, 255], [240, 240, 240, 255]].concat();
        let asset = load_model_asset_with(obj.as_bytes(), &mut |name| match name {
            "m.mtl" => Ok(mtl.as_bytes().to_vec()),
            _ => Ok(png(4, 1, &ramp)),
        })?;
        let sun = light(LightKind::Directional, Vec3::new(3.0, 0.0, 1.0), 2.0);
        let image = render(&scene(still(&asset)?, vec![sun]), SIZE, SIZE, 1)?;
        Ok((asset.warnings().to_vec(), image))
    };
    let (_, plain) = lit("newmtl M\nKd 1 1 1\n")?;
    let (warnings, bumped) = lit("newmtl M\nKd 1 1 1\nmap_Bump -bm 4 -clamp on h.png\n")?;
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(at(&plain, 32, 32)[0] > at(&bumped, 32, 32)[0] + 20, "{:?} {:?}", at(&plain, 32, 32), at(&bumped, 32, 32));
    Ok(())
}

#[test]
fn an_obj_without_its_mtl_still_draws_and_says_so() -> Result<()> {
    let asset = load_model_asset_with(QUADS_OBJ.as_bytes(), &mut |name| {
        Err(supermotion_3d::Error::new(format!("no file {name}")))
    })?;
    assert_eq!(still(&asset)?.len(), 2);
    assert!(asset.warnings()[0].contains("my shop.mtl"), "{:?}", asset.warnings());
    Ok(())
}

#[test]
fn obj_smoothing_groups_round_the_normals_and_no_group_keeps_facets() -> Result<()> {
    let roof = |smoothing: &str| {
        let text =
            format!("v -1 0 0\nv 0 1 0\nv 1 0 0\nv 0 1 -1\nv -1 0 -1\nv 1 0 -1\n{smoothing}\nf 1 2 4 5\nf 2 3 6 4\n");
        still(&load(text.as_bytes())?).map(|parts| parts[0].mesh.clone())
    };
    let (smooth, faceted) = (roof("s 1")?, roof("s off")?);
    let ridge = |mesh: &supermotion_3d::Mesh| -> Vec<Vec3> {
        let points = mesh.positions.iter().zip(&mesh.normals);
        points.filter(|(point, _)| point.y == 1.0).map(|(_, normal)| *normal).collect()
    };
    assert!(ridge(&smooth).iter().all(|normal| (normal.abs() - Vec3::Y).length() < 1e-5), "{:?}", ridge(&smooth));
    assert!(ridge(&faceted).iter().all(|normal| normal.x.abs() > 0.7), "{:?}", ridge(&faceted));
    Ok(())
}

#[test]
fn a_concave_polygon_keeps_its_notch() -> Result<()> {
    let arrow = "v -0.5 -0.5 0\nv 0 0.1 0\nv 0.5 -0.5 0\nv 0 0.5 0\nf 1 2 3 4\n";
    let ply = "ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\n\
               element face 1\nproperty list uchar int vertex_indices\nend_header\n\
               -0.5 -0.5 0\n0 0.1 0\n0.5 -0.5 0\n0 0.5 0\n4 0 1 2 3\n";
    for (format, text) in [("OBJ", arrow), ("PLY", ply)] {
        let image = render(&flat(still(&load(text.as_bytes())?)?), SIZE, SIZE, 1)?;
        assert_eq!(at(&image, 32, 38)[3], 0, "{format}: nothing covers the notch");
        assert_eq!(at(&image, 32, 22)[3], 255, "{format}: the tip is filled");
        assert_eq!((at(&image, 17, 44)[3], at(&image, 46, 44)[3]), (255, 255), "{format}: so are both barbs");
    }
    Ok(())
}

fn facets() -> [[Vec3; 3]; 2] {
    let [a, b, c, d] = QUAD.map(Vec3::from_array);
    [[a, d, c], [a, c, b]]
}

fn binary_stl(header: &[u8]) -> Vec<u8> {
    let mut bytes = header.to_vec();
    bytes.resize(80, b' ');
    bytes.extend(2u32.to_le_bytes());
    for facet in facets() {
        bytes.extend([0; 12]);
        bytes.extend(facet.iter().flat_map(|corner| corner.to_array()).flat_map(f32::to_le_bytes));
        bytes.extend([0; 2]);
    }
    bytes
}

#[test]
fn text_and_binary_stl_paint_the_same_facets() -> Result<()> {
    let mut text = "solid gear\n".to_owned();
    for facet in facets() {
        text.push_str("facet normal 0 0 0\nouter loop\n");
        facet.iter().for_each(|corner| text.push_str(&format!("vertex {} {} {}\n", corner.x, corner.y, corner.z)));
        text.push_str("endloop\nendfacet\n");
    }
    text.push_str("endsolid gear\n");
    let named = still(&load(text.as_bytes())?)?;
    assert_eq!(named[0].names.node.as_deref(), Some("gear"));
    for bytes in [binary_stl(b"made by a slicer"), binary_stl(b"solid but binary, with no facet")] {
        let parts = still(&load(&bytes)?)?;
        assert_eq!(*parts[0].mesh, *named[0].mesh);
        assert_eq!(parts[0].mesh.normals, [Vec3::Z; 6], "normals come from the corners");
        for (renderer, image) in pictures(&flat(parts))? {
            assert_eq!(at(&image, 32, 32), [255; 4], "{renderer}");
        }
    }
    Ok(())
}

fn ply(format: &str) -> Vec<u8> {
    let mut bytes = format!(
        "ply\r\nformat {format} 1.0\r\ncomment made by hand\r\nelement vertex 4\r\nproperty double x\r\n\
         property float y\r\nproperty float z\r\nproperty uchar red\r\nproperty uchar green\r\n\
         property uchar blue\r\nelement note 1\r\nproperty list uchar short words\r\nelement face 1\r\n\
         property uchar flags\r\nproperty list uchar uint vertex_index\r\nend_header\r\n"
    )
    .into_bytes();
    let little = format == "binary_little_endian";
    let mut put = |mut raw: Vec<u8>| {
        if !little {
            raw.reverse();
        }
        bytes.extend(raw);
    };
    for [x, y, z] in QUAD {
        put(f64::from(x).to_le_bytes().to_vec());
        put(y.to_le_bytes().to_vec());
        put(z.to_le_bytes().to_vec());
        for channel in [255, 0, 0] {
            put(vec![channel]);
        }
    }
    put(vec![1]);
    put(7i16.to_le_bytes().to_vec());
    put(vec![0]);
    put(vec![4]);
    for index in [0u32, 3, 2, 1] {
        put(index.to_le_bytes().to_vec());
    }
    bytes
}

#[test]
fn binary_ply_reads_both_byte_orders_and_vertex_colours() -> Result<()> {
    for format in ["binary_little_endian", "binary_big_endian"] {
        let parts = still(&load(&ply(format))?)?;
        assert_eq!(parts[0].mesh.normals, [Vec3::Z; 4], "missing normals are smoothed over the faces");
        for (renderer, image) in pictures(&flat(parts))? {
            assert_eq!(at(&image, 32, 32), [255, 0, 0, 255], "{renderer} {format}");
        }
    }
    Ok(())
}

#[test]
fn broken_mesh_files_fail_with_a_reason_and_never_panic() {
    let cut = ply("binary_little_endian");
    let huge = "ply\nformat ascii 1.0\nelement vertex 99999999999\nproperty float x\nproperty float y\n\
                property float z\nelement face 18446744073709551615\nend_header\n1 2 3\n";
    let endless = "ply\nformat ascii 1.0\nelement face 18446744073709551615\nend_header\n";
    for (bytes, reason) in [
        (&cut[..cut.len() - 3], "ends early"),
        (huge.as_bytes(), "ends early"),
        (endless.as_bytes(), "no triangles"),
        (b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 9\n", "broken \"f\" on line 4"),
        (b"v 0 0 0\nv 1 0 nan\n", "broken \"v\" on line 2"),
        (b"v 0 0 0\n", "no faces"),
        (b"solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nendloop\n", "1 corners on line 5"),
        (b"neither", "not a readable"),
    ] {
        let message = error_of(load(bytes));
        assert!(message.contains(reason), "{message:?} names {reason:?}");
    }
    for source in [QUADS_OBJ.as_bytes().to_vec(), ply("binary_big_endian"), binary_stl(b"x"), ply("ascii")] {
        for cut in 0..source.len() {
            let _ = load(&source[..cut]);
            let mut flipped = source.clone();
            flipped[cut] ^= 0xFF;
            let _ = load(&flipped);
        }
    }
}
