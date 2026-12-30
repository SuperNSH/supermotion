use std::sync::Arc;

use glam::{Mat4, Vec3};
use supermotion_3d::{FractureOptions, ModelPart, fracture, noise::Seed, primitive, triangles};

fn part(kind: &str, args: &[f32]) -> Vec<ModelPart> {
    vec![ModelPart { mesh: Arc::new(primitive(kind, args).expect("a mesh")), ..ModelPart::default() }]
}

fn seeded(seed: u32) -> FractureOptions {
    FractureOptions { seed: Seed::Number(seed), ..FractureOptions::default() }
}

#[test]
fn the_pieces_fill_the_model() {
    for (kind, args) in [("box", vec![2.0, 1.0, 3.0]), ("sphere", vec![1.0])] {
        let parts = part(kind, &args);
        let whole: f32 = triangles(&parts[0].mesh, Mat4::IDENTITY).map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum();
        for seed in 0..10 {
            let pieces = fracture(&parts, &seeded(seed)).expect("breaks");
            let sum: f32 = pieces.iter().map(|piece| piece.volume).sum();
            assert!((sum / whole - 1.0).abs() < 1e-3, "{kind} seed {seed}: {sum} of {whole}");
        }
    }
}

#[test]
fn a_seed_gives_the_same_pieces_and_another_seed_others() {
    let parts = part("box", &[1.0, 1.0, 1.0]);
    let broken = |seed| fracture(&parts, &seeded(seed)).expect("breaks");
    assert_eq!(broken(4), broken(4));
    assert_ne!(broken(4), broken(5));
}

#[test]
fn a_piece_lies_inside_its_planes_and_knows_its_neighbors() {
    let pieces = fracture(&part("box", &[1.0, 1.0, 1.0]), &seeded(2)).expect("breaks");
    assert_eq!(pieces.len(), 24);
    for (index, piece) in pieces.iter().enumerate() {
        assert!((4..=64).contains(&piece.points.len()));
        for point in &piece.points {
            let at = *point + piece.center;
            assert!(piece.planes.iter().all(|plane| plane.truncate().dot(at) + plane.w > -1e-3), "piece {index}: {at}");
        }
        assert!(!piece.neighbors.is_empty());
        for other in &piece.neighbors {
            assert!(pieces[*other].neighbors.contains(&index), "{index} and {other}");
        }
    }
}

#[test]
fn more_seeds_gather_round_the_given_point() {
    let near = |at| {
        let options = FractureOptions { pieces: 60, at, spread: Some(Vec3::splat(0.3)), ..seeded(3) };
        let pieces = fracture(&part("box", &[4.0, 4.0, 4.0]), &options).expect("breaks");
        pieces.iter().filter(|piece| piece.center.distance(Vec3::splat(1.5)) < 0.8).count()
    };
    assert!(near(Some(Vec3::splat(1.5))) > near(Some(Vec3::splat(-1.5))) + 10);
}

#[test]
fn an_open_sheet_gives_pieces_a_hull_can_hold() {
    for piece in fracture(&part("plane", &[2.0, 2.0]), &seeded(1)).expect("breaks") {
        let [low, high] = piece
            .points
            .iter()
            .fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[low, high], at| [low.min(*at), high.max(*at)]);
        assert!((high - low).min_element() > 0.0, "{low} {high}");
    }
}

#[test]
fn options_that_cannot_break_a_model_say_why() {
    let parts = part("box", &[1.0, 1.0, 1.0]);
    let refusal = |options| fracture(&parts, &options).expect_err("refused").to_string();
    for (options, message) in [
        (FractureOptions { pieces: 1, ..seeded(1) }, "pieces must be a whole number from 2 to 200, got 1"),
        (FractureOptions { grain: Vec3::new(1.0, 0.0, 1.0), ..seeded(1) }, "grain must be above 0 on every side"),
        (FractureOptions { thickness: -1.0, ..seeded(1) }, "thickness must be 0 or more, got -1"),
    ] {
        let error = refusal(options);
        assert!(error.contains(message), "{error}");
    }
    let error = fracture(&[], &seeded(1)).expect_err("refused").to_string();
    assert!(error.contains("the model has no surface to break"), "{error}");
}
