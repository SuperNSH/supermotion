use std::{process::Command, sync::Arc};

use rapier3d::{dynamics::RigidBodyBuilder, geometry::ColliderBuilder};
use serde_json::json;
use supermotion_3d::{Assets, Mesh, MeshCache, MeshKey, ModelPart, Object, Result, Texture, bake::Bake, parse_scene};

use super::super::{
    Models, Sim, scene,
    soft_tests::{bake, points, soft},
};
use super::{
    Boundary, ColliderSampling, Fluid, FluidsPipeline, InteractionGroups, Job, PhysicsWorld, Point, Value, Vector,
};

fn tank() -> Value {
    json!({
        "ground": true, "walls": { "x": [-1, 1], "z": [-1, 1] },
        "water": { "pool": { "fill": { "box": [2, 1.2, 2], "position": [0, 0.6, 0] } } }
    })
}

fn with_ball(density: u32) -> Value {
    let mut spec = tank();
    spec["bodies"] = json!({ "ball": {
        "shape": "sphere", "positions": [-0.1, 1.6, 0.1], "radius": 0.36, "density": density
    } });
    spec
}

struct TankAssets {
    bake: Arc<Bake>,
    cache: MeshCache,
}

impl Assets for TankAssets {
    fn model(&mut self, _: &str) -> Result<Arc<Vec<ModelPart>>> {
        unreachable!()
    }

    fn texture(&mut self, _: &str) -> Result<Arc<Texture>> {
        unreachable!()
    }

    fn bake(&mut self, key: &str) -> Result<Arc<Bake>> {
        assert_eq!(key, "tank");
        Ok(self.bake.clone())
    }

    fn mesh(&mut self, key: MeshKey, build: &mut dyn FnMut() -> Result<Mesh>) -> Result<Arc<Mesh>> {
        self.cache.get_or_build(key, build)
    }
}

impl TankAssets {
    fn mesh_at(&mut self, frame: f64) -> Arc<Mesh> {
        let description = json!({
            "camera": { "position":[0,3,6], "target":[0,0,0], "up":[0,1,0], "fov":45, "near":0.1, "far":100 },
            "environment":"studio", "objects":[{ "kind":"fluid", "component":"Fluid3D",
                "positions": { "baked": { "key":"tank", "track":"pool", "at":frame } } }]
        });
        let scene = parse_scene(&description.to_string(), self).unwrap();
        let Object::Mesh { mesh, .. } = &scene.objects[0] else { panic!("expected a water surface") };
        assert!(!mesh.indices.is_empty());
        assert_eq!(mesh.positions.len(), mesh.normals.len());
        mesh.clone()
    }
}

fn floats(hash: &mut blake3::Hasher, values: impl IntoIterator<Item = f32>) {
    for value in values {
        hash.update(&value.to_le_bytes());
    }
}

fn vectors(hash: &mut blake3::Hasher, points: &[Point]) {
    hash.update(&(points.len() as u64).to_le_bytes());
    floats(hash, points.iter().flat_map(|p| p.iter().copied()));
}

fn state(hash: &mut blake3::Hasher, sim: &Sim<'_>) {
    hash.update(&sim.step.to_le_bytes());
    for (id, body) in sim.world.bodies.iter() {
        let (index, generation) = id.into_raw_parts();
        hash.update(&index.to_le_bytes());
        hash.update(&generation.to_le_bytes());
        floats(hash, body.translation().to_array());
        floats(hash, body.rotation().to_array());
        floats(hash, body.linvel().to_array());
        floats(hash, body.angvel().to_array());
    }
    for pipeline in &sim.water.pipelines {
        let world = &pipeline.liquid_world;
        for fluid in world.fluids().values() {
            vectors(hash, &fluid.positions);
            vectors(hash, &fluid.velocities);
            vectors(hash, &fluid.accelerations);
            floats(hash, fluid.volumes.iter().copied());
        }
        for boundary in world.boundaries().values() {
            vectors(hash, &boundary.positions);
            vectors(hash, &boundary.velocities);
            floats(hash, boundary.volumes.iter().copied());
            if let Some(forces) = &boundary.forces {
                vectors(hash, &forces.read().unwrap());
            }
        }
    }
}

fn water_digest() -> String {
    let mut spec = with_ball(650);
    spec["bodies"]["ball"]["velocity"] = json!([0.6, -3.0, 0.35]);
    spec["bodies"]["ball"]["spin"] = json!([10, 30, -50]);
    spec["water"]["pool"]["settle"] = json!(8);
    let job = Job { spec: &spec, fps: 30.0, frames: 12, files: &[], cancelled: &|| false, progress: &|_| {} };
    let scene = scene(&spec, &Models::new(&spec, &[]).unwrap()).unwrap();
    assert_eq!(scene.rate, 240);
    let mut sim = Sim::new(&scene, job.fps);
    sim.prepare_water(&job, 0).unwrap();
    let mut hash = blake3::Hasher::new();
    state(&mut hash, &sim);
    for _ in 0..(job.frames - 1) * 8 {
        sim.advance().unwrap();
        state(&mut hash, &sim);
    }
    let frames = job.frames;
    let (bake, file) = bake(spec, frames).unwrap();
    hash.update(&file);
    let mut assets = TankAssets { bake, cache: MeshCache::new(2) };
    for frame in 0..frames {
        let at = f64::from(frame);
        let mesh = assets.mesh_at(at);
        assert!(Arc::ptr_eq(&mesh, &assets.mesh_at(at)));
        for data in [&mesh.positions, &mesh.normals] {
            hash.update(&(data.len() as u64).to_le_bytes());
            floats(&mut hash, data.iter().flat_map(|v| v.to_array()));
        }
        hash.update(&(mesh.indices.len() as u64).to_le_bytes());
        for &index in &mesh.indices {
            hash.update(&index.to_le_bytes());
        }
    }
    assert_eq!(assets.cache.len(), 2);
    hash.finalize().to_hex().to_string()
}

#[test]
fn water_same_twice() {
    const OUTPUT: &str = "SUPERMOTION_WATER_DIGEST_PATH";
    if let Some(path) = std::env::var_os(OUTPUT) {
        std::fs::write(path, water_digest()).unwrap();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let run = |threads: &str| {
        let path = dir.path().join(threads);
        let module = module_path!().split_once("::").unwrap().1;
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("{module}::water_same_twice"), "--nocapture"])
            .env(OUTPUT, &path)
            .env("RAYON_NUM_THREADS", threads)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        std::fs::read_to_string(path).unwrap()
    };
    let first = run("1");
    assert_eq!(first, run("4"));
    eprintln!("water BLAKE3 {first}");
    if let Ok(expected) = std::env::var("SUPERMOTION_WATER_BLAKE3") {
        assert_eq!(first, expected);
    }
}

fn level(bake: &Bake, frame: u32) -> f32 {
    let mut heights: Vec<_> = points(bake, "pool", frame).into_iter().map(|p| p[1]).collect();
    heights.sort_unstable_by(f32::total_cmp);
    let top = &heights[heights.len() - heights.len() / 10..];
    top.iter().sum::<f32>() / top.len() as f32 + 0.1
}

#[test]
fn water_keeps_volume() {
    let bake = soft(tank(), 301);
    let first = level(&bake, 0);
    let last = level(&bake, 300);
    assert!((last - first).abs() <= first * 0.05, "{first} to {last}");
}

#[test]
fn ball_floats() {
    let radius = 0.36;
    let fraction = |density| {
        let mut spec = with_ball(density);
        spec["water"]["pool"]["drop"] = json!(0.0625);
        let bake = soft(spec, 151);
        let ball = bake.track("ball").unwrap();
        let mut sum = 0.0;
        for frame in 121..=150 {
            let [x, y, z] = bake.pose(ball, 0, f64::from(frame)).unwrap().position;
            let mut heights: Vec<_> = points(&bake, "pool", frame)
                .into_iter()
                .filter(|p| (p[0] - x).hypot(p[2] - z) > radius + 0.125)
                .map(|p| p[1])
                .collect();
            heights.sort_unstable_by(f32::total_cmp);
            let top = &heights[heights.len() - heights.len() / 10..];
            let surface = top.iter().sum::<f32>() / top.len() as f32 + 0.0625;
            let h = ((surface - y) / radius + 1.0).clamp(0.0, 2.0);
            sum += h * h * (3.0 - h) / 4.0;
        }
        sum / 30.0
    };
    let light = fraction(650);
    assert!((0.6..=0.7).contains(&light), "submerged {light}");
    let heavy = fraction(1500);
    assert!(heavy > 0.99, "submerged {heavy}");
}

#[test]
fn tank_holds() {
    let mut spec = tank();
    spec["bodies"] =
        json!({ "lid": { "shape": "box", "type": "fixed", "size": [2.4, 0.4, 2.4], "positions": [0, 2.2, 0] } });
    spec["gravity"] = json!([5, 9.81, -3]);
    spec["water"]["pool"]["settle"] = json!(0);
    let bake = soft(spec, 91);
    for frame in 0..bake.frames() {
        let particles = points(&bake, "pool", frame);
        assert_eq!(particles.len(), 600);
        for [x, y, z] in particles {
            assert!(x.abs() <= 1.0 && z.abs() <= 1.0 && (0.0..=2.0).contains(&y), "frame {frame}: {x} {y} {z}");
        }
    }
}

#[test]
fn spout_starts_stops_and_respects_direction() {
    let bake = soft(
        json!({ "gravity": [0,0,0], "water": { "jet": {
        "fill": { "spout": { "at": [1,0,0], "direction": [2,0,0], "speed": 3.75, "radius": 0.125, "until": 7 } },
        "drop": 0.125, "start": 1
    } } }),
        11,
    );
    let jet = bake.track("jet").unwrap();
    assert_eq!(jet.items, 3);
    assert_eq!(jet.start.as_deref(), Some(&[1, 3, 5][..]));
    let mut p = [0.0; 3];
    assert!(!bake.values(jet, 0, 0.0, &mut p));
    assert!(bake.values(jet, 0, 1.0, &mut p));
    assert_eq!(p, [1.0, 0.0, 0.0]);
    assert!(bake.values(jet, 0, 10.0, &mut p));
    assert!((p[0] - 2.125).abs() < 0.001);
}

#[test]
fn round_fills_fit_and_the_limit_is_shared() {
    let spec = json!({ "water": {
        "a": { "fill": { "ball": 0.5, "position": [0,0,0] }, "settle": 0 },
        "b": { "fill": { "cylinder": [0.5,0.6], "position": [2,0,0] }, "settle": 0 },
        "thin": { "fill": { "cylinder": [0.2,0.6], "position": [4,0,0] }, "settle": 0 }
    } });
    let baked = soft(spec, 1);
    assert_eq!(points(&baked, "thin", 0), [[4.0, -0.2, 0.0], [4.0, 0.0, 0.0], [4.0, 0.2, 0.0]]);
    for [x, y, z] in points(&baked, "a", 0) {
        assert!(x.hypot(y).hypot(z) <= 0.401);
    }
    for [x, y, z] in points(&baked, "b", 0) {
        assert!((x - 2.0).hypot(z) <= 0.401 && y.abs() <= 0.201);
    }
    let fill = json!({ "fill": { "box": [8, 8, 4], "position": [0,0,0] } });
    let spec = json!({ "water": { "a": fill, "b": fill } });
    assert!(bake(spec, 1).unwrap_err().to_string().contains("60000"));
}

#[test]
fn moving_static_samples_use_world_coordinates_and_fast_drops_subdivide() {
    let mut world = PhysicsWorld::new();
    let (_, collider) = world.insert(
        RigidBodyBuilder::dynamic().translation(Vector::new(10.0, 0.0, 0.0)).angvel(Vector::Z),
        ColliderBuilder::ball(1.0),
    );
    let mut pipeline = FluidsPipeline::new(0.1, 2.0);
    let boundary = pipeline.liquid_world.add_boundary(Boundary::new(Vec::new(), InteractionGroups::default()));
    pipeline.coupling.register_coupling(
        boundary,
        collider,
        ColliderSampling::StaticSampling(vec![Point::new(1.0, 0.0, 0.0)]),
    );
    let mut fluid = Fluid::new(vec![Point::zeros()], 0.1, 1000.0, InteractionGroups::default());
    fluid.velocities[0].x = 50.0;
    let handle = pipeline.liquid_world.add_fluid(fluid);
    pipeline.step(&Vector::ZERO, 1.0 / 240.0, &world.colliders, &mut world.bodies);
    let liquid = &pipeline.liquid_world;
    assert_eq!(liquid.boundaries().get(boundary).unwrap().velocities[0], Point::new(0.0, 1.0, 0.0));
    assert!(liquid.counters.nsubsteps > 1);
    assert!((liquid.fluids().get(handle).unwrap().positions[0].x - 50.0 / 240.0).abs() < 1e-6);
}

#[test]
fn settling_moves_only_the_water_and_late_fills_obey_start() {
    let mut spec = with_ball(650);
    spec["water"]["pool"]["fill"] = json!({ "ball": 0.1, "position": [0.6, 1, 0.6] });
    spec["water"]["pool"]["settle"] = json!(4);
    spec["water"]["pool"]["thickness"] = json!(10);
    spec["water"]["late"] = json!({ "start": 2, "fill": { "ball": 0.1, "position": [0, 3, 0] } });
    spec["bodies"]["ball"]["velocity"] = json!([0, 0, 1]);
    let baked = soft(spec, 4);
    let ball = baked.track("ball").unwrap();
    assert_eq!(baked.pose(ball, 0, 0.0).unwrap().position, [-0.1, 1.6, 0.1]);
    assert!((baked.pose(ball, 0, 1.0).unwrap().position[2] - (0.1 + 1.0 / 30.0)).abs() < 0.001);
    assert!(points(&baked, "pool", 0)[0][1] < 1.0);
    let late = baked.track("late").unwrap();
    let mut p = [0.0; 3];
    assert!(!baked.values(late, 0, 1.9, &mut p));
    assert!(baked.values(late, 0, 2.0, &mut p));
    assert_eq!(p, [0.0, 3.0, 0.0]);
}

#[test]
fn invalid_water_is_refused_before_settling() {
    for (pool, cause) in [
        (json!({ "drop": 0 }), "drop"),
        (json!({ "thickness": -1 }), "thickness"),
        (json!({ "smooth": 0 }), "smooth"),
        (json!({ "settle": -1 }), "settle"),
        (json!({ "fill": { "spout": { "at": [0,0,0], "direction": [0,0,0] } } }), "direction"),
        (
            json!({ "fill": { "spout": { "at": [0,0,0], "direction": [0,1,0], "radius": 1, "speed": 5000, "until": 50 } } }),
            "60000",
        ),
    ] {
        let spec = json!({ "water": { "bad": pool } });
        assert!(bake(spec, 50).unwrap_err().to_string().contains(cause), "{cause}");
    }
}

#[test]
fn occupied_cells_and_neighbors_follow_canonical_order() {
    use salva3d::geometry::{HGrid, ParticlesContacts, compute_self_contacts};
    let mut grid = HGrid::new(1.0);
    let positions = vec![Point::new(0.1, 0.0, 0.0), Point::new(-0.1, 0.0, 0.0), Point::new(0.0, -0.1, 0.0)];
    for (i, p) in positions.iter().enumerate() {
        grid.insert(p, i);
    }
    assert_eq!(grid.cells().map(|(_, v)| v[0]).collect::<Vec<_>>(), [1, 2, 0]);
    let bound = Point::repeat(1.0e30);
    let order: Vec<_> = grid.cells_intersecting_aabb(&-bound, &bound).map(|(_, v)| v[0]).collect();
    assert_eq!(order, [1, 2, 0]);
    let mut contacts = ParticlesContacts::new();
    let fluid = Fluid::new(positions, 0.1, 1000.0, InteractionGroups::default());
    compute_self_contacts(0.4, &fluid, &mut contacts);
    for list in contacts.contacts() {
        let ids: Vec<_> = list.read().unwrap().iter().map(|c| c.j).collect();
        assert_eq!(ids, [0, 1, 2]);
    }
}
