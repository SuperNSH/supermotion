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

const VOLUME_STILL_APP: &str = r##"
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

const DOF_SSAO_STILL_APP: &str = r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, Light, Mesh, Scene3D } from "supermotion";

function Shot() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0f172a" }}>
      <Scene3D
        width={1080}
        height={1920}
        camera={{ position: [0, 0, 5], target: [0, 0, 0] }}
        environment="studio"
        ssao={{ radius: 0.5, intensity: 1.0 }}
        dof={{ focusDistance: 4, aperture: 0.8, maxBlur: 0.04 }}
      >
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh geometry="sphere" args={[0.8]} material={{ color: "#38bdf8", roughness: 0.4 }} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="shot" width={1080} height={1920} fps={30} durationInFrames={1} component={Shot} />);
"##;

const DOF_SSAO_VIDEO_APP: &str = r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, Light, Mesh, Scene3D } from "supermotion";

function Shot() {
  return (
    <AbsoluteFill style={{ backgroundColor: "#0f172a" }}>
      <Scene3D
        width={1080}
        height={1920}
        camera={{ position: [0, 0, 5], target: [0, 0, 0] }}
        environment="studio"
        ssao={{ radius: 0.5, intensity: 1.0 }}
        dof={{ focusDistance: 4, aperture: 0.8, maxBlur: 0.04 }}
      >
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh geometry="sphere" args={[0.8]} material={{ color: "#38bdf8", roughness: 0.4 }} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="shot" width={1080} height={1920} fps={30} durationInFrames={300} component={Shot} />);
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
    assert!(stderr.contains("path tracing (1 samples, 1 bounces, denoise)"), "{stderr}");
    assert!(stderr.contains("caustics (photon mapping)"), "{stderr}");
    assert!(stderr.contains("--allow-slow-cpu"), "{stderr}");
    assert!(stderr.contains("--renderer gpu"), "{stderr}");
    assert!(!blocked_still.exists());

    let json_still = dir.path().join("json.png");
    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args(["still", simple.to_str().unwrap(), "-o", json_still.to_str().unwrap(), "--renderer", "cpu", "--json"])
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
fn non_tty_cli_allows_heavy_3d_stills_warns_once_for_videos_and_docs_exist() {
    let dir = tempfile::tempdir().expect("tempdir");
    let volume = write_app(dir.path(), "volume.tsx", VOLUME_STILL_APP);
    let dof_ssao_still = write_app(dir.path(), "dof_ssao_still.tsx", DOF_SSAO_STILL_APP);
    let dof_ssao_video = write_app(dir.path(), "dof_ssao_video.tsx", DOF_SSAO_VIDEO_APP);
    let light = write_app(dir.path(), "light.tsx", LIGHTWEIGHT_2D_AND_3D_APP);

    for (name, app) in [("vol", &volume), ("dof_ssao", &dof_ssao_still)] {
        let out_png = dir.path().join(format!("{name}.png"));
        let out = Command::new(binary())
            .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
            .args(["still", app.to_str().unwrap(), "-o", out_png.to_str().unwrap(), "--renderer", "cpu"])
            .output()
            .expect("runs heavy 3D still");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{name}: {stderr}");
        assert!(!stderr.contains("ERR_MOTION_SLOW_CPU"), "{name}: {stderr}");
        assert!(!stderr.contains("warning: slow CPU render"), "{name}: {stderr}");
        assert!(!stderr.contains("error:"), "{name}: {stderr}");
        assert!(out_png.is_file());
    }

    let null_video = dir.path().join("dof_ssao.mp4");
    let out = Command::new(binary())
        .env_remove("SUPERMOTION_ALLOW_SLOW_CPU")
        .args([
            "render",
            dof_ssao_video.to_str().unwrap(),
            "-o",
            null_video.to_str().unwrap(),
            "--encoder",
            "null",
            "--renderer",
            "cpu",
            "--concurrency",
            "1",
        ])
        .output()
        .expect("runs heavy 3D video");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(!stderr.contains("ERR_MOTION_SLOW_CPU"), "{stderr}");
    assert_eq!(stderr.matches("warning: slow CPU render").count(), 1, "{stderr}");
    assert!(stderr.contains("1080x1920, 300 frames"), "{stderr}");
    assert!(stderr.contains("depth of field (dof)"), "{stderr}");
    assert!(stderr.contains("SSAO ambient occlusion"), "{stderr}");
    assert!(stderr.contains("--renderer gpu"), "{stderr}");
    assert!(stderr.contains("--allow-slow-cpu"), "{stderr}");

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

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for rel in ["README.md", "skills/supermotion/reference/three.md", "skills/supermotion/SKILL.md"] {
        let doc = std::fs::read_to_string(root.join(rel)).expect("reads doc");
        assert!(doc.contains("--allow-slow-cpu"), "{rel} missing --allow-slow-cpu");
        assert!(doc.contains("ERR_MOTION_SLOW_CPU"), "{rel} missing ERR_MOTION_SLOW_CPU");
    }
}
