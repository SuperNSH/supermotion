use std::path::PathBuf;

use nsh_media::Hardware;
use supermotion::{FrameSpan, RenderJob, StillJob, render, render_still};

fn still(props: Option<serde_json::Value>) -> Result<Vec<u8>, supermotion::Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let out = dir.path().join("kit.png");
    let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render/kit.tsx");
    let mut job = StillJob::new(entry, &out);
    job.props = props;
    render_still(&job)?;
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(out).expect("the still")));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    reader.next_frame(&mut pixels).expect("pixels");
    Ok(pixels)
}

#[test]
fn the_first_frame_already_has_the_answer() {
    let tone = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/showcase/assets/tone.wav");
    let pixels = still(Some(serde_json::json!({ "src": tone }))).expect("renders");
    let lit = pixels[..320 * 4].chunks(4).filter(|pixel| pixel[0] > 128).count();
    assert!(lit > 0, "the bar's width comes from the sound's length");
}

#[test]
fn a_question_that_fails_fails_the_render() {
    let error = still(Some(serde_json::json!({ "src": "missing.wav" }))).expect_err("there is no such file");
    assert!(error.to_string().contains("missing.wav"), "{error}");
}

#[test]
fn use_text_file_reads_a_plain_file_before_the_first_frame() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("nsh.json"), "{}").expect("nsh.json");
    std::fs::write(dir.path().join("color.txt"), "#10e050").expect("write color");

    let entry = dir.path().join("video.tsx");
    std::fs::write(
        &entry,
        r##"import { mount, View } from "nsh";
import { Composition, useTextFile } from "supermotion";

function Comp() {
  const text = useTextFile("color.txt");
  return <View style={{ width: 64, height: 64, backgroundColor: text() ?? "#000000" }} />;
}

mount(() => <Composition id="text" width={64} height={64} fps={30} durationInFrames={1} component={Comp} />);
"##,
    )
    .expect("write entry");

    let out = dir.path().join("out.png");
    render_still(&StillJob::new(&entry, &out)).expect("renders the composition");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(out).expect("open png")));
    let mut reader = decoder.read_info().expect("info");
    let mut pixels = vec![0u8; reader.output_buffer_size().expect("size")];
    reader.next_frame(&mut pixels).expect("frame");
    assert!(pixels[0] < 30 && pixels[1] > 200 && pixels[2] < 100, "got {:?}", &pixels[..4]);
}

#[test]
fn use_csv_hands_typed_rows_to_the_first_frame() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("nsh.json"), "{}").expect("nsh.json");
    std::fs::write(dir.path().join("bars.csv"), "color,width\n\"#10e050\",64\n").expect("write csv");

    let entry = dir.path().join("video.tsx");
    std::fs::write(
        &entry,
        r##"import { mount, View } from "nsh";
import { Composition, useCsv } from "supermotion";

function Comp() {
  const rows = useCsv("bars.csv");
  const row = () => rows()?.[0];
  return (
    <View
      style={{
        width: typeof row()?.width === "number" ? (row()!.width as number) : 0,
        height: 64,
        backgroundColor: String(row()?.color ?? "#000000"),
      }}
    />
  );
}

mount(() => <Composition id="csv" width={64} height={64} fps={30} durationInFrames={1} component={Comp} />);
"##,
    )
    .expect("write entry");

    let out = dir.path().join("out.png");
    render_still(&StillJob::new(&entry, &out)).expect("renders the composition");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(out).expect("open png")));
    let mut reader = decoder.read_info().expect("info");
    let mut pixels = vec![0u8; reader.output_buffer_size().expect("size")];
    reader.next_frame(&mut pixels).expect("frame");
    assert!(pixels[0] < 30 && pixels[1] > 200 && pixels[2] < 100, "got {:?}", &pixels[..4]);
}

#[test]
fn read_gzip_text_loads_compressed_asset_in_composition() {
    use std::io::Write;

    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("nsh.json"), "{}").expect("nsh.json");
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(br##"{"color":"#10e050"}"##).expect("write");
    let gz = enc.finish().expect("finish");
    std::fs::write(dir.path().join("palette.json.gz"), gz).expect("write gz");

    let entry = dir.path().join("video.tsx");
    std::fs::write(
        &entry,
        r##"import { mount, View, signal } from "nsh";
import { Composition, continueRender, delayRender, readGzipText, useGzipText } from "supermotion";

function Comp() {
  const fromHook = useGzipText("palette.json.gz");
  const fromAsync = signal<string | null>(null);
  const handle = delayRender("gzip");
  readGzipText("palette.json.gz").then((text) => {
    fromAsync.set(text);
    continueRender(handle);
  });
  const color = () => {
    const a = fromHook();
    const b = fromAsync();
    if (!a || !b || a !== b) return "#000000";
    return JSON.parse(a).color as string;
  };
  return <View style={{ width: 64, height: 64, backgroundColor: color() }} />;
}

mount(() => <Composition id="gz" width={64} height={64} fps={30} durationInFrames={1} component={Comp} />);
"##,
    )
    .expect("write entry");

    let out = dir.path().join("out.png");
    render_still(&StillJob::new(&entry, &out)).expect("renders gzip composition");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(out).expect("open png")));
    let mut reader = decoder.read_info().expect("info");
    let mut pixels = vec![0u8; reader.output_buffer_size().expect("size")];
    reader.next_frame(&mut pixels).expect("frame");
    assert!(pixels[0] < 30 && pixels[1] > 200 && pixels[2] < 100, "got {:?}", &pixels[..4]);
}

#[test]
fn a_live_answer_follows_the_frame_from_any_start_and_for_any_worker_count() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("nsh.json"), "{}").expect("nsh.json");
    let entry = dir.path().join("video.tsx");
    std::fs::write(
        &entry,
        r##"import { mount, View } from "nsh";
import { Composition, useCurrentFrame, useKit, useKitLive } from "supermotion";

function Comp() {
  const frame = useCurrentFrame();
  const live = useKitLive("measure-text", () => ({ text: "I".repeat(frame()), fontSize: 20 }), { width: 0 });
  const fixed = useKit("measure-text", { text: "I".repeat(40), fontSize: 20 }, { width: 0 });
  return (
    <View style={{ width: 320, height: 40, backgroundColor: "#000000" }}>
      <View style={{ width: live().width, height: 20, backgroundColor: "#ffffff" }} />
      <View style={{ width: fixed().width, height: 20, backgroundColor: "#ff0000" }} />
    </View>
  );
}

mount(() => <Composition id="live" width={320} height={40} fps={30} durationInFrames={44} component={Comp} />);
"##,
    )
    .expect("write entry");

    let out = dir.path().join("out.png");
    let mut still = StillJob::new(&entry, &out);
    still.frame = 40;
    render_still(&still).expect("renders frame 40");
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(out).expect("open png")));
    let mut reader = decoder.read_info().expect("info");
    let mut pixels = vec![0u8; reader.output_buffer_size().expect("size")];
    reader.next_frame(&mut pixels).expect("frame");
    let width_of = |row: usize| pixels[row * 320 * 4..(row + 1) * 320 * 4].chunks(4).filter(|p| p[0] > 128).count();
    assert!(width_of(30) > 0, "the fixed bar is painted");
    assert_eq!(width_of(10), width_of(30), "the live answer at frame 40 is the one for frame 40");

    let hashes = |workers: usize, frames: Option<FrameSpan>, name: &str| -> Vec<String> {
        let hash_path = dir.path().join(format!("{name}.txt"));
        let mut job = RenderJob::new(&entry, dir.path().join(format!("{name}.mp4")));
        job.concurrency = Some(workers);
        job.frames = frames;
        job.frame_hashes = Some(hash_path.clone());
        job.hardware = Hardware::Software;
        render(&job, |_| {}).expect("renders");
        std::fs::read_to_string(hash_path).expect("reads hashes").lines().map(str::to_owned).collect()
    };
    let one = hashes(1, None, "one");
    assert_eq!(one.len(), 44);
    assert_eq!(one, hashes(4, None, "four"));
    let alone = hashes(1, Some("40-40".parse().expect("a span")), "alone");
    assert_eq!(alone.len(), 1);
    assert_eq!(alone[0].split_whitespace().last(), one[40].split_whitespace().last());
}
