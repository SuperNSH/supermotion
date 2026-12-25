use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use nsh_media::{DecoderKill, ffmpeg_binary, ffprobe_binary, media_info, probe_source};
use serde_json::{Value, json};

use crate::{Error, doctor, track};

const CACHE_DIR: &str = ".supermotion/prep-cache";
const LONGEST_WHOLE_CLIP: f64 = 600.0;
const VIDEO_EXTENSIONS: [&str; 3] = ["mp4", "mov", "mkv"];
pub(crate) const FILTERS: [&str; 6] = ["minterpolate", "tpad", "deshake", "hqdn3d", "deflicker", "scdet"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum SlowMode {
    Blend,
    Motion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Strength {
    Light,
    Medium,
    Strong,
}

#[derive(Clone, Debug)]
pub(crate) enum Filter {
    Slowmo { factor: u32, mode: SlowMode },
    Stabilize,
    Denoise { strength: Strength },
    Deflicker,
    Scenes,
    Track { points: Vec<[f64; 2]> },
}

impl Filter {
    fn name(&self) -> &'static str {
        match self {
            Self::Slowmo { .. } => "slowmo",
            Self::Stabilize => "stabilize",
            Self::Denoise { .. } => "denoise",
            Self::Deflicker => "deflicker",
            Self::Scenes => "scenes",
            Self::Track { .. } => "track",
        }
    }

    fn required(&self) -> &'static [&'static str] {
        match self {
            Self::Slowmo { .. } => &["minterpolate", "tpad"],
            Self::Stabilize => &["deshake"],
            Self::Denoise { .. } => &["hqdn3d"],
            Self::Deflicker => &["deflicker"],
            Self::Scenes => &["scdet"],
            Self::Track { .. } => &[],
        }
    }

    fn parameters(&self) -> Value {
        match *self {
            Self::Slowmo { factor, mode } => {
                let mode = match mode {
                    SlowMode::Blend => "blend",
                    SlowMode::Motion => "motion",
                };
                json!({ "factor": factor, "mode": mode })
            }
            Self::Denoise { strength } => {
                let strength = match strength {
                    Strength::Light => "light",
                    Strength::Medium => "medium",
                    Strength::Strong => "strong",
                };
                json!({ "strength": strength })
            }
            Self::Stabilize | Self::Deflicker | Self::Scenes => json!({}),
            Self::Track { ref points } => json!({ "points": points, "tracker": env!("CARGO_PKG_VERSION") }),
        }
    }
}

pub(crate) struct Job {
    pub input: PathBuf,
    pub output: PathBuf,
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub filter: Filter,
}

struct Clip {
    first: usize,
    frames: usize,
    duration: f64,
    rate: f64,
    last_held: f64,
}

struct PrepCache {
    dir: PathBuf,
}

impl PrepCache {
    fn get_or_make(
        &self,
        facts: &Value,
        extension: &str,
        make: impl FnOnce(&Path) -> Result<(), Error>,
    ) -> Result<(PathBuf, bool), Error> {
        let key = blake3::hash(facts.to_string().as_bytes()).to_hex();
        let entry = self.dir.join(format!("{key}.{extension}"));
        if entry.is_file() {
            return Ok((entry, true));
        }
        let failed = |error| Error::io(format!("writing {}", entry.display()), error);
        std::fs::create_dir_all(&self.dir).map_err(failed)?;
        // why: tempfile creates files readable by their owner only, so the writer makes its own inside a temporary folder.
        let partial_dir = tempfile::tempdir_in(&self.dir).map_err(failed)?;
        let partial = partial_dir.path().join(format!("partial.{extension}"));
        make(&partial)?;
        std::fs::rename(&partial, &entry).map_err(failed)?;
        Ok((entry, false))
    }
}

pub(crate) struct Done {
    pub cached: bool,
    pub lost: Vec<String>,
}

pub(crate) fn run(job: &Job) -> Result<Done, Error> {
    let extension = match job.filter {
        Filter::Scenes | Filter::Track { .. } => "json".to_owned(),
        _ => video_extension(&job.output)?,
    };
    if same_file::is_same_file(&job.input, &job.output).unwrap_or(false) {
        return Err(Error::invalid(format!("{} would be written over its own input", job.output.display())));
    }
    let clip = measure(job)?;
    require(job.filter.required())?;
    let ffmpeg = doctor::version_line(&ffmpeg_binary())
        .ok_or_else(|| Error::invalid(format!("{} -version did not run", ffmpeg_binary())))?;
    let mut parameters = job.filter.parameters();
    parameters["from"] = json!(job.from);
    parameters["to"] = json!(job.to);
    let facts = json!({
        "operation": job.filter.name(),
        "input_blake3": hash(&job.input)?,
        "parameters": parameters,
        "ffmpeg": ffmpeg,
    });
    let cache = PrepCache { dir: PathBuf::from(CACHE_DIR) };
    let (entry, cached) = cache.get_or_make(&facts, &extension, |partial| match &job.filter {
        Filter::Scenes => scenes(job, &clip, partial),
        Filter::Track { points } => {
            let frames = clip.first..clip.first + clip.frames;
            let duration = media_info(&job.input)?.duration;
            write_json(partial, &track::track(&job.input, frames, duration, points)?)
        }
        _ => transcode(job, &clip, partial),
    })?;
    copy_contents(&entry, &job.output)
        .map_err(|error| Error::io(format!("writing {}", job.output.display()), error))?;
    let beside = job.output.with_extension("prep.json");
    std::fs::write(&beside, format!("{facts:#}\n"))
        .map_err(|error| Error::io(format!("writing {}", beside.display()), error))?;
    let lost = match job.filter {
        Filter::Track { .. } => lost_points(&entry)?,
        _ => Vec::new(),
    };
    Ok(Done { cached, lost })
}

fn lost_points(entry: &Path) -> Result<Vec<String>, Error> {
    let failed = |error| Error::io(format!("reading {}", entry.display()), error);
    let text = std::fs::read_to_string(entry).map_err(failed)?;
    let found: Value = serde_json::from_str(&text).map_err(|error| failed(error.into()))?;
    let points = found["points"].as_array().into_iter().flatten().enumerate();
    Ok(points
        .filter_map(|(index, point)| {
            let at = found["times"][usize::try_from(point["lostAt"].as_u64()?).ok()?].as_f64()?;
            Some(format!("point {} was lost at {at:.3}s; it holds its last position", index + 1))
        })
        .collect())
}

fn write_json(path: &Path, value: &Value) -> Result<(), Error> {
    std::fs::write(path, format!("{value}\n")).map_err(|error| Error::io(format!("writing {}", path.display()), error))
}

// why: std::fs::copy also copies the permission bits, which would change the mode of a file that already exists.
fn copy_contents(from: &Path, to: &Path) -> std::io::Result<()> {
    std::io::copy(&mut std::fs::File::open(from)?, &mut std::fs::File::create(to)?).map(drop)
}

fn video_extension(output: &Path) -> Result<String, Error> {
    output
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|extension| VIDEO_EXTENSIONS.contains(&extension.as_str()))
        .ok_or_else(|| Error::invalid(format!("prep writes .mp4, .mov or .mkv; got {}", output.display())))
}

fn measure(job: &Job) -> Result<Clip, Error> {
    let source = probe_source(&job.input, &DecoderKill::default())?;
    let duration = source.duration().filter(|duration| *duration > 0.0);
    let from = job.from.unwrap_or(0.0);
    let to = job.to.unwrap_or(f64::INFINITY);
    let first = source.pts.partition_point(|time| *time < from - 1e-6);
    let past = source.pts.partition_point(|time| *time < to - 1e-6);
    let frames = past.saturating_sub(first);
    if frames == 0 {
        return Err(Error::invalid(format!("{} has no frame in the chosen part", job.input.display())));
    }
    // why: a single picture spans no time, so it has no frame rate of its own.
    let duration = duration.unwrap_or(1.0 / 30.0);
    if duration.min(to) - from > LONGEST_WHOLE_CLIP {
        return Err(Error::invalid("prep takes at most 10 minutes at a time: choose a part with --from and --to"));
    }
    let end = source.pts.get(past).copied().unwrap_or(duration);
    let rate = frames as f64 / (end - source.pts[first]);
    Ok(Clip { first, frames, duration, rate, last_held: end - source.pts[past - 1] })
}

fn hash(path: &Path) -> Result<String, Error> {
    let failed = |error| Error::io(format!("reading {}", path.display()), error);
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(std::fs::File::open(path).map_err(failed)?).map_err(failed)?;
    Ok(hasher.finalize().to_hex().to_string())
}

fn listed(table: &str) -> Result<String, Error> {
    let output = Command::new(ffmpeg_binary())
        .args(["-hide_banner", table])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| Error::io(format!("running {}", ffmpeg_binary()), error))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub(crate) fn filter_names(listing: &str) -> BTreeSet<&str> {
    listing
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            let name = fields.next()?;
            fields.next()?.contains("->").then_some(name)
        })
        .collect()
}

fn require(filters: &[&str]) -> Result<(), Error> {
    let listing = listed("-filters")?;
    let available = filter_names(&listing);
    match filters.iter().find(|filter| !available.contains(*filter)) {
        Some(missing) => {
            Err(Error::invalid(format!("this ffmpeg has no \"{missing}\" filter; see supermotion doctor")))
        }
        None => Ok(()),
    }
}

fn reading(job: &Job) -> Command {
    let mut command = Command::new(ffmpeg_binary());
    command.args(["-hide_banner", "-nostdin", "-v", "error", "-y"]);
    if let Some(from) = job.from {
        command.arg("-ss").arg(from.to_string());
    }
    if let Some(to) = job.to {
        command.arg("-to").arg(to.to_string());
    }
    command.arg("-i").arg(&job.input);
    command
}

fn finish(mut command: Command) -> Result<Vec<u8>, Error> {
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|error| Error::io(format!("running {}", ffmpeg_binary()), error))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = stderr.lines().collect();
        let tail = lines[lines.len().saturating_sub(10)..].join("\n");
        return Err(nsh_media::MediaError::FfmpegFailed { status: output.status.to_string(), stderr_tail: tail }.into());
    }
    Ok(output.stdout)
}

fn transcode(job: &Job, clip: &Clip, partial: &Path) -> Result<(), Error> {
    let filter = match job.filter {
        Filter::Slowmo { factor, mode } => {
            let mode = match mode {
                SlowMode::Blend => "blend",
                SlowMode::Motion => "mci",
            };
            // why: minterpolate drops the frames it cannot look ahead of, so the last one is repeated for it.
            let held = clip.last_held + 3.0 / clip.rate;
            format!(
                "tpad=stop_mode=clone:stop_duration={held:.6},setpts={factor}*PTS,minterpolate=fps={}:mi_mode={mode}",
                clip.rate
            )
        }
        Filter::Stabilize => "deshake".to_owned(),
        Filter::Denoise { strength } => match strength {
            Strength::Light => "hqdn3d=2:1.5:3:2.25",
            Strength::Medium => "hqdn3d=4:3:6:4.5",
            Strength::Strong => "hqdn3d=8:6:12:9",
        }
        .to_owned(),
        Filter::Deflicker => "deflicker".to_owned(),
        Filter::Scenes | Filter::Track { .. } => unreachable!("scenes and track write JSON"),
    };
    // why: LGPL builds of ffmpeg carry no libx264; every build has its own mpeg4 encoder.
    let x264 = listed("-encoders")?.split_whitespace().any(|name| name == "libx264");
    let mut command = reading(job);
    // why: yuv420p holds only even sides.
    command.args(["-map", "0:v:0", "-vf"]).arg(format!("{filter},crop=trunc(iw/2)*2:trunc(ih/2)*2"));
    if let Filter::Slowmo { factor, .. } = job.filter {
        command.arg("-frames:v").arg((clip.frames * factor as usize).to_string()).arg("-an");
    } else {
        // why: ffmpeg otherwise times the encoder by the average frame rate and rounds uneven frames onto that grid.
        command.args(["-fps_mode", "passthrough", "-enc_time_base", &encoder_time_base(&job.input, x264)?]);
        command.args(["-map", "0:a?", "-c:a", "aac", "-b:a", "192k"]);
    }
    if x264 {
        command.args(["-c:v", "libx264", "-crf", "16"]);
    } else {
        command.args(["-c:v", "mpeg4", "-q:v", "2"]);
    }
    command.args(["-pix_fmt", "yuv420p"]).arg(partial);
    finish(command).map(drop)
}

fn encoder_time_base(input: &Path, x264: bool) -> Result<String, Error> {
    let output = Command::new(ffprobe_binary())
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=time_base", "-of", "csv=p=0"])
        .arg(input)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| Error::io(format!("running {}", ffprobe_binary()), error))?;
    let stated = String::from_utf8_lossy(&output.stdout);
    let base = stated.trim().trim_end_matches(',');
    // why: MPEG-4 Part 2 takes no time base finer than 1/65535.
    let fits = |(_, denominator): (&str, &str)| x264 || denominator.parse::<u32>().is_ok_and(|d| d <= 65535);
    Ok(if base.split_once('/').is_some_and(fits) { base.to_owned() } else { "1/60000".to_owned() })
}

fn scenes(job: &Job, clip: &Clip, partial: &Path) -> Result<(), Error> {
    let mut command = reading(job);
    command.args([
        "-map",
        "0:v:0",
        "-vf",
        "scdet,metadata=mode=select:key=lavfi.scd.time,metadata=print:file=-",
        "-f",
        "null",
        "-",
    ]);
    let printed = finish(command)?;
    let from = job.from.unwrap_or(0.0);
    let mut cuts = Vec::new();
    let mut score = None;
    for line in String::from_utf8_lossy(&printed).lines() {
        if let Some(value) = line.strip_prefix("lavfi.scd.score=") {
            score = value.trim().parse::<f64>().ok();
        } else if let Some(value) = line.strip_prefix("lavfi.scd.time=")
            && let (Ok(time), Some(score)) = (value.trim().parse::<f64>(), score.take())
        {
            cuts.push(json!({ "t": ((time + from) * 1e6).round() / 1e6, "score": score }));
        }
    }
    let found = json!({ "kind": "supermotion-scenes", "version": 1, "duration": clip.duration, "cuts": cuts });
    write_json(partial, &found)
}
