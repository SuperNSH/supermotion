use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use nsh_media::{Backend, Codec, Container, Hardware, SphericalProjection};
use rustc_hash::FxHashMap;
use serde_json::{Map, Value};

use crate::{
    Bundle, Cancel, Error, Extensions, RenderJob, RenderSummary, Renderer,
    bundle::{CompileOptions, compile_with},
    render::{SharedRenderSetup, render_with_setup},
    studio_edits::ChosenDocument,
};

pub(crate) const ID_COLUMN: &str = "id";
const MAX_NAME_BYTES: usize = 120;

pub(crate) struct BatchJob {
    pub entry: PathBuf,
    pub data: PathBuf,
    pub template: PathBuf,
    pub composition: Option<String>,
    pub studio: Option<ChosenDocument>,
    pub scale: f32,
    pub codec: Option<Codec>,
    pub crf: Option<u8>,
    pub hardware: Hardware,
    pub backend: Backend,
    pub null_encoder: bool,
    pub renderer: Renderer,
    pub allow_software_gpu: bool,
    pub allow_slow_cpu: bool,
    pub interactive_cpu_prompt: bool,
    pub concurrency: Option<usize>,
    pub spherical: Option<SphericalProjection>,
    pub system_fonts: bool,
    pub skip_existing: bool,
    pub keep_going: bool,
    pub cancel: Cancel,
    pub extensions: Extensions,
}

impl BatchJob {
    pub(crate) fn new(entry: impl Into<PathBuf>, data: impl Into<PathBuf>, template: impl Into<PathBuf>) -> Self {
        Self {
            entry: entry.into(),
            data: data.into(),
            template: template.into(),
            composition: None,
            studio: None,
            scale: 1.0,
            codec: None,
            crf: None,
            hardware: Hardware::Auto,
            backend: Backend::Auto,
            null_encoder: false,
            renderer: Renderer::Auto,
            allow_software_gpu: false,
            allow_slow_cpu: false,
            interactive_cpu_prompt: false,
            concurrency: None,
            spherical: None,
            system_fonts: false,
            skip_existing: false,
            keep_going: false,
            cancel: Cancel::new(),
            extensions: Extensions::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub index: usize,
    pub id: String,
    pub props: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Status {
    Rendered { frames: u32, seconds: f64 },
    Skipped,
    Failed { code: &'static str, message: String },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Outcome {
    pub index: usize,
    pub total: usize,
    pub id: String,
    pub output: PathBuf,
    pub status: Status,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Summary {
    pub rows: usize,
    pub rendered: usize,
    pub skipped: usize,
    pub failed: usize,
    pub not_run: usize,
    pub elapsed: Duration,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Cell {
    text: String,
    quoted: bool,
}

pub(crate) fn run(job: &BatchJob, mut report: impl FnMut(&Outcome)) -> Result<Summary, Error> {
    let started = Instant::now();
    let rows = load_rows(&job.data)?;
    let total = rows.len();
    let planned = plan(&job.template, rows)?;
    for (_, output) in &planned {
        Container::from_path(output)?;
    }
    if let Some(parent) = job.template.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| Error::io(format!("creating {}", parent.display()), error))?;
    }
    let shared = if planned.iter().any(|(_, output)| !(job.skip_existing && output.exists())) {
        if job.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let bundle = Arc::new(compile_with(
            &job.entry,
            &CompileOptions { extensions: job.extensions.clone(), studio: true, ..CompileOptions::default() },
        )?);
        let setup = SharedRenderSetup::new(job.system_fonts, job.renderer, job.allow_software_gpu)?;
        Some((bundle, setup))
    } else {
        None
    };
    let mut summary = Summary { rows: total, ..Summary::default() };
    let mut processed = 0;
    for (row, output) in planned {
        if job.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let status = if job.skip_existing && output.exists() {
            summary.skipped += 1;
            Status::Skipped
        } else {
            let (bundle, setup) = shared.as_ref().expect("compiled for non-skipped row");
            match render_row(job, bundle.clone(), setup.clone(), &row, &output) {
                Ok(done) => {
                    summary.rendered += 1;
                    Status::Rendered { frames: done.frames, seconds: done.elapsed.as_secs_f64() }
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => {
                    summary.failed += 1;
                    Status::Failed { code: error.code(), message: error.to_string() }
                }
            }
        };
        processed += 1;
        let failed = matches!(status, Status::Failed { .. });
        report(&Outcome { index: row.index, total, id: row.id, output, status });
        if failed && !job.keep_going {
            break;
        }
    }
    summary.not_run = total - processed;
    summary.elapsed = started.elapsed();
    Ok(summary)
}

fn render_row(
    job: &BatchJob,
    bundle: Arc<Bundle>,
    setup: SharedRenderSetup,
    row: &Row,
    output: &Path,
) -> Result<RenderSummary, Error> {
    let mut render_job = RenderJob::new(&job.entry, output);
    render_job.cancel = job.cancel.clone();
    render_job.extensions = job.extensions.clone();
    render_job.composition = job.composition.clone();
    render_job.studio = job.studio.clone();
    render_job.codec = job.codec.unwrap_or_else(|| crate::cli::default_codec(output));
    render_job.crf = job.crf;
    render_job.hardware = job.hardware;
    render_job.backend = job.backend;
    render_job.null_encoder = job.null_encoder;
    render_job.renderer = job.renderer;
    render_job.allow_software_gpu = job.allow_software_gpu;
    render_job.allow_slow_cpu = job.allow_slow_cpu;
    render_job.concurrency = job.concurrency;
    render_job.spherical = job.spherical;
    render_job.system_fonts = job.system_fonts;
    render_job.scale = job.scale;
    render_job.props = Some(row.props.clone());
    render_with_setup(&render_job, bundle, setup, job.interactive_cpu_prompt, |_| {})
}

fn plan(template: &Path, rows: Vec<Row>) -> Result<Vec<(Row, PathBuf)>, Error> {
    let mut claimed: FxHashMap<String, usize> = FxHashMap::with_capacity_and_hasher(rows.len(), Default::default());
    let mut planned = Vec::with_capacity(rows.len());
    for row in rows {
        let output = output_path(template, &row)?;
        if let Some(first) = claimed.insert(output.to_string_lossy().to_lowercase(), row.index) {
            return Err(Error::invalid(format!(
                "rows {first} and {} both write {} (macOS and Windows ignore letter case in file names); give them distinct ids",
                row.index,
                output.display()
            )));
        }
        planned.push((row, output));
    }
    Ok(planned)
}

fn output_path(template: &Path, row: &Row) -> Result<PathBuf, Error> {
    let file = template.file_name().ok_or_else(|| {
        Error::invalid(format!("the output {} needs a file name, such as out/{{id}}.mp4", template.display()))
    })?;
    let directory = template.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if directory.to_string_lossy().contains(['{', '}']) {
        return Err(Error::invalid(format!(
            "placeholders belong in the file name, not the directory: {}",
            template.display()
        )));
    }
    let mut name = file.to_string_lossy().into_owned();
    if name.contains("{id}") {
        name = name.replace("{id}", &safe_name(row)?);
    }
    if name.contains("{index}") {
        name = name.replace("{index}", &row.index.to_string());
    }
    if name.contains(['{', '}']) {
        return Err(Error::invalid(format!(
            "unknown placeholder in {name}: the placeholders are {{id}} and {{index}}"
        )));
    }
    Ok(directory.join(name))
}

fn safe_name(row: &Row) -> Result<String, Error> {
    let kept: String = row
        .id
        .chars()
        .map(
            |character| {
                if character.is_alphanumeric() || matches!(character, '-' | '_' | '.') { character } else { '_' }
            },
        )
        .collect();
    let mut name = String::new();
    for character in kept.trim_start_matches('.').chars() {
        if name.len() + character.len_utf8() > MAX_NAME_BYTES {
            break;
        }
        name.push(character);
    }
    if name.is_empty() {
        return Err(Error::invalid(format!(
            "row {}: id {:?} has no characters a file name can keep",
            row.index, row.id
        )));
    }
    if is_device_name(&name) { Ok(format!("_{name}")) } else { Ok(name) }
}

fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let bytes = stem.as_bytes();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (bytes.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && matches!(bytes[3], b'1'..=b'9'))
}

pub(crate) fn load_rows(path: &Path) -> Result<Vec<Row>, Error> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| Error::io(format!("reading the data file {}", path.display()), error))?;
    let text = text.trim_start_matches('\u{feff}');
    let extension = path.extension().and_then(OsStr::to_str).map(str::to_ascii_lowercase).unwrap_or_default();
    let objects = match extension.as_str() {
        "jsonl" | "ndjson" => jsonl_rows(text, path)?,
        "json" => json_rows(text, path)?,
        "csv" => csv_rows(text, path)?,
        _ => {
            return Err(Error::invalid(format!("a data file is .jsonl, .json or .csv; got {}", path.display())));
        }
    };
    if objects.is_empty() {
        return Err(Error::invalid(format!("{} has no rows", path.display())));
    }
    objects
        .into_iter()
        .enumerate()
        .map(|(offset, props)| {
            let index = offset + 1;
            let id = row_id(&props, index)?;
            Ok(Row { index, id, props })
        })
        .collect()
}

fn row_id(props: &Value, index: usize) -> Result<String, Error> {
    match props.get(ID_COLUMN) {
        None | Some(Value::Null) => Ok(index.to_string()),
        Some(Value::String(id)) if !id.trim().is_empty() => Ok(id.clone()),
        Some(Value::Number(number)) => Ok(number.to_string()),
        Some(other) => {
            Err(Error::invalid(format!("row {index}: id must be a non-empty string or a number, got {other}")))
        }
    }
}

fn object_row(value: Value, place: &str) -> Result<Value, Error> {
    if value.is_object() { Ok(value) } else { Err(Error::invalid(format!("{place} must be a JSON object"))) }
}

fn jsonl_rows(text: &str, path: &Path) -> Result<Vec<Value>, Error> {
    let mut rows = Vec::new();
    for (line_number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let place = format!("{}:{}", path.display(), line_number + 1);
        let value: Value =
            serde_json::from_str(line).map_err(|error| Error::invalid(format!("{place} is not JSON: {error}")))?;
        rows.push(object_row(value, &place)?);
    }
    Ok(rows)
}

fn json_rows(text: &str, path: &Path) -> Result<Vec<Value>, Error> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| Error::invalid(format!("{} is not JSON: {error}", path.display())))?;
    let Value::Array(items) = value else {
        return Err(Error::invalid(format!("{} must be a JSON array of row objects", path.display())));
    };
    items.into_iter().enumerate().map(|(offset, item)| object_row(item, &format!("row {}", offset + 1))).collect()
}

pub(crate) fn csv_rows(text: &str, path: &Path) -> Result<Vec<Value>, Error> {
    let records = csv_records(text).map_err(|message| Error::invalid(format!("{}: {message}", path.display())))?;
    let mut records = records.into_iter();
    let header: Vec<String> = match records.next() {
        Some(record) => record.into_iter().map(|cell| cell.text.trim().to_owned()).collect(),
        None => return Err(Error::invalid(format!("{} has no header row", path.display()))),
    };
    if header.iter().any(String::is_empty) {
        return Err(Error::invalid(format!("{}: the header has an empty column name", path.display())));
    }
    for (position, name) in header.iter().enumerate() {
        if header[..position].contains(name) {
            return Err(Error::invalid(format!("{}: the header names {name:?} twice", path.display())));
        }
    }
    let mut rows = Vec::with_capacity(records.len());
    for (offset, record) in records.enumerate() {
        if record.len() != header.len() {
            return Err(Error::invalid(format!(
                "{}: record {} has {} cells, the header has {}",
                path.display(),
                offset + 2,
                record.len(),
                header.len()
            )));
        }
        let mut props = Map::new();
        for (name, cell) in header.iter().zip(record) {
            if cell.text.is_empty() && !cell.quoted {
                continue;
            }
            props.insert(name.clone(), csv_value(cell));
        }
        rows.push(Value::Object(props));
    }
    Ok(rows)
}

fn csv_value(cell: Cell) -> Value {
    if cell.quoted {
        return Value::String(cell.text);
    }
    let trimmed = cell.text.trim();
    match trimmed {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => match serde_json::from_str::<Value>(trimmed) {
            Ok(number @ Value::Number(_)) => number,
            _ => Value::String(cell.text),
        },
    }
}

fn csv_records(text: &str) -> Result<Vec<Vec<Cell>>, String> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut cell = Cell::default();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if in_quotes {
            match character {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.text.push('"');
                }
                '"' => in_quotes = false,
                _ => cell.text.push(character),
            }
            continue;
        }
        match character {
            '"' if cell.text.is_empty() && !cell.quoted => {
                in_quotes = true;
                cell.quoted = true;
            }
            ',' => record.push(std::mem::take(&mut cell)),
            '\r' => {}
            '\n' => {
                record.push(std::mem::take(&mut cell));
                records.push(std::mem::take(&mut record));
            }
            _ => cell.text.push(character),
        }
    }
    if in_quotes {
        return Err("a quoted cell is never closed".to_owned());
    }
    if !record.is_empty() || cell.quoted || !cell.text.is_empty() {
        record.push(cell);
        records.push(record);
    }
    records.retain(|record| !(record.len() == 1 && !record[0].quoted && record[0].text.trim().is_empty()));
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, index: usize) -> Row {
        Row { index, id: id.to_owned(), props: Value::Null }
    }

    #[test]
    fn names_keep_letters_digits_and_safe_punctuation() {
        assert_eq!(safe_name(&row("lamp-3.v2", 1)).unwrap(), "lamp-3.v2");
        assert_eq!(safe_name(&row("a/../b c", 1)).unwrap(), "a_.._b_c");
        assert_eq!(safe_name(&row("..hidden", 1)).unwrap(), "hidden");
        assert_eq!(safe_name(&row("你好", 1)).unwrap(), "你好");
        assert!(safe_name(&row("...", 4)).is_err());
    }

    #[test]
    fn names_avoid_windows_device_names_and_long_ids() {
        assert_eq!(safe_name(&row("CON", 1)).unwrap(), "_CON");
        assert_eq!(safe_name(&row("lpt1.v2", 1)).unwrap(), "_lpt1.v2");
        assert_eq!(safe_name(&row("console", 1)).unwrap(), "console");
        assert_eq!(safe_name(&row(&"é".repeat(100), 1)).unwrap().len(), 120);
    }

    #[test]
    fn placeholders_live_in_the_file_name_under_the_template_directory() {
        let template = Path::new("out/{id}.mp4");
        assert_eq!(output_path(template, &row("red", 1)).unwrap(), PathBuf::from("out/red.mp4"));
        assert_eq!(
            output_path(Path::new("out/{index}-{id}.mov"), &row("red", 7)).unwrap(),
            PathBuf::from("out/7-red.mov")
        );
        assert!(output_path(Path::new("{id}/clip.mp4"), &row("red", 1)).is_err());
        assert!(output_path(Path::new("out/{title}.mp4"), &row("red", 1)).is_err());
    }

    #[test]
    fn two_rows_that_share_an_output_are_refused_before_anything_renders() {
        let rows = vec![row("a/b", 1), row("a_b", 2)];
        let error = plan(Path::new("out/{id}.mp4"), rows).unwrap_err();
        assert!(error.to_string().contains("rows 1 and 2"), "{error}");
        let folded = vec![row("Red", 1), row("red", 2)];
        let error = plan(Path::new("out/{id}.mp4"), folded).unwrap_err();
        assert!(error.to_string().contains("rows 1 and 2"), "{error}");
        assert!(plan(Path::new("out/{id}.mp4"), vec![row("你好", 1), row("世界", 2)]).is_ok());
    }

    #[test]
    fn jsonl_skips_blank_lines_and_keeps_typed_values() {
        let rows =
            jsonl_rows("{\"id\":\"a\",\"hue\":120}\n\n{\"id\":7,\"hue\":3.5}\n", Path::new("rows.jsonl")).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(row_id(&rows[1], 2).unwrap(), "7");
        assert_eq!(rows[0]["hue"], Value::from(120));
    }

    #[test]
    fn csv_types_bare_cells_and_keeps_quoted_ones_as_text() {
        let text = "id,hue,visible,title,note\r\nred,120,true,\"42\",\"say \"\"hi\"\", ok\"\n,,false,,\n";
        let rows = csv_rows(text, Path::new("rows.csv")).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["hue"], Value::from(120));
        assert_eq!(rows[0]["visible"], Value::Bool(true));
        assert_eq!(rows[0]["title"], Value::from("42"));
        assert_eq!(rows[0]["note"], Value::from("say \"hi\", ok"));
        assert_eq!(rows[1].get("hue"), None);
        assert_eq!(rows[1]["visible"], Value::Bool(false));
    }

    #[test]
    fn csv_refuses_ragged_records_and_unclosed_quotes() {
        assert!(csv_rows("a,b\n1\n", Path::new("rows.csv")).is_err());
        assert!(csv_records("a,\"open\n").is_err());
    }

    #[test]
    fn a_data_file_needs_a_known_extension_and_at_least_one_row() {
        assert!(load_rows(Path::new("/definitely/missing.jsonl")).is_err());
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("rows.json");
        std::fs::write(&empty, "[]").unwrap();
        assert!(load_rows(&empty).unwrap_err().to_string().contains("has no rows"));
        let other = dir.path().join("rows.txt");
        std::fs::write(&other, "{}").unwrap();
        assert!(load_rows(&other).is_err());
    }

    #[test]
    fn batch_job_defaults_system_fonts_false_and_preserves_opt_in() {
        let mut job = BatchJob::new("video.tsx", "rows.jsonl", "out/{id}.mp4");
        assert!(!job.system_fonts);
        job.system_fonts = true;
        assert!(job.system_fonts);
    }
}
