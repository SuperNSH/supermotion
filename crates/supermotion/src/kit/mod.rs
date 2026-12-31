use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use nsh_engine::HostChannel;
use nsh_render::FontRegistry;
use rustc_hash::FxHashMap;
use serde_json::{Value, json};

use crate::assets::{AssetResolver, Reads};

pub(crate) mod audio;
mod bake;
mod cast;
mod code;
mod files;
mod fonts;
pub(crate) mod icons;
mod lottie;
mod media;
mod path;
mod pixels;
mod tex;
pub(crate) mod text;
pub(crate) mod three;

const KIT_CALL: &str = "supermotion:kit";

fn is_shared_call(name: &str) -> bool {
    matches!(
        name,
        "audio-data"
            | "audio-waveform"
            | "audio-beats"
            | "audio-silences"
            | "code-tokenize"
            | "tex-layout"
            | "media-info"
            | "model-info"
            | "fracture"
            | "scatter"
            | "image-grid"
            | "lottie-info"
            | "read-gzip-text"
            | "read-text-file"
            | "read-csv"
            | "cast-frames"
            | "bake-track"
            | "icon"
            | "path-tool"
            | "decode-pixels"
    )
}

fn is_font_shared_call(name: &str) -> bool {
    matches!(name, "measure-text" | "text-bounds" | "text-units" | "fit-text" | "text-fit" | "text-outline")
}

type Answer = Result<Value, String>;
pub(crate) type CachedFontFile = Result<(PathBuf, String, Arc<[u8]>), String>;

#[derive(Clone, Default)]
pub(crate) struct KitAnswers(
    Arc<Mutex<FxHashMap<String, Arc<OnceLock<Answer>>>>>,
    Reads,
    Arc<Mutex<FxHashMap<String, Arc<OnceLock<CachedFontFile>>>>>,
);

impl KitAnswers {
    fn get_or_run(&self, key: String, run: impl FnOnce() -> Answer) -> Answer {
        let slot = lock(&self.0).entry(key).or_default().clone();
        slot.get_or_init(run).clone()
    }

    pub(crate) fn cached_font_file(&self, key: &str, load: impl FnOnce() -> CachedFontFile) -> CachedFontFile {
        let slot = lock(&self.2).entry(key.to_owned()).or_default().clone();
        slot.get_or_init(load).clone()
    }

    pub(crate) fn reads(&self) -> Reads {
        self.1.clone()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
#[derive(Clone)]
pub(crate) struct SharedFonts {
    system_fonts: bool,
    registry: Arc<OnceLock<Arc<FontRegistry>>>,
}

impl SharedFonts {
    pub(crate) fn lazy(system_fonts: bool) -> Self {
        Self { system_fonts, registry: Arc::new(OnceLock::new()) }
    }

    pub(crate) fn from_registry(registry: Arc<FontRegistry>) -> Self {
        let system_fonts = registry.system_fonts();
        let cell = Arc::new(OnceLock::new());
        let _ = cell.set(registry);
        Self { system_fonts, registry: cell }
    }

    pub(crate) fn system_fonts(&self) -> bool {
        self.system_fonts
    }

    pub(crate) fn get(&self) -> &Arc<FontRegistry> {
        self.registry.get_or_init(|| Arc::new(FontRegistry::new(self.system_fonts)))
    }

    pub(crate) fn get_if_initialized(&self) -> Option<&Arc<FontRegistry>> {
        self.registry.get()
    }
}

pub(crate) struct Kit {
    pub(crate) assets: Arc<AssetResolver>,
    pub(crate) three: Arc<crate::three::ThreeScenes>,
    pub(crate) sksl: Arc<crate::sksl::SkslShaders>,
    pub(crate) lottie: Arc<crate::lottie::LottieSlots>,
    pub(crate) fonts: OnceLock<SharedFonts>,
    pub(crate) answers: Mutex<KitAnswers>,
    audio_pass: AtomicBool,
}

impl Kit {
    pub(crate) fn register(host: &HostChannel, assets: Arc<AssetResolver>) -> Arc<Self> {
        Self::register_with(host, assets, None)
    }

    pub(crate) fn register_with(
        host: &HostChannel,
        assets: Arc<AssetResolver>,
        three_assets: Option<Arc<crate::three::SceneAssets>>,
    ) -> Arc<Self> {
        let three = Arc::new(match three_assets {
            Some(scene_assets) => crate::three::ThreeScenes::with_assets(scene_assets),
            None => crate::three::ThreeScenes::new(assets.clone()),
        });
        let sksl = Arc::new(crate::sksl::SkslShaders::new(assets.clone()));
        let lottie = Arc::new(crate::lottie::LottieSlots::new(assets.clone()));
        let kit = Arc::new(Self {
            assets,
            fonts: OnceLock::new(),
            three,
            sksl,
            lottie,
            answers: Mutex::default(),
            audio_pass: AtomicBool::new(false),
        });
        let state = kit.clone();
        host.handle(KIT_CALL, move |mut call| {
            let data = call.take_data();
            let name = data.get("fn").and_then(Value::as_str).unwrap_or_default();
            let answer = state.answer(name, data.get("args").unwrap_or(&Value::Null));
            call.reply(answer);
        });
        kit
    }

    pub(crate) fn set_audio_pass(&self, active: bool) {
        self.audio_pass.store(active, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        assets: Arc<AssetResolver>,
        three: Arc<crate::three::ThreeScenes>,
        fonts: OnceLock<SharedFonts>,
    ) -> Self {
        let sksl = Arc::new(crate::sksl::SkslShaders::new(assets.clone()));
        let lottie = Arc::new(crate::lottie::LottieSlots::new(assets.clone()));
        Self { assets, three, sksl, lottie, fonts, answers: Mutex::default(), audio_pass: AtomicBool::new(false) }
    }

    pub(crate) fn is_audio_pass(&self) -> bool {
        self.audio_pass.load(Ordering::Acquire)
    }

    pub(crate) fn fonts(&self) -> Option<&Arc<FontRegistry>> {
        self.fonts.get().map(SharedFonts::get)
    }

    pub(crate) fn has_fonts(&self) -> bool {
        self.fonts.get().is_some()
    }

    pub(crate) fn fonts_if_initialized(&self) -> Option<&Arc<FontRegistry>> {
        self.fonts.get().and_then(SharedFonts::get_if_initialized)
    }

    pub(crate) fn shared_answers(&self) -> KitAnswers {
        lock(&self.answers).clone()
    }

    pub(crate) fn share_answers(&self, answers: KitAnswers) {
        *lock(&self.answers) = answers;
    }

    fn answer(&self, name: &str, args: &Value) -> Answer {
        if self.is_audio_pass() {
            match name {
                "three-scene" => return Ok(Value::String(String::new())),
                "three-text" => return Ok(json!({ "outline": "", "count": 0 })),
                "tex-layout" => return Ok(json!({ "width": 0.0, "height": 0.0, "depth": 0.0, "paths": [] })),
                "lottie-info" => return Ok(Value::Null),
                "scatter" => return Ok(json!({ "matrices": [], "positions": [] })),
                "text-outline" => return Ok(json!({ "contours": [], "glyphEnds": [], "advance": 0.0 })),
                "path-tool" => return Ok(json!([])),
                _ => {}
            }
        }
        if is_shared_call(name) {
            let answers = lock(&self.answers).clone();
            let source = args.get("src").or_else(|| args.get("path")).and_then(Value::as_str);
            if let Some(path) = source.and_then(|src| self.assets.source_path(src)) {
                answers.reads().note(&path);
            }
            return answers.get_or_run(format!("{name}\n{args}"), || self.run(name, args));
        }
        if is_font_shared_call(name)
            && let Some(fonts) = self.fonts.get()
        {
            let version = fonts.get().version();
            let sys = u8::from(fonts.system_fonts());
            let answers = lock(&self.answers).clone();
            return answers.get_or_run(format!("{name}@{sys}:{version}\n{args}"), || self.run(name, args));
        }
        self.run(name, args)
    }

    fn run(&self, name: &str, args: &Value) -> Result<Value, String> {
        [
            bake::run,
            text::run,
            path::run,
            pixels::run,
            audio::run,
            code::run,
            media::run,
            fonts::run,
            files::run,
            icons::run,
            cast::run,
            lottie::run,
            tex::run,
            three::run,
        ]
        .iter()
        .find_map(|module| module(name, args, self))
        .unwrap_or_else(|| Err(format!("supermotion has no `{name}`")))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{assets::AssetResolver, three::ThreeScenes};

    fn kit(root: &std::path::Path) -> Kit {
        let assets = Arc::new(AssetResolver::new(root, &[]).expect("resolver"));
        let three = Arc::new(ThreeScenes::new(assets.clone()));
        let sksl = Arc::new(crate::sksl::SkslShaders::new(assets.clone()));
        let lottie = Arc::new(crate::lottie::LottieSlots::new(assets.clone()));
        Kit {
            assets,
            three,
            sksl,
            lottie,
            fonts: OnceLock::new(),
            answers: Mutex::default(),
            audio_pass: AtomicBool::new(false),
        }
    }

    #[test]
    fn kits_sharing_answers_analyse_an_audio_file_once() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("nsh.json"), "{}").expect("an app file");
        let clip = dir.path().join("clicks.wav");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/audio_data/clicks-120.wav"), &clip)
            .expect("the clip is copied");
        let args = json!({ "src": "clicks.wav" });
        let answers = KitAnswers::default();
        let (first, second, alone) = (kit(dir.path()), kit(dir.path()), kit(dir.path()));
        first.share_answers(answers.clone());
        second.share_answers(answers);
        let analysed = first.answer("audio-beats", &args).expect("the first kit analyses the clip");
        std::fs::remove_file(&clip).expect("the clip is removed");
        assert_eq!(second.answer("audio-beats", &args), Ok(analysed), "the second kit reuses the answer");
        assert!(alone.answer("audio-beats", &args).is_err(), "a kit with its own answers reads the file again");
    }

    #[test]
    fn the_beats_answer_of_a_click_track_lists_each_click() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("nsh.json"), "{}").expect("an app file");
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/audio_data/clicks-120.wav"),
            dir.path().join("clicks.wav"),
        )
        .expect("the clip is copied");
        let answer = kit(dir.path()).answer("audio-beats", &json!({ "src": "clicks.wav" })).expect("analyses");
        let onsets: Vec<f64> = serde_json::from_value(answer["onsets"].clone()).expect("onsets in seconds");
        for click in 1..16 {
            let at = f64::from(click) * 0.5;
            assert!(onsets.iter().any(|onset| (onset - at).abs() < 0.02), "no onset near {at}: {onsets:?}");
        }
        assert!(onsets.len() <= 16, "{onsets:?}");
    }

    #[test]
    fn concurrent_kits_sharing_answers_run_shared_call_once() {
        use std::sync::{
            Barrier,
            atomic::{AtomicUsize, Ordering},
        };

        let answers = KitAnswers::default();
        let barrier = Arc::new(Barrier::new(2));
        let calls = Arc::new(AtomicUsize::new(0));
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let answers = answers.clone();
                let barrier = barrier.clone();
                let calls = calls.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    answers.get_or_run("shared-key".to_owned(), || {
                        calls.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        Ok(json!(42))
                    })
                })
            })
            .collect();
        for handle in handles {
            assert_eq!(handle.join().unwrap(), Ok(json!(42)));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1, "concurrent callers share one execution");
    }

    #[test]
    fn path_tool_is_shared_and_cached() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("nsh.json"), "{}").expect("an app file");
        let answers = KitAnswers::default();
        let (first, second) = (kit(dir.path()), kit(dir.path()));
        first.share_answers(answers.clone());
        second.share_answers(answers.clone());

        let args = json!({
            "tool": "round",
            "radius": 2.0,
            "a": [{
                "x": 0.0,
                "y": 0.0,
                "curves": [[0.0, 0.0, 10.0, 0.0, 10.0, 0.0], [10.0, 0.0, 10.0, 10.0, 10.0, 10.0]],
                "closed": true
            }]
        });
        let out = first.answer("path-tool", &args).expect("path-tool succeeds");
        assert_eq!(second.answer("path-tool", &args), Ok(out));
        assert!(lock(&answers.0).keys().any(|k| k.starts_with("path-tool\n")), "path-tool is cached in KitAnswers");
    }

    #[test]
    fn shared_kit_answers_cache_tex_layout_and_measure_text() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("nsh.json"), "{}").expect("an app file");
        let answers = KitAnswers::default();
        let (first, second) = (kit(dir.path()), kit(dir.path()));
        let fonts = Arc::new(FontRegistry::new(false));
        let _ = first.fonts.set(SharedFonts::from_registry(fonts.clone()));
        let _ = second.fonts.set(SharedFonts::from_registry(fonts));
        first.share_answers(answers.clone());
        second.share_answers(answers.clone());

        let tex_args = json!({ "source": "x^2 + y^2", "display": false });
        let tex_out = first.answer("tex-layout", &tex_args).expect("tex layout succeeds");
        assert_eq!(second.answer("tex-layout", &tex_args), Ok(tex_out));
        assert!(lock(&answers.0).keys().any(|k| k.starts_with("tex-layout\n")), "tex-layout is cached in KitAnswers");

        let text_args = json!({ "text": "Hello", "fontSize": 24 });
        let text_out = first.answer("measure-text", &text_args).expect("measure-text succeeds");
        assert_eq!(second.answer("measure-text", &text_args), Ok(text_out));
        assert!(
            lock(&answers.0).keys().any(|k| k.starts_with("measure-text@")),
            "measure-text is cached in KitAnswers keyed by font version"
        );
    }

    #[test]
    fn audio_pass_short_circuits_visual_kit_calls() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("nsh.json"), "{}").expect("an app file");
        let kit = kit(dir.path());
        kit.set_audio_pass(true);
        assert_eq!(kit.answer("three-scene", &json!({ "scene": "invalid" })), Ok(json!("")));
        assert_eq!(kit.answer("three-text", &json!({ "text": "Hi" })), Ok(json!({ "outline": "", "count": 0 })));
        assert_eq!(
            kit.answer("tex-layout", &json!({ "source": "x^2" })),
            Ok(json!({ "width": 0.0, "height": 0.0, "depth": 0.0, "paths": [] }))
        );
    }

    #[test]
    fn read_gzip_text_decompresses_caches_confines_and_bounds() {
        use std::io::Write;

        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("nsh.json"), "{}").expect("an app file");
        let outside = tempfile::tempdir().expect("an outside dir");

        let gzip = |data: &[u8]| -> Vec<u8> {
            let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(data).expect("write");
            enc.finish().expect("finish")
        };

        let sample = dir.path().join("world.paths.gz");
        std::fs::write(&sample, gzip(b"M 0 0 L 10 10 Z")).expect("write gz");
        let outside_file = outside.path().join("secret.gz");
        std::fs::write(&outside_file, gzip(b"secret")).expect("write outside");
        let bad_file = dir.path().join("corrupt.gz");
        std::fs::write(&bad_file, b"not gzip at all").expect("write corrupt");
        let bomb_file = dir.path().join("bomb.gz");
        let huge = vec![b'a'; (32 << 20) + 64];
        std::fs::write(&bomb_file, gzip(&huge)).expect("write bomb");
        let non_utf8_file = dir.path().join("binary.gz");
        std::fs::write(&non_utf8_file, gzip(&[0xff, 0xfe, 0xfd])).expect("write binary");

        let answers = KitAnswers::default();
        let (first, second) = (kit(dir.path()), kit(dir.path()));
        first.share_answers(answers.clone());
        second.share_answers(answers);

        let args = json!({ "src": "world.paths.gz" });
        assert_eq!(first.answer("read-gzip-text", &args), Ok(json!("M 0 0 L 10 10 Z")));
        std::fs::remove_file(&sample).expect("remove after cache");
        assert_eq!(second.answer("read-gzip-text", &args), Ok(json!("M 0 0 L 10 10 Z")));

        let escape_rel =
            first.answer("read-gzip-text", &json!({ "src": "../escape.gz" })).expect_err("relative escape");
        assert!(escape_rel.contains("outside") || escape_rel.contains("escapes"), "{escape_rel}");

        let escape_abs = first
            .answer("read-gzip-text", &json!({ "src": outside_file.to_string_lossy() }))
            .expect_err("absolute escape");
        assert!(escape_abs.contains("outside") || escape_abs.contains("escapes"), "{escape_abs}");

        let corrupt_err = first.answer("read-gzip-text", &json!({ "src": "corrupt.gz" })).expect_err("corrupt");
        assert!(corrupt_err.contains("gzip"), "{corrupt_err}");

        let bomb_err = first.answer("read-gzip-text", &json!({ "src": "bomb.gz" })).expect_err("bomb");
        assert!(bomb_err.contains("limit"), "{bomb_err}");

        let utf8_err = first.answer("read-gzip-text", &json!({ "src": "binary.gz" })).expect_err("non-utf8");
        assert!(utf8_err.contains("UTF-8"), "{utf8_err}");
    }

    #[test]
    fn a_csv_file_gives_the_same_rows_as_batch() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("nsh.json"), "{}").expect("an app file");
        let file = dir.path().join("rows.csv");
        std::fs::write(
            &file,
            "\u{feff}id,title,hue,visible,code,note\r\nred,\"Lamps, large\",120,true,\"007\",\"say \"\"hi\"\"\"\nlime,plain,3.5,false,,\n",
        )
        .expect("write csv");

        let kit = kit(dir.path());
        let rows = kit.answer("read-csv", &json!({ "src": "rows.csv" })).expect("the rows");
        let batch: Vec<Value> =
            crate::batch::load_rows(&file).expect("batch reads it").into_iter().map(|row| row.props).collect();
        assert_eq!(rows, Value::Array(batch));
        assert_eq!(
            rows[0],
            json!({ "id": "red", "title": "Lamps, large", "hue": 120, "visible": true, "code": "007", "note": "say \"hi\"" })
        );
        assert_eq!(
            rows[0].as_object().expect("a row").keys().collect::<Vec<_>>(),
            ["id", "title", "hue", "visible", "code", "note"]
        );

        std::fs::write(dir.path().join("ragged.csv"), "a,b\n1\n").expect("write ragged");
        let error = kit.answer("read-csv", &json!({ "src": "ragged.csv" })).expect_err("ragged");
        assert_eq!(error, "useCsv: ragged.csv: record 2 has 1 cells, the header has 2");
        let outside = kit.answer("read-csv", &json!({ "src": "../rows.csv" })).expect_err("outside");
        assert_eq!(outside, "useCsv \"../rows.csv\": outside the app directory");
    }

    #[test]
    fn text_files_are_read_plain_or_gzipped_and_stay_inside_the_app() {
        use std::io::Write;

        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("nsh.json"), "{}").expect("an app file");
        let outside = tempfile::tempdir().expect("an outside dir");
        let secret = outside.path().join("secret.txt");
        std::fs::write(&secret, "secret").expect("write outside");
        std::fs::write(dir.path().join("notes.txt"), "héllo\nworld\n").expect("write plain");
        std::fs::write(dir.path().join("one.txt"), "x").expect("write one byte");
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(b"packed").expect("write");
        std::fs::write(dir.path().join("notes.gz"), encoder.finish().expect("finish")).expect("write gz");
        std::fs::write(dir.path().join("huge.txt"), vec![b'a'; (32 << 20) + 1]).expect("write huge");
        std::fs::write(dir.path().join("binary.txt"), [0xff, 0xfe, 0xfd]).expect("write binary");

        let kit = kit(dir.path());
        let read = |src: &str| kit.answer("read-text-file", &json!({ "src": src }));
        assert_eq!(read("notes.txt"), Ok(json!("héllo\nworld\n")));
        assert_eq!(read("one.txt"), Ok(json!("x")));
        assert_eq!(read("notes.gz"), Ok(json!("packed")));
        for src in ["../escape.txt".to_owned(), secret.to_string_lossy().into_owned()] {
            let error = read(&src).expect_err("outside the app");
            assert_eq!(error, format!("useTextFile {src:?}: outside the app directory"));
        }
        assert!(read("huge.txt").expect_err("too big").contains("limit"));
        assert!(read("binary.txt").expect_err("not text").contains("UTF-8"));
    }

    #[test]
    fn font_file_caches_bytes_and_skips_registry_init_during_audio_pass() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("nsh.json"), "{}").expect("an app file");
        let ttf_dst = dir.path().join("custom.ttf");
        let ttf_src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nsh-render/fonts/Inter-Regular.ttf");
        std::fs::copy(&ttf_src, &ttf_dst).expect("copy test font");

        let answers = KitAnswers::default();
        let shared_fonts = SharedFonts::lazy(false);
        let audio_kit = kit(dir.path());
        audio_kit.set_audio_pass(true);
        let _ = audio_kit.fonts.set(shared_fonts.clone());
        audio_kit.share_answers(answers.clone());

        let args = json!({ "src": "custom.ttf" });
        let audio_answer = audio_kit.answer("font-file", &args).expect("audio pass resolves family");
        assert_eq!(audio_answer["family"], "Inter");
        assert_eq!(audio_answer["source"], "file");
        assert!(
            shared_fonts.get_if_initialized().is_none(),
            "audio pass must not force FontRegistry::new() when lazy fonts are uninitialized"
        );

        std::fs::remove_file(&ttf_dst).expect("delete font file after caching");

        let render_kit = kit(dir.path());
        let _ = render_kit.fonts.set(shared_fonts.clone());
        render_kit.share_answers(answers);
        let render_answer = render_kit.answer("font-file", &args).expect("render pass reuses cached font bytes");
        assert_eq!(render_answer, audio_answer);
        let reg = shared_fonts.get_if_initialized().expect("render pass initializes FontRegistry");
        assert_eq!(reg.version(), 1, "render pass registers the cached font into FontRegistry");
    }
}
