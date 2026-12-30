use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use nsh_core::{ApproxTextEngine, MountItem, Points, Size};
use nsh_media::LoopCurve;
#[cfg(unix)]
use serde_json::Value;
use serde_json::json;
use supermotion::{Driver, StillJob, compile, compositions, render_still};

struct Picture {
    width: usize,
    channels: usize,
    pixels: Vec<u8>,
}

impl Picture {
    fn rgb(&self, x: usize, y: usize) -> [u8; 3] {
        let offset = (y * self.width + x) * self.channels;
        [self.pixels[offset], self.pixels[offset + 1], self.pixels[offset + 2]]
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/voice").join(name)
}

fn scratch() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("supermotion-test-voice-").tempdir().expect("a temp dir")
}

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_supermotion")).current_dir(dir).args(args).output().expect("the CLI starts")
}

fn words_of(output: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

fn write_script(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).expect("the script is written");
}

#[cfg(unix)]
fn fake_engine(dir: &Path) -> String {
    std::fs::copy(fixture("tone.wav"), dir.join("tone.wav")).expect("the tone is copied");
    let script = "#!/bin/sh\nprintf '%s|%s\\n' \"$2\" \"$3\" >> \"$1\"\ncp \"$(dirname \"$0\")/tone.wav\" \"$4\"\n";
    std::fs::write(dir.join("fake-engine.sh"), script).expect("the fake engine is written");
    format!("sh {}/fake-engine.sh {}/calls.log {{voice}} {{text}} {{out}}", dir.display(), dir.display())
}

#[cfg(unix)]
fn calls(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("calls.log")).unwrap_or_default().lines().map(str::to_owned).collect()
}

#[cfg(unix)]
fn timings_of(dir: &Path) -> Value {
    let text = std::fs::read_to_string(dir.join("voice.json")).expect("the timings are written");
    serde_json::from_str(&text).expect("the timings are JSON")
}

#[cfg(unix)]
#[test]
fn scenes_are_joined_with_pauses_and_timed_from_the_audio() {
    let dir = scratch();
    let template = fake_engine(dir.path());
    write_script(dir.path(), "talk.txt", "Hello there, friend.\n\nSecond scene here.\n");
    let output =
        cli(dir.path(), &["voice", "talk.txt", "-o", "voice.wav", "--engine", "command", "--command", &template]);
    assert!(output.status.success(), "{}", words_of(&output));
    assert_eq!(calls(dir.path()), ["|Hello there, friend.", "|Second scene here."]);
    let timings = timings_of(dir.path());
    let duration = timings["duration"].as_f64().expect("a duration");
    assert!((duration - 1.1).abs() < 0.01, "0.3 s, a 0.5 s pause and 0.3 s: {timings}");
    let scenes = timings["scenes"].as_array().expect("scenes");
    assert_eq!(scenes.len(), 2);
    assert_eq!(scenes[0]["id"], "scene-1");
    let second_start = scenes[1]["start"].as_f64().expect("a start");
    assert!((second_start - 0.8).abs() < 0.01, "{timings}");
    let words = scenes[0]["words"].as_array().expect("words");
    assert_eq!(words.len(), 3, "{timings}");
    assert_eq!(words[0]["text"], "Hello");
    assert_eq!(words[0]["startMs"], 0);
    let wav = std::fs::read(dir.path().join("voice.wav")).expect("the WAV");
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(wav.len(), 44 + 52_800 * 2, "48 kHz mono 16-bit for 1.1 s");
}

#[cfg(unix)]
#[test]
fn a_json_scene_sets_its_pause_and_its_voice_reaches_the_engine() {
    let dir = scratch();
    let template = fake_engine(dir.path());
    write_script(
        dir.path(),
        "talk.json",
        r#"[{"id":"one","text":"First line.","pauseAfter":2},{"id":"two","text":"Second line.","voice":"Alex"}]"#,
    );
    let output =
        cli(dir.path(), &["voice", "talk.json", "-o", "voice.wav", "--engine", "command", "--command", &template]);
    assert!(output.status.success(), "{}", words_of(&output));
    assert_eq!(calls(dir.path()), ["|First line.", "Alex|Second line."]);
    let timings = timings_of(dir.path());
    let scenes = timings["scenes"].as_array().expect("scenes");
    assert_eq!(scenes[0]["id"], "one");
    let second_start = scenes[1]["start"].as_f64().expect("a start");
    assert!((second_start - 2.3).abs() < 0.01, "0.3 s, then the 2 s pause: {timings}");
}

#[cfg(unix)]
#[test]
fn an_unchanged_scene_is_read_from_the_cache_and_not_synthesised_again() {
    let dir = scratch();
    let template = fake_engine(dir.path());
    write_script(dir.path(), "talk.txt", "Cached line here.\n");
    let run =
        || cli(dir.path(), &["voice", "talk.txt", "-o", "voice.wav", "--engine", "command", "--command", &template]);
    let first = run();
    assert!(first.status.success(), "{}", words_of(&first));
    assert!(words_of(&first).contains("0 from the cache"), "{}", words_of(&first));
    let fresh_wav = std::fs::read(dir.path().join("voice.wav")).expect("the first WAV");
    let second = run();
    assert!(second.status.success(), "{}", words_of(&second));
    assert!(words_of(&second).contains("1 from the cache"), "{}", words_of(&second));
    assert_eq!(calls(dir.path()), ["|Cached line here."]);
    let cached_wav = std::fs::read(dir.path().join("voice.wav")).expect("the second WAV");
    assert_eq!(cached_wav, fresh_wav, "a scene from the cache gives the same WAV as a fresh one");
    let entries: Vec<String> = std::fs::read_dir(dir.path().join(".supermotion/voice-cache"))
        .expect("the cache lives in .supermotion")
        .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(entries[0].ends_with(".wav") && !entries[0].ends_with(".synth.wav"), "{entries:?}");
}

#[cfg(unix)]
#[test]
fn a_failed_engine_run_leaves_no_audio_behind_in_the_cache() {
    let dir = scratch();
    std::fs::copy(fixture("tone.wav"), dir.path().join("tone.wav")).expect("the tone is copied");
    let script = "#!/bin/sh\ncp \"$(dirname \"$0\")/tone.wav\" \"$3\"\nexit 3\n";
    std::fs::write(dir.path().join("failing-engine.sh"), script).expect("the failing engine is written");
    let template = format!("sh {}/failing-engine.sh {{voice}} {{text}} {{out}}", dir.path().display());
    write_script(dir.path(), "talk.txt", "This engine fails.\n");
    let output =
        cli(dir.path(), &["voice", "talk.txt", "-o", "voice.wav", "--engine", "command", "--command", &template]);
    assert!(!output.status.success());
    assert!(!dir.path().join("voice.wav").exists());
    let leftovers = std::fs::read_dir(dir.path().join(".supermotion/voice-cache"))
        .expect("the cache lives in .supermotion")
        .count();
    assert_eq!(leftovers, 0, "a failed run must not leave its raw audio in the cache");
}

#[test]
fn the_wav_and_the_timings_must_be_other_files_than_the_script() {
    let dir = scratch();
    write_script(dir.path(), "talk.txt", "Words here.\n");
    let over_script = cli(dir.path(), &["voice", "talk.txt", "-o", "talk.txt"]);
    assert!(!over_script.status.success());
    assert!(words_of(&over_script).contains("is the script"), "{}", words_of(&over_script));
    let timings_over_script = cli(dir.path(), &["voice", "talk.txt", "-o", "voice.wav", "--timings", "./talk.txt"]);
    assert!(!timings_over_script.status.success());
    assert!(words_of(&timings_over_script).contains("is the script"), "{}", words_of(&timings_over_script));
    let same_file = cli(dir.path(), &["voice", "talk.txt", "-o", "voice.json", "--timings", "voice.json"]);
    assert!(!same_file.status.success());
    assert!(words_of(&same_file).contains("same file"), "{}", words_of(&same_file));
    assert_eq!(std::fs::read_to_string(dir.path().join("talk.txt")).expect("the script"), "Words here.\n");
    assert!(!dir.path().join("voice.wav").exists());
}

#[cfg(unix)]
#[test]
fn a_symlink_to_the_script_is_refused_as_the_output() {
    let dir = scratch();
    write_script(dir.path(), "talk.txt", "Words here.\n");
    std::os::unix::fs::symlink(dir.path().join("talk.txt"), dir.path().join("link.txt")).expect("the symlink is made");
    let output = cli(dir.path(), &["voice", "talk.txt", "-o", "link.txt"]);
    assert!(!output.status.success());
    assert!(words_of(&output).contains("is the script"), "{}", words_of(&output));
    assert_eq!(std::fs::read_to_string(dir.path().join("talk.txt")).expect("the script"), "Words here.\n");
}

#[test]
fn a_script_is_not_overwritten_by_default_timings_that_differ_only_in_case() {
    let dir = scratch();
    let script = r#"[{"id":"a","text":"Words here."}]"#;
    write_script(dir.path(), "Talk.JSON", script);
    if !dir.path().join("talk.json").exists() {
        return;
    }
    let output = cli(dir.path(), &["voice", "Talk.JSON", "-o", "talk.wav"]);
    assert!(!output.status.success());
    assert!(words_of(&output).contains("is the script"), "{}", words_of(&output));
    assert_eq!(std::fs::read_to_string(dir.path().join("Talk.JSON")).expect("the script"), script);
}

#[cfg(target_os = "macos")]
#[test]
fn say_takes_a_listed_voice_by_its_short_name_in_any_case() {
    let dir = scratch();
    write_script(dir.path(), "talk.txt", "Words here.\n");
    let output = cli(dir.path(), &["voice", "talk.txt", "-o", "voice.wav", "--engine", "say", "--voice", "samantha"]);
    assert!(output.status.success(), "{}", words_of(&output));
    assert!(dir.path().join("voice.wav").is_file());
}

#[cfg(target_os = "macos")]
#[test]
fn say_refuses_a_voice_it_does_not_have_before_it_writes_anything() {
    let dir = scratch();
    write_script(dir.path(), "talk.txt", "Words here.\n");
    let output =
        cli(dir.path(), &["voice", "talk.txt", "-o", "voice.wav", "--engine", "say", "--voice", "NoSuchVoiceXyz"]);
    assert!(!output.status.success());
    assert!(words_of(&output).contains("NoSuchVoiceXyz"), "{}", words_of(&output));
    assert!(!dir.path().join("voice.wav").exists());
}

#[cfg(unix)]
#[test]
fn text_with_quotes_and_command_substitution_reaches_the_engine_as_plain_text() {
    let dir = scratch();
    let template = fake_engine(dir.path());
    let line = r#"He said "hi"; then $(touch pwned) and more ok."#;
    write_script(dir.path(), "talk.txt", &format!("{line}\n"));
    let output =
        cli(dir.path(), &["voice", "talk.txt", "-o", "voice.wav", "--engine", "command", "--command", &template]);
    assert!(output.status.success(), "{}", words_of(&output));
    assert_eq!(calls(dir.path()), [format!("|{line}")]);
    assert!(!dir.path().join("pwned").exists(), "the text was run as a command");
}

#[test]
fn a_rate_outside_the_engines_range_is_refused_before_anything_is_written() {
    let dir = scratch();
    write_script(dir.path(), "talk.txt", "Words here.\n");
    let output = cli(dir.path(), &["voice", "talk.txt", "-o", "voice.wav", "--rate", "5"]);
    assert!(!output.status.success());
    assert!(words_of(&output).contains("from 50 to 600"), "{}", words_of(&output));
    assert!(!dir.path().join("voice.wav").exists());
}

#[test]
fn auto_without_a_speech_tool_names_the_way_out() {
    let dir = scratch();
    write_script(dir.path(), "talk.txt", "Words here.\n");
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .current_dir(dir.path())
        .env("PATH", "")
        .args(["voice", "talk.txt", "-o", "voice.wav"])
        .output()
        .expect("the CLI starts");
    assert!(!output.status.success());
    assert!(words_of(&output).contains("--engine command"), "{}", words_of(&output));
}

#[cfg(unix)]
fn long_tone(dir: &Path, seconds: u32) {
    let samples = 48_000 * seconds;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 2).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&[16, 0, 0, 0, 1, 0, 1, 0]);
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&96_000u32.to_le_bytes());
    wav.extend_from_slice(&[2, 0, 16, 0]);
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples * 2).to_le_bytes());
    for index in 0..samples {
        let value = (f64::from(index) * 440.0 * std::f64::consts::TAU / 48_000.0).sin() * 16_000.0;
        wav.extend_from_slice(&(value as i16).to_le_bytes());
    }
    std::fs::write(dir.join("tone.wav"), wav).expect("the tone is written");
}

#[cfg(unix)]
fn word_times(scene: &Value) -> Vec<(String, i64, i64)> {
    scene["words"]
        .as_array()
        .expect("words")
        .iter()
        .map(|word| {
            let time = |key: &str| word[key].as_i64().expect("a time");
            (word["text"].as_str().expect("a text").to_owned(), time("startMs"), time("endMs"))
        })
        .collect()
}

#[cfg(unix)]
fn aligned_voice(dir: &Path, script: &str, template: &str, heard: Vec<Value>) -> Output {
    std::fs::write(dir.join("heard.json"), json!({ "transcription": heard }).to_string()).expect("heard");
    std::fs::write(dir.join("fake-transcriber.sh"), "#!/bin/sh\ncp \"$(dirname \"$0\")/heard.json\" \"$2\"\n")
        .expect("the fake transcriber is written");
    let listen = format!("sh {}/fake-transcriber.sh {{audio}} {{out}}", dir.display());
    cli(
        dir,
        &[
            "voice",
            script,
            "-o",
            "voice.wav",
            "--engine",
            "command",
            "--command",
            template,
            "--align",
            "--align-command",
            &listen,
        ],
    )
}

#[cfg(unix)]
#[test]
fn every_aligned_word_lasts_even_when_it_is_unheard_or_heard_with_no_length() {
    for (script, heard) in [
        ("Um hello world", vec![(" hello", 0, 500), (" world", 500, 900)]),
        ("hello world", vec![(" hello", 500, 500)]),
        ("one two three", vec![(" one", 0, 700), (" two", 700, 700), (" three", 700, 1200)]),
        ("hello um", vec![(" hello", 0, 2000)]),
    ] {
        let dir = scratch();
        let template = fake_engine(dir.path());
        long_tone(dir.path(), 2);
        write_script(dir.path(), "talk.txt", script);
        let heard =
            heard.iter().map(|(text, from, to)| json!({"text": text, "offsets": {"from": from, "to": to}})).collect();
        let output = aligned_voice(dir.path(), "talk.txt", &template, heard);
        assert!(output.status.success(), "{}", words_of(&output));
        let words = word_times(&timings_of(dir.path())["scenes"][0]);
        let mut after = 0;
        for (text, start, end) in &words {
            assert!(*start >= after && end - start >= 40 && *end <= 2000, "{script}: {text} in {words:?}");
            after = *end;
        }
    }
}

#[cfg(unix)]
#[test]
fn aligned_words_take_the_heard_times_and_a_missed_word_is_placed_between_them() {
    let dir = scratch();
    let template = fake_engine(dir.path());
    long_tone(dir.path(), 4);
    write_script(
        dir.path(),
        "talk.json",
        r#"[{"id":"one","text":"One, two three four."},{"id":"two","text":"Five six"}]"#,
    );
    let heard: Vec<Value> = [
        (" one", 100, 400),
        (" Three", 2000, 2500),
        (" four", 2500, 2900),
        (" five", 4700, 5000),
        (" sicks", 5000, 5400),
    ]
    .iter()
    .map(|(text, from, to)| json!({"text": text, "offsets": {"from": from, "to": to}}))
    .collect();
    let output = aligned_voice(dir.path(), "talk.json", &template, heard);
    assert!(output.status.success(), "{}", words_of(&output));
    let timings = timings_of(dir.path());
    assert_eq!(timings["wordTiming"], "aligned");
    let first = word_times(&timings["scenes"][0]);
    assert_eq!(first[0], ("One,".to_owned(), 100, 400));
    assert_eq!(first[1], ("two".to_owned(), 400, 2000), "the missed word fills the gap");
    assert_eq!(first[2], ("three".to_owned(), 2000, 2500));
    assert_eq!(first[3], ("four.".to_owned(), 2500, 2900));
    let second = word_times(&timings["scenes"][1]);
    assert_eq!(second[0], ("Five".to_owned(), 4700, 5000));
    assert_eq!(second[1], ("six".to_owned(), 5000, 8500), "a misheard last word runs to the scene's end");
}

#[cfg(unix)]
#[test]
fn a_scene_longer_than_its_max_seconds_is_sped_up_to_fit() {
    let dir = scratch();
    let template = fake_engine(dir.path());
    long_tone(dir.path(), 4);
    let run = |script: &str, out: &str| {
        write_script(dir.path(), "talk.json", script);
        cli(dir.path(), &["voice", "talk.json", "-o", out, "--engine", "command", "--command", &template])
    };
    let plain = run(r#"[{"id":"intro","text":"one two three four"}]"#, "voice.wav");
    assert!(plain.status.success(), "{}", words_of(&plain));
    let before = word_times(&timings_of(dir.path())["scenes"][0]);
    let fitted = run(r#"[{"id":"intro","text":"one two three four","maxSeconds":3.5}]"#, "voice.wav");
    assert!(fitted.status.success(), "{}", words_of(&fitted));
    let timings = timings_of(dir.path());
    assert_eq!(timings["duration"], 3.5);
    assert_eq!(std::fs::metadata(dir.path().join("voice.wav")).expect("the WAV").len(), 44 + 168_000 * 2);
    for (long, short) in before.iter().zip(word_times(&timings["scenes"][0])) {
        assert!((short.2 as f64 - long.2 as f64 * 0.875).abs() <= 1.0, "{before:?} {timings}");
    }
    let refused = run(r#"[{"id":"intro","text":"one two three four","maxSeconds":3}]"#, "short.wav");
    assert!(!refused.status.success());
    let text = words_of(&refused);
    assert!(text.contains(r#"scene "intro" is 4.0 s; it cannot fit 3 s at 1.25x"#), "{text}");
    assert!(!dir.path().join("short.wav").exists());
}

#[cfg(unix)]
#[test]
fn whisper_words_become_captions_in_each_format() {
    let dir = scratch();
    std::fs::copy(fixture("tone.wav"), dir.path().join("audio.wav")).expect("the audio is copied");
    std::fs::copy(fixture("whisper-cli.json"), dir.path().join("whisper-cli.json")).expect("the transcript is copied");
    let script = "#!/bin/sh\ncp \"$(dirname \"$0\")/whisper-cli.json\" \"$2\"\n";
    std::fs::write(dir.path().join("fake-transcriber.sh"), script).expect("the fake transcriber is written");
    let template = format!("sh {}/fake-transcriber.sh {{audio}} {{out}}", dir.path().display());
    let srt = cli(
        dir.path(),
        &["transcribe", "audio.wav", "-o", "captions.srt", "--engine", "command", "--command", &template],
    );
    assert!(srt.status.success(), "{}", words_of(&srt));
    let text = std::fs::read_to_string(dir.path().join("captions.srt")).expect("the SRT");
    assert!(text.contains("1\n00:00:00,120 --> 00:00:01,100\nHello world,\n"), "{text}");
    assert!(text.contains("2\n00:00:02,000 --> 00:00:02,600\nagain.\n"), "{text}");
    let vtt = cli(
        dir.path(),
        &["transcribe", "audio.wav", "-o", "captions.vtt", "--engine", "command", "--command", &template],
    );
    assert!(vtt.status.success(), "{}", words_of(&vtt));
    let text = std::fs::read_to_string(dir.path().join("captions.vtt")).expect("the WebVTT");
    assert!(text.starts_with("WEBVTT\n\n00:00:00.120 --> 00:00:01.100\n"), "{text}");
    let json = cli(
        dir.path(),
        &["transcribe", "audio.wav", "-o", "captions.json", "--engine", "command", "--command", &template],
    );
    assert!(json.status.success(), "{}", words_of(&json));
    let words: Value = serde_json::from_str(&std::fs::read_to_string(dir.path().join("captions.json")).expect("JSON"))
        .expect("the captions are JSON");
    assert_eq!(
        words,
        json!([
            {"text": "Hello", "startMs": 120, "endMs": 540},
            {"text": "world,", "startMs": 540, "endMs": 1100},
            {"text": "again.", "startMs": 2000, "endMs": 2600},
        ])
    );
}

#[test]
fn transcribe_without_a_transcriber_names_both_and_writes_nothing() {
    let dir = scratch();
    let audio = fixture("tone.wav");
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .current_dir(dir.path())
        .env("PATH", "")
        .args(["transcribe", audio.to_str().expect("a UTF-8 path"), "-o", "captions.json"])
        .output()
        .expect("the CLI starts");
    assert!(!output.status.success());
    let text = words_of(&output);
    assert!(text.contains("whisper-cli") && text.contains("openai whisper"), "{text}");
    assert!(!dir.path().join("captions.json").exists());
}

fn still(frame: u32, src: &Path) -> Picture {
    let dir = scratch();
    let out = dir.path().join("frame.png");
    let mut job = StillJob::new(fixture("narration.tsx"), &out);
    job.composition = Some("narration".to_owned());
    job.frame = frame;
    job.props = Some(json!({ "src": src.display().to_string() }));
    render_still(&job).expect("the still renders");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let (width, height) = (reader.info().width as usize, reader.info().height as usize);
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    reader.next_frame(&mut pixels).expect("pixels");
    let channels = pixels.len() / (width * height);
    Picture { width, channels, pixels }
}

fn is_red(colour: [u8; 3]) -> bool {
    colour[0] > 200 && colour[1] < 60 && colour[2] < 60
}

fn is_green(colour: [u8; 3]) -> bool {
    colour[1] > 200 && colour[0] < 60 && colour[2] < 60
}

#[test]
fn each_narration_scene_mounts_only_in_its_own_frames() {
    let src = fixture("tone.wav");
    let red_box = (200, 200);
    let green_box = (500, 200);
    let first = still(0, &src);
    assert!(is_red(first.rgb(red_box.0, red_box.1)), "scene a shows at frame 0");
    assert!(!is_green(first.rgb(green_box.0, green_box.1)), "scene b waits for its frame");
    let last_of_a = still(29, &src);
    assert!(is_red(last_of_a.rgb(red_box.0, red_box.1)), "scene a runs through frame 29");
    assert!(!is_green(last_of_a.rgb(green_box.0, green_box.1)));
    let first_of_b = still(30, &src);
    assert!(is_green(first_of_b.rgb(green_box.0, green_box.1)), "scene b starts at frame 30 (1.0 s)");
    assert!(!is_red(first_of_b.rgb(red_box.0, red_box.1)), "scene a has ended");
    let end = still(59, &src);
    assert!(is_green(end.rgb(green_box.0, green_box.1)), "scene b runs through frame 59");
}

#[test]
fn a_words_spelling_gives_mouth_shapes_that_weigh_into_each_frame() {
    let bundle = compile(&fixture("lipsync.tsx")).expect("compiles");
    let mut driver =
        Driver::start(&bundle, Size::new(Points(320.0), Points(180.0)), 1.0, ApproxTextEngine).expect("starts");
    driver.select(Some("lipsync")).expect("selects");
    let shown: Vec<String> = driver
        .step(0)
        .expect("steps")
        .batches
        .iter()
        .flat_map(|batch| batch.items.iter())
        .filter_map(|item| match item {
            MountItem::Text { text, .. } => Some(text.text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        shown,
        [
            "closed 1000-1100, open 1100-1300, closed 1300-1400",
            "rest 1.00 / open 1.00 / rest 1.00",
            "open 0.50 closed 0.50 / open 1.00 / rest 0.50 closed 0.50",
            "Make=closed open; the=teeth wide; moon,=closed round; five=teeth wide teeth; she=round wide; \
             Été=wide; 2026=open; ...=",
        ]
    );
}

#[test]
fn the_voice_example_runs_as_long_as_its_narration() {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/features/voice.tsx");
    let found = compositions(&example).expect("the example's compositions");
    let meta = found.iter().find(|meta| meta.id == "voice").expect("the voice composition");
    assert_eq!(meta.duration_in_frames, 91, "the 3.02 s narration rounds up to 91 frames");
}

#[test]
fn narration_duration_and_scene_sequence_size_their_compositions() {
    let found = compositions(&fixture("narration.tsx")).expect("the compositions");
    let length = |id: &str| {
        found.iter().find(|meta| meta.id == id).map(|meta| meta.duration_in_frames).expect("a composition by that id")
    };
    assert_eq!(length("narration-length"), 60, "2.0 s at 30 fps");
    assert_eq!(length("narration-series"), 70, "two 40-frame slots, the second starting at frame 30");
}

#[test]
fn narration_passes_its_mix_options_to_its_sound() {
    let bundle = compile(&fixture("narration-mix.tsx")).expect("compiles");
    let mut driver =
        Driver::start(&bundle, Size::new(Points(320.0), Points(180.0)), 1.0, ApproxTextEngine).expect("starts");
    driver.select(None).expect("selects");
    driver.step(0).expect("steps");
    let clips = driver.mix_clips();
    assert_eq!(clips.len(), 1, "one sound");
    let mix = &clips[0].mix;
    assert!(mix.voice && !mix.preserve_pitch, "{mix:?}");
    assert_eq!((mix.stream_index, mix.loop_curve), (1, LoopCurve::Repeat));
    assert_eq!(mix.duck.map(|duck| duck.depth_db), Some(-6.0));
}

#[test]
fn narration_defaults_voice_to_true_and_allows_omitting_timings() {
    let bundle = compile(&fixture("narration-bare.tsx")).expect("compiles");
    let mut driver =
        Driver::start(&bundle, Size::new(Points(320.0), Points(180.0)), 1.0, ApproxTextEngine).expect("starts");
    driver.select(Some("bare")).expect("selects bare");
    driver.step(0).expect("steps bare");
    let clips = driver.mix_clips();
    assert_eq!(clips.len(), 1, "one narration clip");
    assert!(clips[0].mix.voice, "Narration defaults voice to true");

    let mut non_voice =
        Driver::start(&bundle, Size::new(Points(320.0), Points(180.0)), 1.0, ApproxTextEngine).expect("starts");
    non_voice.select(Some("non-voice")).expect("selects non-voice");
    non_voice.step(0).expect("steps non-voice");
    let non_voice_clips = non_voice.mix_clips();
    assert_eq!(non_voice_clips.len(), 1, "one clip");
    assert!(!non_voice_clips[0].mix.voice, "explicit voice={{false}} is respected");
}

#[cfg(unix)]
fn lipsync_with(dir: &Path, rhubarb: &Path, more: &[&str]) -> Output {
    let audio = fixture("tone.wav");
    Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .current_dir(dir)
        .env("RHUBARB", rhubarb)
        .args(["lipsync", audio.to_str().expect("a UTF-8 path"), "-o", "cues.json"])
        .args(more)
        .output()
        .expect("the CLI starts")
}

#[cfg(unix)]
#[test]
fn lipsync_writes_what_rhubarb_hears_in_our_mouth_shapes() {
    let dir = scratch();
    let output = lipsync_with(dir.path(), &fixture("fake-rhubarb.sh"), &[]);
    assert!(output.status.success(), "{}", words_of(&output));
    assert_eq!(calls(dir.path()), ["-f json -q -o", "RIFF"]);
    let text = std::fs::read_to_string(dir.path().join("cues.json")).expect("the cues are written");
    let cue = |from: u32, to: u32, shape: &str| json!({"fromMs": from, "toMs": to, "shape": shape});
    assert_eq!(
        serde_json::from_str::<Value>(&text).expect("the cues are JSON"),
        json!({
            "kind": "supermotion-mouth-cues",
            "version": 1,
            "cues": [
                cue(50, 150, "closed"),
                cue(150, 290, "teeth"),
                cue(290, 400, "wide"),
                cue(400, 550, "open"),
                cue(550, 700, "round"),
                cue(700, 800, "open"),
            ],
        })
    );
}

#[cfg(unix)]
#[test]
fn lipsync_picks_the_recognizer_by_language_and_passes_the_script_on() {
    for (more, passed) in [
        (&["--language", "de"][..], &["-r phonetic"][..]),
        (&["--language", "en-GB"][..], &[][..]),
        (&["--script", "words.txt"][..], &["-d words.txt"][..]),
        (&["--language", "pt_BR", "--script", "words.txt"][..], &["-r phonetic -d words.txt"][..]),
    ] {
        let dir = scratch();
        std::fs::write(dir.path().join("words.txt"), "hello there").expect("the script is written");
        let output = lipsync_with(dir.path(), &fixture("fake-rhubarb.sh"), more);
        assert!(output.status.success(), "{more:?}: {}", words_of(&output));
        assert_eq!(calls(dir.path())[2..], *passed, "{more:?}");
    }
    let dir = scratch();
    let output = lipsync_with(dir.path(), &fixture("fake-rhubarb.sh"), &["--script", "gone.txt"]);
    assert!(!output.status.success());
    assert!(words_of(&output).contains("no script at gone.txt"), "{}", words_of(&output));
}

#[cfg(unix)]
#[test]
fn lipsync_refuses_to_write_its_cues_over_the_recording() {
    let dir = scratch();
    let recording = std::fs::read(fixture("tone.wav")).expect("the fixture reads");
    std::fs::write(dir.path().join("same.wav"), &recording).expect("a copy is written");
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .current_dir(dir.path())
        .env("RHUBARB", fixture("fake-rhubarb.sh"))
        .args(["lipsync", "same.wav", "-o", "./same.wav"])
        .output()
        .expect("the CLI starts");
    assert!(!output.status.success(), "{}", words_of(&output));
    assert!(words_of(&output).contains("is the recording"), "{}", words_of(&output));
    assert_eq!(std::fs::read(dir.path().join("same.wav")).expect("the recording is still there"), recording);
}

#[cfg(unix)]
#[test]
fn lipsync_without_rhubarb_says_how_to_get_it_and_writes_nothing() {
    let dir = scratch();
    let audio = fixture("tone.wav");
    let output = Command::new(env!("CARGO_BIN_EXE_supermotion"))
        .current_dir(dir.path())
        .env("PATH", "")
        .env_remove("RHUBARB")
        .args(["lipsync", audio.to_str().expect("a UTF-8 path"), "-o", "cues.json"])
        .output()
        .expect("the CLI starts");
    assert!(!output.status.success());
    let text = words_of(&output);
    assert!(text.contains("Rhubarb Lip Sync") && text.contains("RHUBARB"), "{text}");
    assert!(!dir.path().join("cues.json").exists());
}
