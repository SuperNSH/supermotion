use serde_json::{Value, json};

use super::Kit;

pub(super) fn run(name: &str, args: &Value, kit: &Kit) -> Option<Result<Value, String>> {
    (name == "lottie-info").then(|| info(args, kit))
}

fn info(args: &Value, kit: &Kit) -> Result<Value, String> {
    let src = args["src"].as_str().ok_or("lottie-info needs a `src`")?;
    let info = crate::lottie::read_info(src, args["animation"].as_str(), &kit.assets)?;
    let markers: Vec<Value> = info
        .markers
        .iter()
        .map(|marker| {
            json!({
                "name": marker.name,
                "frame": marker.frame,
                "durationInFrames": marker.duration_in_frames,
            })
        })
        .collect();
    Ok(json!({
        "width": info.width,
        "height": info.height,
        "fps": info.fps,
        "frames": info.frames,
        "duration": info.duration,
        "markers": markers,
        "animations": info.animations,
        "themes": info.themes,
    }))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn kit(root: &std::path::Path) -> Kit {
        let assets = Arc::new(crate::assets::AssetResolver::new(root, &[]).expect("resolver"));
        Kit::for_test(assets.clone(), Arc::new(crate::three::ThreeScenes::new(assets)), Default::default())
    }

    #[test]
    fn info_reads_fixture_metadata() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lottie");
        let info = info(&json!({"src": "bounce.json"}), &kit(&dir)).expect("info");
        assert_eq!((&info["width"], &info["height"], &info["fps"]), (&json!(640.0), &json!(360.0), &json!(30.0)));
        assert_eq!((&info["frames"], &info["duration"]), (&json!(120.0), &json!(4.0)));
        assert_eq!(info["markers"][0], json!({"name": "drop", "frame": 30.0, "durationInFrames": 0.0}));
        assert_eq!(info["markers"].as_array().map(Vec::len), Some(2));
        assert_eq!(info["animations"], json!([]));
    }

    #[test]
    fn info_rejects_traversal_absolute_paths_and_oversized_files() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().join("app");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(dir.path().join("secret.json"), br#"{"layers": []}"#).unwrap();
        std::fs::File::create(root.join("huge.json")).unwrap().set_len((32 << 20) + 1).unwrap();
        let kit = kit(&root);
        for (bad, reason) in [("../secret.json", "escapes"), ("/etc/hosts", "absolute"), ("huge.json", "limit")] {
            let error = info(&json!({ "src": bad }), &kit).expect_err(bad);
            assert!(error.contains(reason), "{bad}: {error}");
        }
    }
}
