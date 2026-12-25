use std::path::PathBuf;

use crate::difference::Difference;
use crate::picture::{Picture, levels};
use crate::runtime::Spec;
use crate::{Baked, bake};

const FULL: &str = "model.onnx";
const QUANTIZED: &str = "model_quantized.onnx";

fn spec(runtime: &str, model: &str) -> Spec {
    let directory = std::env::var_os("ML_MATTE_MODELS")
        .expect("set ML_MATTE_MODELS to the folder that holds model.onnx and model_quantized.onnx");
    Spec { runtime: runtime.to_owned(), path: PathBuf::from(directory).join(model) }
}

fn moving(frames: usize) -> Vec<Picture> {
    (0..frames).map(|frame| Picture::named("portrait", frame).unwrap()).collect()
}

fn mattes(spec: &Spec, pictures: &[Picture], workers: usize, threads: usize) -> Vec<Vec<u32>> {
    let model = spec.load(&pictures[0], threads).unwrap();
    let baked = bake(model.as_ref(), pictures, workers, threads).unwrap();
    let bits = |frame: Baked| frame.matte.into_iter().map(f32::to_bits).collect();
    baked.into_iter().map(bits).collect()
}

fn first_matte(spec: &Spec, picture: &Picture) -> Vec<u8> {
    let model = spec.load(picture, 1).unwrap();
    levels(&model.worker(1).unwrap()(picture).unwrap())
}

#[test]
fn a_difference_counts_every_level_and_the_share_within_four() {
    let difference = Difference::between(&[0, 10, 20, 30], &[4, 15, 20, 30]);
    assert_eq!((difference.mean, difference.largest), (2.25, 5));
    assert_eq!(difference.share_within_allowed, 0.75);
    assert!(!difference.passes());
}

#[test]
fn both_runtimes_give_the_same_matte_within_the_bar() {
    for name in ["portrait", "wide", "room"] {
        let picture = Picture::named(name, 0).unwrap();
        let a = first_matte(&spec("rten", FULL), &picture);
        let b = first_matte(&spec("tract", FULL), &picture);
        let difference = Difference::between(&a, &b);
        assert!(difference.passes(), "{name}: largest {}", difference.largest);
    }
}

#[test]
fn rten_bytes_do_not_depend_on_threads_workers_or_repetition() {
    let pictures = moving(8);
    for model in [FULL, QUANTIZED] {
        let spec = spec("rten", model);
        let expected = mattes(&spec, &pictures, 1, 1);
        for (workers, threads) in [(1, 1), (1, 2), (1, 8), (2, 1), (8, 1)] {
            let actual = mattes(&spec, &pictures, workers, threads);
            assert!(actual == expected, "{model}: {workers} workers, {threads} threads");
        }
    }
}

#[test]
fn the_drawn_person_is_found_and_an_empty_room_stays_empty() {
    for name in ["portrait", "wide", "room"] {
        let picture = Picture::named(name, 0).unwrap();
        let truth = picture.truth.clone().unwrap();
        let difference = Difference::between(&first_matte(&spec("rten", FULL), &picture), &truth);
        assert!(difference.mean < 5.0, "{name}: mean {}", difference.mean);
    }
}
