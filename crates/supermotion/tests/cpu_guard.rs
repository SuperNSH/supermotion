use std::{path::Path, process::Command};

use serde_json::Value;

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_supermotion")
}

fn write_app(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
    let entry = dir.join(name);
    std::fs::write(&entry, body).expect("writes app");
    entry
}

const PATH_CAUSTICS_APP: &str = r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, Light, Mesh, Scene3D } from "supermotion";

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Scene3D
        width={64}
        height={48}
        camera={{ position: [0, 0, 4], target: [0, 0, 0] }}
        environment="none"
        quality={{ mode: "path", samples: 1, bounces: 1, caustics: true }}
      >
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh geometry="sphere" args={[0.8]} material={{ color: "#ffffff", roughness: 0.2 }} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="traced" width={64} height={48} fps={30} durationInFrames={2} component={Scene} />);
"##;

const PATH_SIMPLE_APP: &str = r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, Light, Mesh, Scene3D } from "supermotion";

function Scene() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Scene3D
        width={64}
        height={48}
        camera={{ position: [0, 0, 4], target: [0, 0, 0] }}
        environment="none"
        quality={{ mode: "path", samples: 1, bounces: 1 }}
      >
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh geometry="sphere" args={[0.8]} material={{ color: "#ffffff", roughness: 0.3 }} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="traced" width={64} height={48} fps={30} durationInFrames={2} component={Scene} />);
"##;

const LIGHTWEIGHT_2D_AND_3D_APP: &str = r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Light, Mesh, Scene3D } from "supermotion";

function Flat2D() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0f172a" }}>
      <View style={{ width: 200, height: 120, backgroundColor: "#38bdf8" }} />
    </AbsoluteFill>
  );
}

function Raster3D() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0f172a" }}>
      <Scene3D
        width={320}
        height={180}
        camera={{ position: [0, 0, 4], target: [0, 0, 0] }}
        environment="studio"
        shadows
      >
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh geometry="box" args={[1, 1, 1]} material={{ color: "#38bdf8", roughness: 0.4 }} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => [
  <Composition key="2d" id="flat2d" width={320} height={180} fps={30} durationInFrames={2} component={Flat2D} />,
  <Composition key="3d" id="raster3d" width={320} height={180} fps={30} durationInFrames={2} component={Raster3D} />,
]);
"##;

const HIGH_RES_VOLUME_APP: &str = r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, Light, Scene3D, Volume3D } from "supermotion";

function VolumeShot() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0f172a" }}>
      <Scene3D width={1920} height={1080} camera={{ position: [0, 0, 5], target: [0, 0, 0] }} environment="studio">
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Volume3D kind="cloud" size={[2, 2, 2]} steps={96} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="vol" width={1920} height={1080} fps={30} durationInFrames={1} component={VolumeShot} />);
"##;

#[test]
fn non_tty_cli_blocks_cpu_path_tracing_and_caustics_across_commands_and_allows_opt_in() {
    let dir = tempfile::tempdir().expect("tempdir");
    let caustics = write_app(dir.path(), "caustics.tsx", PATH_CAUSTICS_APP);
    let simple = write_app(dir.path(), "simple.tsx", PATH_SIMPLE_APP);

    let blocked_still = dir.path().join("blocked.png");
    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args(["still", caustics.to_str().unwrap(), "-o", blocked_still.to_str().unwrap(), "--renderer", "cpu"])
        .output()
        .expect("runs still");
    assert!(!out.status.success(), "must refuse non-tty cpu path+caustics");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("ERR_MOTION_SLOW_CPU"), "{stderr}");
    assert!(stderr.contains("path tracing (1 samples, 1 bounces)"), "{stderr}");
    assert!(stderr.contains("caustics (photon mapping)"), "{stderr}");
    assert!(stderr.contains("--allow-slow-cpu"), "{stderr}");
    assert!(stderr.contains("--renderer gpu"), "{stderr}");
    assert!(!blocked_still.exists());

    let json_still = dir.path().join("json.png");
    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args([
            "still",
            simple.to_str().unwrap(),
            "-o",
            json_still.to_str().unwrap(),
            "--renderer",
            "cpu",
            "--json",
        ])
        .output()
        .expect("runs still --json");
    assert!(!out.status.success(), "must refuse --json cpu path");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed: Value = serde_json::from_str(stdout.trim()).expect("valid JSON error");
    assert_eq!(parsed["type"], "error");
    assert_eq!(parsed["code"], "ERR_MOTION_SLOW_CPU");
    assert!(parsed["message"].as_str().is_some_and(|m| m.contains("path tracing")), "{parsed}");

    let allowed_still = dir.path().join("allowed.png");
    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args([
            "still",
            simple.to_str().unwrap(),
            "-o",
            allowed_still.to_str().unwrap(),
            "--renderer",
            "cpu",
            "--allow-slow-cpu",
        ])
        .output()
        .expect("runs still --allow-slow-cpu");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(allowed_still.is_file());

    let env_still = dir.path().join("env.png");
    let out = Command::new(binary())
        .env("SUPERMOTION_ALLOW_SLOW_CPU", "1")
        .args(["still", simple.to_str().unwrap(), "-o", env_still.to_str().unwrap(), "--renderer", "cpu"])
        .output()
        .expect("runs still with env");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(env_still.is_file());

    let frames_dir = dir.path().join("frames");
    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args(["frames", simple.to_str().unwrap(), "-o", frames_dir.to_str().unwrap(), "--renderer", "cpu"])
        .output()
        .expect("runs frames");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ERR_MOTION_SLOW_CPU"));

    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args([
            "frames",
            simple.to_str().unwrap(),
            "-o",
            frames_dir.to_str().unwrap(),
            "--renderer",
            "cpu",
            "--allow-slow-cpu",
        ])
        .output()
        .expect("runs frames --allow-slow-cpu");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let strip_png = dir.path().join("strip.png");
    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args([
            "strip",
            simple.to_str().unwrap(),
            "-o",
            strip_png.to_str().unwrap(),
            "--count",
            "2",
            "--renderer",
            "cpu",
        ])
        .output()
        .expect("runs strip");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ERR_MOTION_SLOW_CPU"));

    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args([
            "strip",
            simple.to_str().unwrap(),
            "-o",
            strip_png.to_str().unwrap(),
            "--count",
            "2",
            "--renderer",
            "cpu",
            "--allow-slow-cpu",
        ])
        .output()
        .expect("runs strip --allow-slow-cpu");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(strip_png.is_file());

    let null_video = dir.path().join("out.mp4");
    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args([
            "render",
            simple.to_str().unwrap(),
            "-o",
            null_video.to_str().unwrap(),
            "--encoder",
            "null",
            "--renderer",
            "cpu",
        ])
        .output()
        .expect("runs render");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ERR_MOTION_SLOW_CPU"));

    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args([
            "render",
            simple.to_str().unwrap(),
            "-o",
            null_video.to_str().unwrap(),
            "--encoder",
            "null",
            "--renderer",
            "cpu",
            "--allow-slow-cpu",
        ])
        .output()
        .expect("runs render --allow-slow-cpu");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn non_tty_cli_blocks_high_res_cpu_volume_and_leaves_lightweight_scenes_unrestricted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let volume = write_app(dir.path(), "volume.tsx", HIGH_RES_VOLUME_APP);
    let light = write_app(dir.path(), "light.tsx", LIGHTWEIGHT_2D_AND_3D_APP);

    let blocked = dir.path().join("vol.png");
    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args(["still", volume.to_str().unwrap(), "-o", blocked.to_str().unwrap(), "--renderer", "cpu"])
        .output()
        .expect("runs volume still");
    assert!(!out.status.success(), "1080p Volume3D on CPU must be blocked");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("ERR_MOTION_SLOW_CPU"), "{stderr}");
    assert!(stderr.contains("Volume3D (96 steps)"), "{stderr}");
    assert!(stderr.contains("1920x1080"), "{stderr}");
    assert!(!blocked.exists());

    for composition in ["flat2d", "raster3d"] {
        let out_png = dir.path().join(format!("{composition}.png"));
        let out = Command::new(binary())
            .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
            .args([
                "still",
                light.to_str().unwrap(),
                "--composition",
                composition,
                "-o",
                out_png.to_str().unwrap(),
                "--renderer",
                "cpu",
            ])
            .output()
            .expect("runs lightweight still");
        assert!(out.status.success(), "{composition}: {}", String::from_utf8_lossy(&out.stderr));
        assert!(out_png.is_file());
    }
}
