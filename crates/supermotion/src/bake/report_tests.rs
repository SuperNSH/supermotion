use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{RenderJob, cli::check_json, render, review};

fn composition(dir: &Path) -> PathBuf {
    let tag = dir.display().to_string();
    let entry = dir.join("report.tsx");
    let code = r##"
import { mount } from "nsh";
import { AbsoluteFill, Audio, Composition, Sequence, useBake } from "supermotion";

function Scene() {
  const pile = useBake("pile");
  return (
    <AbsoluteFill style={{ backgroundColor: "#204060" }}>
      {pile.events().map((event) => (
        <Sequence from={event.frame}>
          <Audio src="hit.wav" />
        </Sequence>
      ))}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="report" width={64} height={64} fps={30} durationInFrames={6} component={Scene}
    bakes={{ pile: { kind: "lines", tag: TAG, count: 2, step: [1, 0, 0] } }} />
));
"##;
    std::fs::write(&entry, code.replace("TAG", &json!(tag).to_string())).expect("writes the composition");
    std::fs::write(dir.join("hit.wav"), silence()).expect("writes the sound");
    entry
}

fn silence() -> Vec<u8> {
    let samples = 4800_u32;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + samples * 2).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend([1_u16, 1].iter().flat_map(|value| value.to_le_bytes()));
    wav.extend([48_000_u32, 96_000].iter().flat_map(|value| value.to_le_bytes()));
    wav.extend([2_u16, 16].iter().flat_map(|value| value.to_le_bytes()));
    wav.extend(b"data");
    wav.extend((samples * 2).to_le_bytes());
    wav.resize(wav.len() + samples as usize * 2, 0);
    wav
}

#[test]
fn check_json_lists_each_bake_and_whether_it_was_cached() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let source = review::Source::new(composition(dir.path()));
    let bakes = || check_json(&review::check(&source).expect("checks"), false)["bakes"].clone();
    for cached in [false, true] {
        let mut found = bakes();
        let ms = found[0].as_object_mut().and_then(|bake| bake.remove("ms"));
        assert!(ms.as_ref().is_some_and(Value::is_number), "{found} {ms:?}");
        let wanted =
            json!([{ "name": "pile", "kind": "lines", "frames": 6, "tracks": 1, "events": 1, "cached": cached }]);
        assert_eq!(found, wanted);
    }
}

#[test]
fn timings_say_how_long_the_bakes_took_and_how_many_were_cached() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut job = RenderJob::new(composition(dir.path()), dir.path().join("out.mp4"));
    job.null_encoder = true;
    job.timings = Some(dir.path().join("timings.json"));
    let timings = || -> Value {
        render(&job, |_| {}).expect("renders");
        let text = std::fs::read_to_string(dir.path().join("timings.json")).expect("timings");
        serde_json::from_str(&text).expect("JSON")
    };
    let first = timings();
    assert_eq!(first["bake_cached"], 0, "{first}");
    assert!(first["bake_ms"].as_f64().is_some_and(|ms| ms >= 50.0), "{first}");
    assert_eq!(timings()["bake_cached"], 1);
}
