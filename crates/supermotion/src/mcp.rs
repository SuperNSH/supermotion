use std::{
    io::{BufRead, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use nsh_media::{DecoderKill, SubtitleTrack};
use nsh_render::{Gpu, ImageStore};
use nsh_scene::display::{DisplayItem, DisplayList, LayerBlend, LayerFilter, Paint, Rect, Rgba, ShaderItem, TextItem};
use serde_json::{Map, Value, json};

use crate::{
    Cancel, Crop, DriverOptions, Error, Extensions, ImageFormat, RenderJob, audio_qa,
    bundle::{Bundle, CompileOptions, app_root, compile_with},
    catalogue,
    cli::{
        add_json, add_list_json, check_json, check_options, default_codec, still_format, studio_document,
        studio_document_with_meta, timeline_json, unique_in_order,
    },
    compositions_with, doctor,
    find::{self, Finder},
    registry, remote,
    render::{self, StepSetup, Stepper, StillSession, StillSessionConfig, StillTarget},
    report,
    review::{
        self, DiffJob, Edges, Every, Sampling, Source as ReviewSource, StripJob, StripOptions, Xf, element_boxes,
        is_png, split_text, text_color, text_font_size,
    },
    segment_cache::Stamp,
    show, skill,
    studio_edits::{self, ChosenDocument, Stage, StageSetup, props_over_studio, studio_tracks},
    timespec::{self, Loader, Offset, TimeList, TimePoint, TimeRange, Timeline},
};

const PROTOCOL_VERSION: &str = "2024-11-05";
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const STILL_QUALITY: u8 = 90;
const MAX_INSPECT_NODES: usize = 5000;
const HEX_BYTES: usize = 32;

#[derive(Default)]
struct McpState {
    still_cache: Option<CachedStillSession>,
}

#[derive(Clone, PartialEq)]
struct StillBaseKey {
    entry: PathBuf,
    composition: Option<String>,
    props: Option<Value>,
    studio_path: Option<PathBuf>,
    renderer: crate::Renderer,
}

struct CachedStillSession {
    base: StillBaseKey,
    scale_bits: u32,
    watched: Vec<(PathBuf, Option<Stamp>)>,
    session: StillSession,
}

impl CachedStillSession {
    fn is_fresh(&self) -> bool {
        if self.session.is_broken() {
            return false;
        }
        for (path, stamp) in &self.watched {
            if Stamp::of(path) != *stamp {
                return false;
            }
        }
        for (path, stamp) in self.session.asset_reads() {
            if Stamp::of(&path) != stamp {
                return false;
            }
        }
        true
    }
}

fn collect_watched_files(entry: &Path, bundle: &Bundle, studio_path: Option<&Path>) -> Vec<(PathBuf, Option<Stamp>)> {
    let mut paths = Vec::new();
    paths.push(entry.to_path_buf());
    paths.push(bundle.entry().to_path_buf());
    for file in &bundle.user_files {
        paths.push(file.clone());
    }
    if let Ok(root) = app_root(bundle.entry()) {
        paths.push(root.join("nsh.json"));
    }
    if let Some(studio) = studio_path {
        paths.push(studio.to_path_buf());
    }
    paths.sort();
    paths.dedup();
    paths
        .into_iter()
        .map(|path| {
            let stamp = Stamp::of(&path);
            (path, stamp)
        })
        .collect()
}

pub(crate) fn serve(
    input: impl BufRead,
    mut output: impl Write,
    cwd: &Path,
    extensions: &Extensions,
) -> Result<(), Error> {
    let mut state = McpState::default();
    for line in input.split(b'\n') {
        let line = line.map_err(|error| Error::io("reading an MCP request", error))?;
        if line.trim_ascii().is_empty() {
            continue;
        }
        let response = match serde_json::from_slice::<Value>(&line) {
            Ok(request) => handle_with(&request, cwd, extensions, &mut state),
            Err(error) => Some(failure(Value::Null, PARSE_ERROR, format!("the request is not JSON: {error}"))),
        };
        if let Some(response) = response {
            writeln!(output, "{response}")
                .and_then(|()| output.flush())
                .map_err(|error| Error::io("writing an MCP response", error))?;
        }
    }
    Ok(())
}

#[cfg(test)]
fn handle(request: &Value, cwd: &Path, extensions: &Extensions) -> Option<Value> {
    let mut state = McpState::default();
    handle_with(request, cwd, extensions, &mut state)
}

fn handle_with(request: &Value, cwd: &Path, extensions: &Extensions, state: &mut McpState) -> Option<Value> {
    if !request.is_object() {
        return Some(failure(Value::Null, INVALID_REQUEST, "the request is not a JSON object".to_owned()));
    }
    let id = request.get("id").cloned()?;
    let Some(method) = request.get("method").and_then(Value::as_str) else {
        return Some(failure(id, INVALID_REQUEST, "the request names no method".to_owned()));
    };
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => Ok(initialize()),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => call(&params, cwd, extensions, state),
        other => Err((METHOD_NOT_FOUND, format!("no method named {other}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => failure(id, code, message),
    })
}

fn failure(id: Value, code: i64, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn initialize() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "supermotion", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "Paths are relative to the working directory and must stay inside it. Call find with what you want in plain words before writing a component or setting by hand, and show for a name's props; if find says something is not supported, say so instead of faking it.",
    })
}

fn tools() -> Value {
    json!([
        {
            "name": "compositions",
            "description": "List the compositions a TSX entry registers, with size, timing and the props schema.",
            "inputSchema": {
                "type": "object",
                "properties": { "entry": { "type": "string", "description": "The TSX entry or app directory." } },
                "required": ["entry"],
                "additionalProperties": false,
            },
        },
        {
            "name": "still",
            "description": "Render one frame, or a list of frames, of a composition to .png, .jpg, .jpeg or .webp files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "entry": { "type": "string" },
                    "output": { "type": "string", "description": "The image file to write; a list writes out-00012.png and so on." },
                    "frame": {
                        "type": ["integer", "string"],
                        "description": "A frame (120), time (3.2s, 1:05.5), percent (50%), end, scene (Intro, #2, Intro[1]) or scene offset (Intro@1.2s); comma separated for several.",
                    },
                    "crop": { "type": "string", "description": "x,y,w,h in composition pixels; renders zoomed to about 960 pixels wide." },
                    "ids": { "type": "boolean", "description": "Draw numbered boxes over texts and images on a .png and list them." },
                    "composition": { "type": "string" },
                    "studio": { "type": "string", "description": "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over it and join its sound." },
                    "props": { "type": "object", "description": "Merged over the composition's defaultProps." },
                    "scale": { "type": "number", "exclusiveMinimum": 0 },
                    "renderer": { "type": "string", "enum": ["auto", "cpu", "gpu"] },
                    "allow_slow_cpu": { "type": "boolean", "description": "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without refusing." },
                },
                "required": ["entry", "output"],
                "additionalProperties": false,
            },
        },
        {
            "name": "render",
            "description": "Render a composition to a video file: .mp4, .mov, .webm or .gif.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "entry": { "type": "string" },
                    "output": { "type": "string", "description": "The video file to write." },
                    "frames": { "type": "string", "description": "A range: 30-59, 1s..2s, a scene (Intro) or Intro..Outro." },
                    "composition": { "type": "string" },
                    "studio": { "type": "string", "description": "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over it and join its sound." },
                    "props": { "type": "object" },
                    "scale": { "type": "number", "exclusiveMinimum": 0 },
                    "renderer": { "type": "string", "enum": ["auto", "cpu", "gpu"] },
                    "allow_slow_cpu": { "type": "boolean", "description": "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without refusing." },
                    "subtitles": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Subtitle tracks viewers can switch on, such as eng=en.srt (SRT or VTT). Not with frames.",
                    },
                },
                "required": ["entry", "output"],
                "additionalProperties": false,
            },
        },
        {
            "name": "strip",
            "description": "Write a contact sheet (.png) of a composition's frames, optionally with onion-skin trails.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "entry": { "type": "string", "description": "The TSX entry or app directory." },
                    "output": { "type": "string", "description": "The contact sheet .png file to write." },
                    "count": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 256,
                        "description": "Number of thumbnails, 1 to 256. Conflicts with every.",
                    },
                    "every": {
                        "type": "number",
                        "exclusiveMinimum": 0,
                        "description": "Seconds between thumbnails. Conflicts with count.",
                    },
                    "cols": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 16,
                        "description": "Thumbnails per row, 1 to 16 (default 4).",
                    },
                    "scale": {
                        "type": "number",
                        "exclusiveMinimum": 0,
                        "description": "Device pixels per point (default 0.25).",
                    },
                    "composition": { "type": "string" },
                    "studio": { "type": "string", "description": "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over it and join its sound." },
                    "props": { "type": "object", "description": "Merged over the composition's defaultProps." },
                    "onion": {
                        "type": "boolean",
                        "description": "Composite prior sampled frames at decaying alpha onto each tile.",
                    },
                    "frames": { "type": "string", "description": "Sample only this range: 30-59, 1s..2s, Intro or Intro..Outro." },
                    "at": { "type": "string", "description": "Exact times, comma separated: 0s,Intro@50%,end. Conflicts with count, every and frames." },
                    "crop": { "type": "string", "description": "x,y,w,h in composition pixels to keep of each thumbnail." },
                    "renderer": { "type": "string", "enum": ["auto", "cpu", "gpu"] },
                    "allow_slow_cpu": { "type": "boolean", "description": "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without refusing." },
                },
                "required": ["entry", "output"],
                "additionalProperties": false,
            },
        },
        {
            "name": "check",
            "description": "Compile and check a composition for layout, contrast, blank/frozen spans, pops, glyphs and audio.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "entry": { "type": "string", "description": "The TSX entry or app directory." },
                    "composition": { "type": "string" },
                    "studio": { "type": "string", "description": "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over it and join its sound." },
                    "props": { "type": "object", "description": "Merged over the composition's defaultProps." },
                    "scale": {
                        "type": "number",
                        "exclusiveMinimum": 0,
                        "description": "Device pixels per point (default 0.25).",
                    },
                    "frames": { "type": "string", "description": "Check only this range: 30-59, 1s..2s, Intro or Intro..Outro." },
                    "every": { "type": ["integer", "string"], "description": "Check every Nth frame (5) or one frame per interval (0.5s)." },
                    "failOn": { "type": "string", "enum": ["error", "warning"], "description": "What makes the check fail (default error)." },
                    "safeArea": { "type": "boolean", "description": "Flag text outside the 90% title-safe area." },
                    "captionZone": { "type": "number", "exclusiveMinimum": 0, "exclusiveMaximum": 100, "description": "Flag text in this bottom percent of the frame." },
                    "snapshots": { "type": "string", "description": "A folder for cropped PNG evidence of each finding." },
                    "renderer": { "type": "string", "enum": ["auto", "cpu", "gpu"] },
                    "allow_slow_cpu": { "type": "boolean", "description": "Allow CPU rendering of GPU-heavy or ray-traced 3D scenes without refusing." },
                    "systemFonts": { "type": "boolean" },
                    "timeout": { "type": "number", "exclusiveMinimum": 0, "description": "Seconds a delayRender may hold a frame." },
                },
                "required": ["entry"],
                "additionalProperties": false,
            },
        },
        {
            "name": "timeline",
            "description": "List a composition's size, fps, duration, <Sequence> scenes with frame and second ranges, and audio and video clips.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "entry": { "type": "string", "description": "The TSX entry or app directory." },
                    "composition": { "type": "string" },
                    "studio": { "type": "string", "description": "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over it and join its sound." },
                    "props": { "type": "object", "description": "Merged over the composition's defaultProps." },
                },
                "required": ["entry"],
                "additionalProperties": false,
            },
        },
        {
            "name": "diff",
            "description": "Compare two PNG stills, PNG frame directories, or video files.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "a": { "type": "string", "description": "First .png still, PNG directory, or video file." },
                    "b": { "type": "string", "description": "Second .png still, PNG directory, or video file." },
                    "threshold": {
                        "type": "number",
                        "exclusiveMinimum": 0,
                        "maximum": 1,
                        "description": "Minimum similarity from 0 to 1 (default 0.98).",
                    },
                    "output": {
                        "type": "string",
                        "description": "Where the worst differing frame .png is written (default diff.png).",
                    },
                },
                "required": ["a", "b"],
                "additionalProperties": false,
            },
        },
        {
            "name": "inspect",
            "description": "Inspect a composition's layout, scene tree and display items at a frame.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "entry": { "type": "string", "description": "The TSX entry or app directory." },
                    "frame": {
                        "type": ["integer", "string"],
                        "description": "The frame to inspect (default 0): 120, 3.2s, 50%, end, Intro or Intro@50%.",
                    },
                    "elements": { "type": "boolean", "description": "Add the bounding box of each visible text and image." },
                    "composition": { "type": "string" },
                    "studio": { "type": "string", "description": "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over it and join its sound." },
                    "props": { "type": "object", "description": "Merged over the composition's defaultProps." },
                    "scale": {
                        "type": "number",
                        "exclusiveMinimum": 0,
                        "description": "Device pixels per point (default 1).",
                    },
                },
                "required": ["entry"],
                "additionalProperties": false,
            },
        },
        {
            "name": "doctor",
            "description": "Check ffmpeg, encoders, fonts, GPU, painters, speech and transcription.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false,
            },
        },
        {
            "name": "skill",
            "description": "The guide for writing supermotion videos, or one reference page such as timing or data.",
            "inputSchema": {
                "type": "object",
                "properties": { "area": { "type": "string" } },
                "additionalProperties": false,
            },
        },
        {
            "name": "audio_analyze",
            "description": "Measure the loudness of a composition's mix or an audio file per EBU R128: integrated LUFS, loudness range, momentary and short-term maxima, sample and true peak, clipped samples, silent ranges and each <Sequence>. Optionally draws a waveform PNG.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "entry": { "type": "string", "description": "The TSX entry or app directory, or an audio file." },
                    "frames": { "type": "string", "description": "Frames of an entry to measure, such as 30-59 or 1.5s..4s." },
                    "waveform": { "type": "string", "description": "A .png to draw the waveform and loudness curve to." },
                    "composition": { "type": "string" },
                    "studio": { "type": "string", "description": "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over it and join its sound." },
                    "props": { "type": "object" },
                },
                "required": ["entry"],
                "additionalProperties": false,
            },
        },
        {
            "name": "audio_at",
            "description": "List the clips playing at given times of a composition: file, file time, gain, voice, ducking, rate and pan.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "entry": { "type": "string" },
                    "times": { "type": "string", "description": "Comma separated: 90, 1.5s, 1:05.5, 50%, start, end, Intro or Intro@50%." },
                    "composition": { "type": "string" },
                    "studio": { "type": "string", "description": "A Studio sidecar (<entry>.studio.json) whose layers for the composition paint over it and join its sound." },
                    "props": { "type": "object" },
                },
                "required": ["entry", "times"],
                "additionalProperties": false,
            },
        },
        {
            "name": "find",
            "description": "Search every component, setting, effect, command and recipe in plain words. Each need gets its matches with a paste-ready example, or says it is not supported and names the nearest thing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "needs": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "description": "What is wanted, one need each, such as shiny metal or HDRI.",
                    },
                    "kind": { "type": "string", "enum": catalogue::KINDS, "description": "Answer with this kind only." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 255, "description": "Matches for each need, 3 by default." },
                },
                "required": ["needs"],
                "additionalProperties": false,
            },
        },
        {
            "name": "show",
            "description": "Describe names as find prints them: import, props or keys with their types, an example and the guide page.",
            "inputSchema": {
                "type": "object",
                "properties": { "names": { "type": "array", "items": { "type": "string" }, "minItems": 1 } },
                "required": ["names"],
                "additionalProperties": false,
            },
        },
        {
            "name": "add",
            "description": "Copy the source of a ready-made item (a divider, caption look, lower third and so on) into the project, or list the official ones. Nothing is downloaded.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "names": { "type": "array", "items": { "type": "string" }, "description": "Official item names, or an item's folder or item.json." },
                    "list": { "type": "boolean", "description": "List the official items and write nothing. Do not pass names with it." },
                    "dir": { "type": "string", "description": "The folder to write to (default components)." },
                    "dryRun": { "type": "boolean", "description": "Report what would be written, and write nothing." },
                    "force": { "type": "boolean", "description": "Replace files that have the user's changes." },
                    "diff": { "type": "boolean", "description": "Report how the files differ from the incoming ones, and write nothing." },
                    "allowLicense": { "type": "array", "items": { "type": "string" }, "description": "Also accept items under these licences (SPDX ids)." },
                },
                "additionalProperties": false,
            },
        },
    ])
}

fn call(params: &Value, cwd: &Path, extensions: &Extensions, state: &mut McpState) -> Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| (INVALID_PARAMS, "tools/call needs the tool's name".to_owned()))?;
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(given) => given.clone(),
    };
    check_arguments(name, &arguments).map_err(|message| (INVALID_PARAMS, message))?;
    let outcome = match name {
        "compositions" => compositions_tool(&arguments, cwd, extensions),
        "still" => still_tool(&arguments, cwd, extensions, state),
        "render" => render_tool(&arguments, cwd, extensions),
        "strip" => strip_tool(&arguments, cwd, extensions),
        "check" => check_tool(&arguments, cwd, extensions),
        "timeline" => timeline_tool(&arguments, cwd, extensions),
        "diff" => diff_tool(&arguments, cwd),
        "inspect" => inspect_tool(&arguments, cwd, extensions),
        "doctor" => doctor_tool(),
        "skill" => skill_tool(&arguments),
        "audio_analyze" => audio_analyze_tool(&arguments, cwd, extensions),
        "audio_at" => audio_at_tool(&arguments, cwd, extensions),
        "find" => find_tool(&arguments),
        "show" => show_tool(&arguments),
        "add" => add_tool(&arguments, cwd),
        other => {
            return Err((
                INVALID_PARAMS,
                format!(
                    "no tool named {other}; the tools are compositions, still, render, strip, check, timeline, diff, inspect, doctor, skill, audio_analyze, audio_at, find, show, add"
                ),
            ));
        }
    };
    Ok(match outcome {
        Ok(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": false }),
        Err(message) => json!({ "content": [{ "type": "text", "text": message }], "isError": true }),
    })
}

fn check_arguments(name: &str, arguments: &Value) -> Result<(), String> {
    let list = tools();
    let Some(tool) = list.as_array().into_iter().flatten().find(|tool| tool["name"] == name) else {
        return Ok(());
    };
    let allowed: Vec<&str> = tool["inputSchema"]["properties"]
        .as_object()
        .map(|properties| properties.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let Some(object) = arguments.as_object() else {
        return Err(format!("the arguments of {name} must be a JSON object, got {arguments}"));
    };
    match object.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(key) if allowed.is_empty() => Err(format!("{name} takes no arguments, got {key:?}")),
        Some(key) => Err(format!("{name} takes no argument named {key:?}; its arguments are {}", allowed.join(", "))),
        None => Ok(()),
    }
}

fn add_tool(arguments: &Value, cwd: &Path) -> Result<String, String> {
    let names = optional_texts(arguments, "names")?;
    let dry_run = optional_bool(arguments, "dryRun")?.unwrap_or(false);
    let force = optional_bool(arguments, "force")?.unwrap_or(false);
    let diff = optional_bool(arguments, "diff")?.unwrap_or(false);
    if optional_bool(arguments, "list")?.unwrap_or(false) {
        if !names.is_empty() || diff {
            return Err("pass list without names and diff".to_owned());
        }
        let items = registry::official().map_err(|error| error.to_string())?;
        return Ok(add_list_json(&items).to_string());
    }
    if names.is_empty() {
        return Err("pass names, or list".to_owned());
    }
    if diff && force {
        return Err("pass diff or force, not both".to_owned());
    }
    for name in &names {
        if remote::is_remote(name) {
            return Err(format!("add: {name}: run `supermotion add` on the command line to download an item"));
        }
        if registry::is_path(name) {
            item_inside(cwd, name)?;
        }
    }
    let request = registry::Request {
        names: &names,
        dir: optional_text(arguments, "dir")?.unwrap_or("components"),
        allowed_licenses: &optional_texts(arguments, "allowLicense")?,
        force,
        dry_run,
        diff,
    };
    let added = registry::add(cwd, &request).map_err(|error| error.to_string())?;
    let mut report = add_json(&added, dry_run || diff);
    if !added.unofficial.is_empty() {
        report["unofficial"] = json!(added.unofficial);
        report["warning"] = "not official: this code runs when you render, with the project's permissions".into();
    }
    Ok(report.to_string())
}

fn item_inside(cwd: &Path, name: &str) -> Result<(), String> {
    confined(cwd, name, false)?;
    let root = cwd.canonicalize().map_err(|error| format!("the working directory: {error}"))?;
    let given = cwd.join(name);
    let manifest = if given.is_dir() { given.join("item.json") } else { given };
    match manifest.canonicalize() {
        Ok(real) if !real.starts_with(&root) => {
            Err(format!("{name} is outside the working directory {}", root.display()))
        }
        _ => Ok(()),
    }
}

fn compositions_tool(arguments: &Value, cwd: &Path, extensions: &Extensions) -> Result<String, String> {
    let entry = confined(cwd, required_text(arguments, "entry")?, true)?;
    let list = compositions_with(&entry, extensions).map_err(|error| error.to_string())?;
    Ok(report::compositions(&entry, &list).to_string())
}

fn plain_frame_list(list: &TimeList) -> Option<Vec<u32>> {
    list.0
        .iter()
        .map(|point| match point {
            TimePoint::At(Offset::Frame(frame)) => Some(*frame),
            _ => None,
        })
        .collect()
}

fn renderer_argument(arguments: &Value) -> Result<crate::Renderer, String> {
    match optional_text(arguments, "renderer")? {
        None | Some("auto") => Ok(crate::Renderer::Auto),
        Some("cpu") => Ok(crate::Renderer::Cpu),
        Some("gpu") => Ok(crate::Renderer::Gpu),
        Some(other) => Err(format!("`renderer` is auto, cpu or gpu, got {other:?}")),
    }
}

fn still_tool(arguments: &Value, cwd: &Path, extensions: &Extensions, state: &mut McpState) -> Result<String, String> {
    let entry = confined(cwd, required_text(arguments, "entry")?, true)?;
    let output = confined(cwd, required_text(arguments, "output")?, false)?;
    let studio_path = optional_text(arguments, "studio")?.map(|raw| confined(cwd, raw, true)).transpose()?;
    let composition = optional_text(arguments, "composition")?.map(str::to_owned);
    let props = props_argument(arguments)?;
    let requested_scale = optional_scale(arguments)?;
    let scale_given = arguments.get("scale").is_some_and(|value| !value.is_null());
    let renderer = renderer_argument(arguments)?;
    let allow_slow_cpu = optional_bool(arguments, "allow_slow_cpu")?.unwrap_or(false);
    let list: TimeList = optional_spec(arguments, "frame")?.unwrap_or_else(|| "0".to_owned()).parse()?;
    let ids = optional_bool(arguments, "ids")?.unwrap_or(false);
    let format = still_format(&output, STILL_QUALITY).map_err(|error| error.to_string())?;
    if ids && format != ImageFormat::Png {
        return Err(format!("`ids` draws on a .png still; got {}", output.display()));
    }
    let view = optional_text(arguments, "crop")?.map(parse_crop_text).transpose()?;
    let base = StillBaseKey {
        entry: entry.clone(),
        composition: composition.clone(),
        props: props.clone(),
        studio_path: studio_path.clone(),
        renderer,
    };
    if state.still_cache.as_ref().is_some_and(|cached| !cached.is_fresh()) {
        state.still_cache = None;
    }
    let plain = plain_frame_list(&list);
    let same_base = state.still_cache.as_ref().is_some_and(|cached| cached.base == base);
    let (frames, scale, crop) = if same_base {
        let (bundle, meta) = {
            let cached = state.still_cache.as_ref().expect("same_base");
            (Arc::clone(cached.session.bundle()), cached.session.meta().clone())
        };
        let frames = match plain {
            Some(frames) => unique_in_order(frames),
            None if !list.uses_scenes() => unique_in_order(
                list.resolve(&Timeline::new(meta.fps, meta.duration_in_frames, &[]))
                    .map_err(|error| error.to_string())?,
            ),
            None => {
                let studio =
                    studio_document_with_meta(studio_path.as_deref(), &meta).map_err(|error| error.to_string())?;
                let mut source = ReviewSource::new(&entry).with_bundle(Arc::clone(&bundle));
                source.composition = composition.clone();
                source.props = props.clone();
                source.studio = studio;
                source.extensions = extensions.clone();
                unique_in_order(timespec::resolve_list(&source, None, &list).map_err(|error| error.to_string())?)
            }
        };
        let mut scale = requested_scale;
        let mut crop = None;
        if let Some(area) = view {
            if !scale_given {
                scale = crate::cli::zoom_for(area.width, meta.width, meta.height);
            }
            crop = Some(crate::cli::zoom_crop(area, scale));
        }
        if state.still_cache.as_ref().is_none_or(|cached| cached.scale_bits != scale.to_bits()) {
            let studio = studio_document_with_meta(studio_path.as_deref(), &meta).map_err(|error| error.to_string())?;
            let watched = collect_watched_files(&entry, &bundle, studio_path.as_deref());
            let session = StillSession::open(StillSessionConfig {
                entry: entry.clone(),
                bundle: Some(bundle),
                composition,
                scale,
                fps: None,
                props,
                motion_blur: None,
                system_fonts: false,
                cancel: Cancel::new(),
                delay_timeout: DriverOptions::default().delay_timeout,
                extensions: extensions.clone(),
                renderer,
                allow_software_gpu: false,
                allow_slow_cpu,
                interactive_cpu_prompt: false,
                studio,
                initial_frame: frames.iter().min().copied(),
                crop,
            })
            .map_err(|error| error.to_string())?;
            state.still_cache = Some(CachedStillSession { base, scale_bits: scale.to_bits(), watched, session });
        }
        (frames, scale, crop)
    } else {
        let bundle = Arc::new(
            compile_with(
                &entry,
                &CompileOptions { extensions: extensions.clone(), studio: true, ..CompileOptions::default() },
            )
            .map_err(|error| error.to_string())?,
        );
        let studio = match studio_path.as_deref() {
            Some(path) => {
                let metas = render::compositions_from_bundle(&bundle).map_err(|error| error.to_string())?;
                let meta = render::find_composition_meta(&metas, &entry, composition.as_deref())
                    .map_err(|error| error.to_string())?;
                studio_document_with_meta(Some(path), meta).map_err(|error| error.to_string())?
            }
            None => None,
        };
        let (frames, scale, crop) = match (plain, view) {
            (Some(frames), None) => (unique_in_order(frames), requested_scale, None),
            (plain, view) => {
                let mut source = ReviewSource::new(&entry).with_bundle(Arc::clone(&bundle));
                source.composition = composition.clone();
                source.props = props.clone();
                source.studio = studio.clone();
                source.extensions = extensions.clone();
                let mut loader = Loader::open_with_bundle(&source, &bundle).map_err(|error| error.to_string())?;
                let frames = match plain {
                    Some(frames) => unique_in_order(frames),
                    None => unique_in_order(
                        loader.resolve(|timeline| list.resolve(timeline)).map_err(|error| error.to_string())?,
                    ),
                };
                let mut scale = requested_scale;
                let mut crop = None;
                if let Some(area) = view {
                    let meta = loader.loaded().meta;
                    if !scale_given {
                        scale = crate::cli::zoom_for(area.width, meta.width, meta.height);
                    }
                    crop = Some(crate::cli::zoom_crop(area, scale));
                }
                (frames, scale, crop)
            }
        };
        let watched = collect_watched_files(&entry, &bundle, studio_path.as_deref());
        let session = StillSession::open(StillSessionConfig {
            entry: entry.clone(),
            bundle: Some(bundle),
            composition,
            scale,
            fps: None,
            props,
            motion_blur: None,
            system_fonts: false,
            cancel: Cancel::new(),
            delay_timeout: DriverOptions::default().delay_timeout,
            extensions: extensions.clone(),
            renderer,
            allow_software_gpu: false,
            allow_slow_cpu,
            interactive_cpu_prompt: false,
            studio,
            initial_frame: frames.iter().min().copied(),
            crop,
        })
        .map_err(|error| error.to_string())?;
        state.still_cache = Some(CachedStillSession { base, scale_bits: scale.to_bits(), watched, session });
        (frames, scale, crop)
    };

    create_parent(&output)?;
    let targets: Vec<StillTarget> = frames
        .iter()
        .map(|&frame| StillTarget {
            frame,
            output: if frames.len() > 1 { crate::cli::numbered(&output, frame) } else { output.clone() },
            format,
            crop,
            scope: None,
            capture_list: ids,
        })
        .collect();
    let mut order: Vec<usize> = (0..targets.len()).collect();
    order.sort_by_key(|&index| (targets[index].frame, index));
    let mut captures: Vec<Option<render::StillCapture>> = (0..targets.len()).map(|_| None).collect();
    if let Some(cached) = state.still_cache.as_mut() {
        cached.session.set_allow_slow_cpu(allow_slow_cpu);
        cached.session.set_expected_frames(targets.len() as u32);
    }
    for index in order {
        let result = {
            let cached = state.still_cache.as_mut().expect("cached still session");
            let result = cached.session.render_frame(&targets[index]);
            (result, cached.session.is_broken())
        };
        match result {
            (Ok(capture), _) => captures[index] = Some(capture),
            (Err(error), broken) => {
                if broken {
                    state.still_cache = None;
                }
                return Err(error.to_string());
            }
        }
    }
    let mut results = Vec::with_capacity(captures.len());
    for capture in captures.into_iter().map(|slot| slot.expect("rendered target")) {
        let mut line = report::still(&capture.summary);
        if ids {
            let list = capture.list.as_ref().expect("display list captured for ids");
            let found = review::overlay_ids_with_list(
                capture.meta_width,
                capture.meta_height,
                list,
                &capture.summary.path,
                view,
                scale,
            )
            .map_err(|error| error.to_string())?;
            line["ids"] = Value::Array(
                found
                    .iter()
                    .map(|id| {
                        let area = id.region;
                        json!({ "number": id.number, "kind": id.kind, "label": id.label, "crop": [area.x, area.y, area.width, area.height] })
                    })
                    .collect(),
            );
        }
        results.push(line);
    }
    Ok(if results.len() == 1 { results.remove(0).to_string() } else { Value::Array(results).to_string() })
}

fn studio_argument(
    arguments: &Value,
    cwd: &Path,
    entry: &Path,
    extensions: &Extensions,
) -> Result<Option<ChosenDocument>, String> {
    let path = optional_text(arguments, "studio")?.map(|raw| confined(cwd, raw, true)).transpose()?;
    let composition = optional_text(arguments, "composition")?;
    studio_document(path.as_deref(), entry, composition, extensions).map_err(|error| error.to_string())
}

fn review_source(
    arguments: &Value,
    cwd: &Path,
    entry: &Path,
    extensions: &Extensions,
    scale: f32,
) -> Result<ReviewSource, String> {
    let mut source = ReviewSource::new(entry);
    source.studio = studio_argument(arguments, cwd, entry, extensions)?;
    source.composition = optional_text(arguments, "composition")?.map(str::to_owned);
    source.props = props_argument(arguments)?;
    source.scale = optional_scale_with(arguments, scale)?;
    source.extensions = extensions.clone();
    Ok(source)
}

fn optional_spec(arguments: &Value, key: &str) -> Result<Option<String>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(value) if value.as_u64().is_some() => Ok(Some(value.to_string())),
        Some(other) => Err(format!("`{key}` must be a non-negative integer or a string, got {other}")),
    }
}

fn parse_crop_text(text: &str) -> Result<Crop, String> {
    let values: Vec<u32> = text
        .split(',')
        .map(|value| value.trim().parse::<u32>().map_err(|_| format!("{text:?} is not a crop x,y,w,h")))
        .collect::<Result<_, _>>()?;
    match values.as_slice() {
        [x, y, width, height] if *width > 0 && *height > 0 => Ok(Crop::new(*x, *y, *width, *height)),
        _ => Err(format!("{text:?} is not a crop x,y,w,h with w and h above 0")),
    }
}

fn timeline_tool(arguments: &Value, cwd: &Path, extensions: &Extensions) -> Result<String, String> {
    let entry = confined(cwd, required_text(arguments, "entry")?, true)?;
    let source = review_source(arguments, cwd, &entry, extensions, 1.0)?;
    let loaded = timespec::timeline(&source, None).map_err(|error| error.to_string())?;
    Ok(timeline_json(&loaded).to_string())
}

fn render_tool(arguments: &Value, cwd: &Path, extensions: &Extensions) -> Result<String, String> {
    let entry = confined(cwd, required_text(arguments, "entry")?, true)?;
    let output = confined(cwd, required_text(arguments, "output")?, false)?;
    let source = review_source(arguments, cwd, &entry, extensions, 1.0)?;
    let mut job = RenderJob::new(&entry, &output);
    job.extensions = extensions.clone();
    job.codec = default_codec(&output);
    job.composition = source.composition.clone();
    job.scale = source.scale;
    job.props = source.props.clone();
    job.studio = source.studio.clone();
    job.renderer = renderer_argument(arguments)?;
    job.allow_slow_cpu = optional_bool(arguments, "allow_slow_cpu")?.unwrap_or(false);
    if let Some(text) = optional_text(arguments, "frames")? {
        let range: TimeRange = text.parse()?;
        job.frames = Some(timespec::resolve_range(&source, None, &range).map_err(|error| error.to_string())?);
    }
    job.subtitles = subtitles_argument(arguments, cwd)?;
    create_parent(&output)?;
    let summary = render::render(&job, |_| {}).map_err(|error| error.to_string())?;
    Ok(report::render(&summary).to_string())
}

fn subtitles_argument(arguments: &Value, cwd: &Path) -> Result<Vec<SubtitleTrack>, String> {
    let listed = match arguments.get("subtitles") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(value) => value.as_array().ok_or("`subtitles` must be a list such as [\"eng=en.srt\"]")?,
    };
    listed
        .iter()
        .map(|item| {
            let text = item.as_str().ok_or("`subtitles` holds strings such as \"eng=en.srt\"")?;
            let mut track: SubtitleTrack = text.parse().map_err(|error: nsh_media::MediaError| error.to_string())?;
            track.path = confined(cwd, &track.path.to_string_lossy(), true)?;
            Ok(track)
        })
        .collect()
}

fn audio_analyze_tool(arguments: &Value, cwd: &Path, extensions: &Extensions) -> Result<String, String> {
    let input = confined(cwd, required_text(arguments, "entry")?, true)?;
    for name in ["frames", "studio"] {
        if optional_text(arguments, name)?.is_some() && !audio_qa::is_entry(&input) {
            return Err(format!("{name} applies only to a TSX entry, not an audio file"));
        }
    }
    let source = review_source(arguments, cwd, &input, extensions, 1.0)?;
    let frames = optional_text(arguments, "frames")?
        .map(|text| timespec::resolve_range(&source, None, &text.parse()?).map_err(|error| error.to_string()))
        .transpose()?;
    let waveform = optional_text(arguments, "waveform")?.map(|raw| confined(cwd, raw, false)).transpose()?;
    if let Some(path) = &waveform {
        create_parent(path)?;
    }
    let job = audio_qa::AnalyzeJob {
        input,
        frames,
        composition: source.composition,
        props: source.props,
        studio: source.studio,
        extensions: source.extensions,
        waveform,
        cancel: Cancel::new(),
    };
    audio_qa::analyze_job(&job).map(|report| report.to_string()).map_err(|error| error.to_string())
}

fn audio_at_tool(arguments: &Value, cwd: &Path, extensions: &Extensions) -> Result<String, String> {
    let entry = confined(cwd, required_text(arguments, "entry")?, true)?;
    let job = audio_qa::AtJob {
        studio: studio_argument(arguments, cwd, &entry, extensions)?,
        entry,
        times: required_text(arguments, "times")?.parse()?,
        composition: optional_text(arguments, "composition")?.map(str::to_owned),
        props: props_argument(arguments)?,
        extensions: extensions.clone(),
        cancel: Cancel::new(),
    };
    audio_qa::at_job(&job).map(|report| report.to_string()).map_err(|error| error.to_string())
}

fn find_tool(arguments: &Value) -> Result<String, String> {
    let needs = required_texts(arguments, "needs")?;
    let kind = optional_text(arguments, "kind")?;
    if let Some(kind) = kind
        && !catalogue::KINDS.contains(&kind)
    {
        return Err(format!("kind must be one of {}, got {kind:?}", catalogue::KINDS.join(", ")));
    }
    let limit = optional_u32(arguments, "limit")?.unwrap_or(3);
    if !(1..=255).contains(&limit) {
        return Err(format!("limit must be from 1 to 255, got {limit}"));
    }
    let finder = Finder::load()?;
    let answers: Vec<_> = needs.iter().map(|need| (need, finder.find(need, kind, limit as usize))).collect();
    Ok(find::report(&answers).to_string())
}

fn show_tool(arguments: &Value) -> Result<String, String> {
    let names = required_texts(arguments, "names")?;
    let finder = Finder::load()?;
    let items = show::items().map_err(|error| error.to_string())?;
    let results = names.iter().map(|name| show::result(name, &show::look_up(&finder, &items, name))).collect();
    Ok(show::report(results).to_string())
}

fn skill_tool(arguments: &Value) -> Result<String, String> {
    match optional_text(arguments, "area")? {
        Some(area) => skill::reference(area).map(str::to_owned).map_err(|error| error.to_string()),
        None => Ok(skill::GUIDE.to_owned()),
    }
}

fn strip_tool(arguments: &Value, cwd: &Path, extensions: &Extensions) -> Result<String, String> {
    let entry = confined(cwd, required_text(arguments, "entry")?, true)?;
    let output = confined(cwd, required_text(arguments, "output")?, false)?;
    if !is_png(&output) {
        return Err(format!("a contact sheet is written as .png; got {}", output.display()));
    }
    let count = optional_u32(arguments, "count")?;
    let every = optional_f64(arguments, "every")?;
    let at = optional_text(arguments, "at")?.map(str::parse::<TimeList>).transpose()?;
    let frames = optional_text(arguments, "frames")?.map(str::parse::<TimeRange>).transpose()?;
    if count.is_some() && every.is_some() {
        return Err("strip takes either `count` or `every`, not both".to_owned());
    }
    if at.is_some() && (count.is_some() || every.is_some() || frames.is_some()) {
        return Err("strip takes `at` without `count`, `every` or `frames`".to_owned());
    }
    let sampling = match (at, every) {
        (Some(list), _) => Sampling::At(list),
        (None, Some(seconds)) => Sampling::Every(seconds),
        (None, None) => Sampling::Count(count.unwrap_or(review::DEFAULT_STRIP_COUNT)),
    };
    let mut job = StripJob::new(&entry, &output);
    job.source = review_source(arguments, cwd, &entry, extensions, review::DEFAULT_SCALE)?;
    job.source.renderer = renderer_argument(arguments)?;
    job.source.allow_slow_cpu = optional_bool(arguments, "allow_slow_cpu")?.unwrap_or(false);
    job.sampling = sampling;
    job.columns = optional_u32(arguments, "cols")?.unwrap_or(4);
    job.frames = frames;
    job.crop = optional_text(arguments, "crop")?.map(parse_crop_text).transpose()?;
    let onion = optional_bool(arguments, "onion")?.unwrap_or(false);
    let options = StripOptions::new().with_onion(onion);
    create_parent(&output)?;
    let summary = review::strip_with(&job, &options).map_err(|error| error.to_string())?;
    Ok(json!({
        "type": "result",
        "command": "strip",
        "output": summary.output.display().to_string(),
        "frames": summary.frames,
        "width": summary.width,
        "height": summary.height,
        "onion": onion,
    })
    .to_string())
}

fn check_tool(arguments: &Value, cwd: &Path, extensions: &Extensions) -> Result<String, String> {
    let entry = confined(cwd, required_text(arguments, "entry")?, true)?;
    let mut source = review_source(arguments, cwd, &entry, extensions, review::DEFAULT_SCALE)?;
    source.system_fonts = optional_bool(arguments, "systemFonts")?.unwrap_or(false);
    if let Some(seconds) = optional_f64(arguments, "timeout")? {
        if !(seconds.is_finite() && seconds > 0.0) {
            return Err(format!("`timeout` must be a positive number of seconds, got {seconds}"));
        }
        source.delay_timeout = std::time::Duration::from_secs_f64(seconds);
    }
    source.renderer = renderer_argument(arguments)?;
    source.allow_slow_cpu = optional_bool(arguments, "allow_slow_cpu")?.unwrap_or(false);
    let fail_on_warning = match optional_text(arguments, "failOn")? {
        None | Some("error") => false,
        Some("warning") => true,
        Some(other) => return Err(format!("`failOn` is error or warning, got {other:?}")),
    };
    let frames = optional_text(arguments, "frames")?.map(str::parse::<TimeRange>).transpose()?;
    let every = optional_spec(arguments, "every")?.map(|text| text.parse::<Every>()).transpose()?;
    let snapshots = optional_text(arguments, "snapshots")?.map(|dir| confined(cwd, dir, false)).transpose()?;
    let caption_zone = optional_f64(arguments, "captionZone")?.map(|percent| percent as f32);
    let safe_area = optional_bool(arguments, "safeArea")?.unwrap_or(false);
    let options =
        check_options(frames, every, safe_area, caption_zone, snapshots).map_err(|error| error.to_string())?;
    let report = review::check_with(&source, &options).map_err(|error| error.to_string())?;
    Ok(check_json(&report, fail_on_warning).to_string())
}

fn diff_tool(arguments: &Value, cwd: &Path) -> Result<String, String> {
    let a = confined(cwd, required_text(arguments, "a")?, true)?;
    let b = confined(cwd, required_text(arguments, "b")?, true)?;
    let output_arg = optional_text(arguments, "output")?.unwrap_or("diff.png");
    let output = confined(cwd, output_arg, false)?;
    if !is_png(&output) {
        return Err(format!("diff output must be a .png file; got {}", output.display()));
    }
    let threshold = optional_f64(arguments, "threshold")?.unwrap_or(review::DEFAULT_THRESHOLD);
    if !threshold.is_finite() || threshold <= 0.0 || threshold > 1.0 {
        return Err(format!("`threshold` must be above 0 and at most 1, got {threshold}"));
    }
    let mut job = DiffJob::new(&a, &b);
    job.threshold = threshold;
    job.output = output;
    let report = review::diff(&job).map_err(|error| error.to_string())?;
    Ok(json!({
        "type": "result",
        "command": "diff",
        "a": job.a.display().to_string(),
        "b": job.b.display().to_string(),
        "passed": report.passed(),
        "threshold": job.threshold,
        "compared": report.similarities.len(),
        "framesA": report.frames_a,
        "framesB": report.frames_b,
        "belowThreshold": report.below_threshold,
        "unmatched": report.unmatched,
        "worst": report.worst.map(|(frame, similarity)| json!({ "frame": frame, "similarity": similarity })),
        "image": report.image.map(|path| path.display().to_string()),
        "similarities": report.similarities,
    })
    .to_string())
}

fn inspect_tool(arguments: &Value, cwd: &Path, extensions: &Extensions) -> Result<String, String> {
    let entry = confined(cwd, required_text(arguments, "entry")?, true)?;
    let source = review_source(arguments, cwd, &entry, extensions, 1.0)?;
    let frame: TimePoint = optional_spec(arguments, "frame")?.unwrap_or_else(|| "0".to_owned()).parse()?;
    let elements = optional_bool(arguments, "elements")?.unwrap_or(false);
    inspect_composition(&source, &frame, elements).map(|report| report.to_string()).map_err(|error| error.to_string())
}

pub(crate) fn inspect_composition(source: &ReviewSource, frame: &TimePoint, elements: bool) -> Result<Value, Error> {
    let scale = source.scale;
    if !(scale.is_finite() && scale > 0.0) {
        return Err(Error::invalid(format!("scale must be a positive number, got {scale}")));
    }
    let bundle = match &source.bundle {
        Some(bundle) if bundle.studio => Arc::clone(bundle),
        _ => Arc::new(compile_with(
            &source.entry,
            &CompileOptions {
                extensions: source.extensions.clone(),
                studio: true,
                fps: source.fps,
                ..CompileOptions::default()
            },
        )?),
    };
    let frame = match frame {
        TimePoint::At(Offset::Frame(frame)) => *frame,
        TimePoint::Scene(..) => {
            Loader::open_with_bundle(source, &bundle)?.resolve(|timeline| frame.resolve(timeline))?
        }
        _ => {
            let meta = Loader::open_with_bundle(source, &bundle)?.loaded().meta;
            frame.resolve(&Timeline::new(meta.fps, meta.duration_in_frames, &[]))?
        }
    };
    let props = props_over_studio(source.studio.as_ref(), source.props.clone());
    let decoders = DecoderKill::default();
    let mut stepper = Stepper::start(
        &bundle,
        StepSetup {
            scale,
            props: props.as_ref(),
            composition: source.composition.as_deref(),
            motion_blur: None,
            system_fonts: source.system_fonts,
            decoders: decoders.clone(),
            gpu: Some(Gpu::lazy()),
            gpu_views: true,
            warnings: false,
            delay_timeout: source.delay_timeout,
            images: ImageStore::default(),
        },
        || false,
    )?;
    let meta = stepper.meta().clone();
    if frame >= meta.duration_in_frames {
        return Err(Error::invalid(format!(
            "frame {frame} is outside the {} frames of {}",
            meta.duration_in_frames, meta.id
        )));
    }
    for index in 0..frame {
        stepper.step(index, false)?;
    }
    let mut stepped =
        stepper.step(frame, true)?.ok_or_else(|| Error::engine(format!("frame {frame} produced no display list")))?;
    let stage = StageSetup {
        entry: &source.entry,
        meta: &meta,
        scale,
        fonts: stepper.fonts(),
        assets: &stepper.assets(),
        decoders,
    };
    if let Some(mut studio) = Stage::open(source.studio.as_ref(), stage)? {
        let overlay = studio.frame(frame)?;
        if !overlay.is_empty() {
            stepped = studio_edits::stepped_with(&stepped, &overlay);
        }
    }
    let (list, _) = stepped.parts.first().ok_or_else(|| Error::engine(format!("frame {frame} has no display list")))?;
    let (tree, texts, truncated) = inspect_display_list(list);
    let mut tracks = stepper.studio().tracks;
    tracks.extend(studio_tracks(source.studio.as_ref(), &meta));
    let tracks: Vec<Value> = tracks
        .into_iter()
        .map(|track| {
            json!({
                "kind": track.kind,
                "name": track.name,
                "from": track.from,
                "end": track.end,
                "depth": track.depth,
                "sound": track.sound,
            })
        })
        .collect();
    let mut report = json!({
        "type": "result",
        "command": "inspect",
        "composition": meta.id,
        "frame": frame,
        "time": meta.time(frame),
        "width": meta.width,
        "height": meta.height,
        "fps": meta.fps,
        "durationInFrames": meta.duration_in_frames,
        "scale": scale,
        "pixelWidth": list.size().width,
        "pixelHeight": list.size().height,
        "displayListHash": hex_digest(&stepped.key),
        "itemCount": list.len(),
        "truncated": truncated,
        "tracks": tracks,
        "texts": texts,
        "tree": tree,
    });
    if elements {
        report["elements"] = Value::Array(
            element_boxes(list)
                .into_iter()
                .enumerate()
                .map(|(position, (kind, label, bounds))| {
                    json!({ "number": position + 1, "kind": kind, "label": label, "bounds": edges_json(bounds) })
                })
                .collect(),
        );
    }
    Ok(report)
}

fn doctor_tool() -> Result<String, String> {
    let checks = doctor::run();
    let failed = checks.iter().filter(|check| check.status == doctor::Status::Fail).count();
    let warnings = checks.iter().filter(|check| check.status == doctor::Status::Warn).count();
    let list: Vec<Value> = checks
        .iter()
        .map(|check| {
            json!({
                "name": check.name,
                "status": check.status.as_str(),
                "detail": check.detail,
            })
        })
        .collect();
    Ok(json!({
        "type": "result",
        "command": "doctor",
        "ok": failed == 0,
        "failed": failed,
        "warnings": warnings,
        "checks": list,
    })
    .to_string())
}

struct TreeFrame {
    kind: &'static str,
    xf: Xf,
    clip: Option<Edges>,
    props: Map<String, Value>,
    children: Vec<Value>,
}

impl TreeFrame {
    fn new(kind: &'static str, xf: Xf, clip: Option<Edges>) -> Self {
        Self { kind, xf, clip, props: Map::new(), children: Vec::new() }
    }

    fn into_json(self) -> Value {
        let mut object = self.props;
        object.insert("kind".into(), Value::String(self.kind.into()));
        if let Some(clip) = self.clip {
            object.insert("clip".into(), edges_json(clip));
        }
        object.insert("children".into(), Value::Array(self.children));
        Value::Object(object)
    }
}

fn inspect_display_list(list: &DisplayList) -> (Value, Vec<Value>, bool) {
    let canvas = list.size();
    let mut stack = vec![TreeFrame::new("root", Xf::IDENTITY, None)];
    let mut texts = Vec::new();
    let mut listed = None;
    let truncated = list.len() > MAX_INSPECT_NODES;

    for item in list.items().iter().take(MAX_INSPECT_NODES) {
        match item {
            DisplayItem::Save => {
                let top = stack.last().expect("root frame");
                stack.push(TreeFrame::new("group", top.xf, top.clip));
            }
            DisplayItem::SaveLayerAlpha { alpha } => {
                let top = stack.last().expect("root frame");
                let mut frame = TreeFrame::new("layer", top.xf, top.clip);
                frame.props.insert("opacity".into(), json!(alpha));
                stack.push(frame);
            }
            DisplayItem::SaveLayerFilter { filters } => {
                let top = stack.last().expect("root frame");
                let mut frame = TreeFrame::new("layer", top.xf, top.clip);
                frame.props.insert("filters".into(), filters_json(filters));
                stack.push(frame);
            }
            DisplayItem::SaveLayerBlend { alpha, blend } => {
                let top = stack.last().expect("root frame");
                let mut frame = TreeFrame::new("layer", top.xf, top.clip);
                frame.props.insert("opacity".into(), json!(alpha));
                frame.props.insert("blend".into(), Value::String(blend_label(*blend)));
                stack.push(frame);
            }
            DisplayItem::BackdropFilter { filters, alpha } => {
                let top = stack.last().expect("root frame");
                let mut frame = TreeFrame::new("backdropLayer", top.xf, top.clip);
                frame.props.insert("opacity".into(), json!(alpha));
                frame.props.insert("filters".into(), filters_json(filters));
                stack.push(frame);
            }
            DisplayItem::SaveLayerShader { item } => {
                let top = stack.last().expect("root frame");
                let mut frame = TreeFrame::new("shaderLayer", top.xf, top.clip);
                insert_shader_props(&mut frame.props, item);
                stack.push(frame);
            }
            DisplayItem::Restore | DisplayItem::RestoreLayer => {
                if stack.len() > 1 {
                    let closed = stack.pop().expect("non-root frame").into_json();
                    stack.last_mut().expect("parent frame").children.push(closed);
                }
            }
            DisplayItem::Translate { x, y } => {
                let top = stack.last_mut().expect("root frame");
                top.xf = top.xf.compose(Xf::translate(*x, *y));
                top.props.insert("translate".into(), json!([x, y]));
            }
            DisplayItem::Concat(matrix) => {
                let top = stack.last_mut().expect("root frame");
                if let Some(affine) = matrix.affine() {
                    top.xf = top.xf.compose(Xf::from_affine(affine));
                    top.props.insert(
                        "transform".into(),
                        json!([
                            affine.scale_x,
                            affine.skew_y,
                            affine.skew_x,
                            affine.scale_y,
                            affine.trans_x,
                            affine.trans_y,
                        ]),
                    );
                } else {
                    top.props.insert("transform3d".into(), json!(matrix.0));
                }
            }
            DisplayItem::ClipRect(rect) | DisplayItem::ClipRRect { rect, .. } => {
                let top = stack.last_mut().expect("root frame");
                let edges = top.xf.edges(*rect);
                top.clip = Some(top.clip.map_or(edges, |existing| existing.intersect(edges)));
            }
            DisplayItem::ClipPath { shape } => {
                let top = stack.last_mut().expect("root frame");
                top.props.insert("clipPathSegments".into(), json!(shape.segments.len()));
            }
            DisplayItem::FillRect { rect, paint } => {
                let top = stack.last_mut().expect("root frame");
                let bounds = top.xf.edges(*rect);
                top.children.push(json!({
                    "kind": "rect",
                    "rect": rect_json(*rect),
                    "bounds": edges_json(bounds),
                    "paint": paint_json(paint),
                    "clipped": is_clipped(bounds, canvas.width, canvas.height),
                }));
            }
            DisplayItem::FillRRect(fill) => {
                let top = stack.last_mut().expect("root frame");
                let bounds = top.xf.edges(fill.rect);
                top.children.push(json!({
                    "kind": "rect",
                    "rect": rect_json(fill.rect),
                    "bounds": edges_json(bounds),
                    "radii": [fill.radii.top_left, fill.radii.top_right, fill.radii.bottom_right, fill.radii.bottom_left],
                    "paint": paint_json(&fill.paint),
                    "clipped": is_clipped(bounds, canvas.width, canvas.height),
                }));
            }
            DisplayItem::StrokeRRect(item) => {
                let top = stack.last_mut().expect("root frame");
                let bounds = top.xf.edges(item.rect);
                top.children.push(json!({
                    "kind": "border",
                    "rect": rect_json(item.rect),
                    "bounds": edges_json(bounds),
                    "widths": item.stroke.widths,
                }));
            }
            DisplayItem::BoxShadow(shadow) => {
                let top = stack.last_mut().expect("root frame");
                let bounds = top.xf.edges(shadow.rect);
                top.children.push(json!({
                    "kind": "shadow",
                    "rect": rect_json(shadow.rect),
                    "bounds": edges_json(bounds),
                    "blur": shadow.blur,
                    "spread": shadow.spread,
                    "inset": shadow.inset,
                    "color": rgba_hex(shadow.color),
                }));
            }
            DisplayItem::Text(text) => {
                let top = stack.last_mut().expect("root frame");
                let node = text_node_json(text, top.xf, top.clip, canvas.width, canvas.height);
                let split = split_text(text);
                if text.outline.is_none() && (split.is_none() || split != listed) {
                    texts.push(node.clone());
                    listed = split;
                }
                top.children.push(node);
            }
            DisplayItem::Image(image) => {
                let top = stack.last_mut().expect("root frame");
                let bounds = top.xf.edges(image.rect);
                top.children.push(json!({
                    "kind": "image",
                    "key": image.key.as_ref(),
                    "rect": rect_json(image.rect),
                    "bounds": edges_json(bounds),
                    "naturalSize": image.natural_size.map(|size| json!({ "width": size.width, "height": size.height })),
                    "opacity": image.opacity,
                    "clipped": is_clipped(bounds, canvas.width, canvas.height),
                }));
            }
            DisplayItem::FillPath(fill) => {
                let top = stack.last_mut().expect("root frame");
                top.children.push(json!({
                    "kind": "path",
                    "segments": fill.shape.segments.len(),
                    "paint": paint_json(&fill.paint),
                }));
            }
            DisplayItem::Canvas(canvas_item) => {
                let top = stack.last_mut().expect("root frame");
                let rect = Rect::new(0.0, 0.0, canvas_item.size.width, canvas_item.size.height);
                let bounds = top.xf.edges(rect);
                top.children.push(json!({
                    "kind": "canvas",
                    "size": { "width": canvas_item.size.width, "height": canvas_item.size.height },
                    "bounds": edges_json(bounds),
                }));
            }
            DisplayItem::ShaderFill { item, .. } => {
                let top = stack.last_mut().expect("root frame");
                let mut props = Map::new();
                props.insert("kind".into(), Value::String("shader".into()));
                insert_shader_props(&mut props, item);
                top.children.push(Value::Object(props));
            }
            DisplayItem::ShaderBackdrop { item } => {
                let top = stack.last_mut().expect("root frame");
                let mut props = Map::new();
                props.insert("kind".into(), Value::String("shaderBackdrop".into()));
                insert_shader_props(&mut props, item);
                top.children.push(Value::Object(props));
            }
        }
    }

    while stack.len() > 1 {
        let closed = stack.pop().expect("non-root frame").into_json();
        stack.last_mut().expect("parent frame").children.push(closed);
    }
    (stack.pop().expect("root frame").into_json(), texts, truncated)
}

fn text_node_json(item: &TextItem, xf: Xf, clip: Option<Edges>, width: f32, height: f32) -> Value {
    let rect = Rect::new(item.origin.x, item.origin.y, item.size.width, item.size.height);
    let bounds = xf.edges(rect);
    let font_size = text_font_size(item);
    let color = text_color(item);
    json!({
        "kind": if item.outline.is_some() { "textOutline" } else { "text" },
        "text": item.text.text,
        "rect": rect_json(rect),
        "bounds": edges_json(bounds),
        "clip": clip.map(edges_json),
        "fontSize": font_size,
        "opacity": item.opacity,
        "color": color.map(rgba_hex),
        "clipped": is_clipped(bounds, width, height),
    })
}

fn insert_shader_props(props: &mut Map<String, Value>, item: &ShaderItem) {
    props.insert("role".into(), Value::String(format!("{:?}", item.role)));
    props.insert("size".into(), json!({ "width": item.size.width, "height": item.size.height }));
    props.insert("progress".into(), json!(item.progress));
    props.insert("time".into(), json!(item.time_s));
}

fn filters_json(filters: &[LayerFilter]) -> Value {
    Value::Array(
        filters
            .iter()
            .map(|filter| match filter {
                LayerFilter::Blur { sigma } => json!({ "kind": "blur", "sigma": sigma }),
                LayerFilter::DropShadow { offset_x, offset_y, sigma, color } => json!({
                    "kind": "dropShadow",
                    "offsetX": offset_x,
                    "offsetY": offset_y,
                    "sigma": sigma,
                    "color": rgba_hex(*color),
                }),
                LayerFilter::ColorMatrix(_) => json!({ "kind": "colorMatrix" }),
            })
            .collect(),
    )
}

fn blend_label(blend: LayerBlend) -> String {
    match blend {
        LayerBlend::Css(mode) => format!("{mode:?}"),
        LayerBlend::DestinationIn => "DestinationIn".to_owned(),
    }
}

fn paint_json(paint: &Paint) -> Value {
    match paint {
        Paint::Solid(color) => json!({ "kind": "solid", "color": rgba_hex(*color) }),
        Paint::Linear(gradient) => json!({ "kind": "linearGradient", "stops": gradient.stops.len() }),
        Paint::Radial(gradient) => json!({ "kind": "radialGradient", "stops": gradient.stops.len() }),
        Paint::Conic(gradient) => json!({ "kind": "conicGradient", "stops": gradient.stops.len() }),
    }
}

fn rect_json(rect: Rect) -> Value {
    json!({ "x": rect.x, "y": rect.y, "width": rect.width, "height": rect.height })
}

fn edges_json(edges: Edges) -> Value {
    json!({ "left": edges.left, "top": edges.top, "right": edges.right, "bottom": edges.bottom })
}

fn is_clipped(bounds: Edges, width: f32, height: f32) -> bool {
    bounds.left < -0.5 || bounds.top < -0.5 || bounds.right > width + 0.5 || bounds.bottom > height + 0.5
}

fn rgba_hex(color: Rgba) -> String {
    if color.a == 255 {
        format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", color.r, color.g, color.b, color.a)
    }
}

fn hex_digest(bytes: &[u8; HEX_BYTES]) -> String {
    let mut out = String::with_capacity(HEX_BYTES * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn required_text<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, String> {
    optional_text(arguments, key)?.ok_or_else(|| format!("the tool needs `{key}`"))
}

fn required_texts(arguments: &Value, key: &str) -> Result<Vec<String>, String> {
    arguments
        .get(key)
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty())
        .and_then(|list| list.iter().map(|item| item.as_str().map(str::to_owned)).collect())
        .ok_or_else(|| format!("{key} must be a list of at least one string"))
}

fn optional_text<'a>(arguments: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(other) => Err(format!("`{key}` must be a string, got {other}")),
    }
}

fn optional_texts(arguments: &Value, key: &str) -> Result<Vec<String>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(value) => value
            .as_array()
            .and_then(|list| list.iter().map(|item| item.as_str().map(str::to_owned)).collect())
            .ok_or_else(|| format!("`{key}` must be a list of strings, got {value}")),
    }
}

fn optional_u32(arguments: &Value, key: &str) -> Result<Option<u32>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .and_then(|number| u32::try_from(number).ok())
            .map(Some)
            .ok_or_else(|| format!("`{key}` must be a whole number from 0 up, got {value}")),
    }
}

fn optional_bool(arguments: &Value, key: &str) -> Result<Option<bool>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(other) => Err(format!("`{key}` must be a boolean, got {other}")),
    }
}

fn optional_f64(arguments: &Value, key: &str) -> Result<Option<f64>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|number| number.is_finite())
            .map(Some)
            .ok_or_else(|| format!("`{key}` must be a finite number, got {value}")),
    }
}

fn optional_scale(arguments: &Value) -> Result<f32, String> {
    optional_scale_with(arguments, 1.0)
}

fn optional_scale_with(arguments: &Value, default: f32) -> Result<f32, String> {
    match arguments.get("scale") {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value
            .as_f64()
            .filter(|scale| *scale > 0.0 && *scale <= 4.0)
            .map(|scale| scale as f32)
            .ok_or_else(|| format!("`scale` must be a number above 0 and at most 4, got {value}")),
    }
}

fn props_argument(arguments: &Value) -> Result<Option<Value>, String> {
    match arguments.get("props") {
        None | Some(Value::Null) => Ok(None),
        Some(value) if value.is_object() => Ok(Some(value.clone())),
        Some(other) => Err(format!("`props` must be a JSON object, got {other}")),
    }
}

fn create_parent(output: &Path) -> Result<(), String> {
    match output.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        Some(parent) => {
            std::fs::create_dir_all(parent).map_err(|error| format!("creating {}: {error}", parent.display()))
        }
        None => Ok(()),
    }
}

pub(crate) fn confined(cwd: &Path, raw: &str, must_exist: bool) -> Result<PathBuf, String> {
    let root = cwd.canonicalize().map_err(|error| format!("the working directory: {error}"))?;
    let joined = if Path::new(raw).is_absolute() { PathBuf::from(raw) } else { cwd.join(raw) };
    let resolved = resolve_links(&normalize(&joined))?;
    if !resolved.starts_with(&root) {
        return Err(format!("{raw} is outside the working directory {}", root.display()));
    }
    if must_exist && !resolved.exists() {
        return Err(format!("{raw} does not exist"));
    }
    Ok(resolved)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_links(path: &Path) -> Result<PathBuf, String> {
    let mut existing = path.to_path_buf();
    let mut missing = Vec::new();
    while !existing.exists() {
        match existing.file_name() {
            Some(name) => {
                missing.push(name.to_owned());
                existing.pop();
            }
            None => break,
        }
    }
    let mut resolved = existing.canonicalize().map_err(|error| format!("{}: {error}", existing.display()))?;
    for name in missing.iter().rev() {
        resolved.push(Path::new(name));
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
    }

    fn reply(value: &Value) -> Value {
        handle(value, Path::new("."), &Extensions::default()).expect("a reply")
    }

    #[test]
    fn initialize_names_the_protocol_and_the_tools_capability() {
        let response = reply(&request("initialize", json!({})));
        assert_eq!(response["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert!(response["result"]["capabilities"]["tools"].is_object());
    }

    #[test]
    fn a_line_that_is_not_utf8_is_answered_and_the_next_request_still_works() {
        let lines = [b"\xff\xfe\n".as_slice(), b"\n", request("ping", json!({})).to_string().as_bytes()].concat();
        let mut output = Vec::new();
        serve(lines.as_slice(), &mut output, Path::new("."), &Extensions::default()).expect("the server goes on");
        let replies: Vec<Value> =
            output.split(|byte| *byte == b'\n').filter_map(|line| serde_json::from_slice(line).ok()).collect();
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0]["error"]["code"], PARSE_ERROR);
        assert_eq!(replies[1]["id"], 1);
    }

    #[test]
    fn tools_list_offers_all_fifteen_tools() {
        let response = reply(&request("tools/list", json!({})));
        let names: Vec<&str> = response["result"]["tools"]
            .as_array()
            .expect("a list")
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert_eq!(
            names,
            [
                "compositions",
                "still",
                "render",
                "strip",
                "check",
                "timeline",
                "diff",
                "inspect",
                "doctor",
                "skill",
                "audio_analyze",
                "audio_at",
                "find",
                "show",
                "add",
            ]
        );
    }

    fn answer(name: &str, arguments: Value) -> Value {
        let response = reply(&request("tools/call", json!({ "name": name, "arguments": arguments })));
        assert_eq!(response["result"]["isError"], false, "{response}");
        let text = response["result"]["content"][0]["text"].as_str().expect("a text answer");
        serde_json::from_str(text).expect("JSON")
    }

    fn refusal(name: &str, arguments: Value) -> String {
        let response = reply(&request("tools/call", json!({ "name": name, "arguments": arguments })));
        assert_eq!(response["result"]["isError"], true, "{response}");
        response["result"]["content"][0]["text"].as_str().expect("a message").to_owned()
    }

    #[test]
    fn initialize_tells_an_agent_to_search_first() {
        let response = reply(&request("initialize", json!({})));
        let instructions = response["result"]["instructions"].as_str().expect("instructions");
        assert!(instructions.contains("Call find"), "{instructions}");
        assert!(instructions.contains("not supported"), "{instructions}");
    }

    #[test]
    fn find_answers_each_need_in_order() {
        let found = answer("find", json!({ "needs": ["HDRI", "candlestick chart"], "limit": 2 }));
        assert_eq!(found["type"], "find");
        assert_eq!(found["results"][0]["need"], "HDRI");
        assert_eq!(found["results"][0]["terms"][0]["term"], "HDRI");
        assert_eq!(found["results"][0]["matches"].as_array().map(Vec::len), Some(2));
        assert_eq!(found["results"][1]["unsupported"][0]["absent"], "candlestick chart");
        assert_eq!(found["results"][1]["matches"], json!([]));
    }

    #[test]
    fn find_keeps_to_the_kind_asked_for() {
        let found = answer("find", json!({ "needs": ["shiny metal"], "kind": "recipe" }));
        let matches = found["results"][0]["matches"].as_array().expect("matches");
        assert!(!matches.is_empty());
        assert!(matches.iter().all(|entry| entry["kind"] == "recipe"), "{found}");
    }

    #[test]
    fn show_describes_known_names_and_hints_at_unknown_ones() {
        let shown = answer("show", json!({ "names": ["Loupe", "Loupee"] }));
        assert_eq!(shown["type"], "show");
        assert_eq!(shown["results"][0]["found"], true);
        assert!(shown["results"][0]["props"].as_array().is_some_and(|props| !props.is_empty()));
        assert_eq!(shown["results"][1]["found"], false);
        assert!(shown["results"][1]["hint"].as_str().is_some_and(|hint| hint.contains("Loupe")), "{shown}");
    }

    #[test]
    fn find_and_show_refuse_arguments_they_cannot_answer() {
        assert!(refusal("find", json!({})).contains("needs"));
        assert!(refusal("find", json!({ "needs": [] })).contains("needs"));
        assert!(refusal("find", json!({ "needs": "shiny" })).contains("needs"));
        assert!(refusal("find", json!({ "needs": ["shiny"], "kind": "nope" })).contains("kind"));
        assert!(refusal("find", json!({ "needs": ["shiny"], "limit": 0 })).contains("limit"));
        assert!(refusal("show", json!({ "names": [1] })).contains("names"));
    }

    #[test]
    fn render_puts_the_listed_subtitle_tracks_into_the_video() {
        if !nsh_media::ffmpeg_installed() {
            return;
        }
        let dir = tempfile::tempdir().expect("a temp dir");
        let scene = include_str!("../tests/fixtures/output/sound.tsx").replace("<Audio src=\"tone.wav\" />", "");
        std::fs::write(dir.path().join("silent.tsx"), scene).expect("the composition");
        std::fs::write(dir.path().join("en.srt"), "1\n00:00:00,000 --> 00:00:00,500\nHello\n").expect("the SRT");
        let arguments = json!({ "entry": "silent.tsx", "output": "a.mp4", "subtitles": ["eng=en.srt"] });
        render_tool(&arguments, dir.path(), &Extensions::default()).expect("renders");
        let listed = std::process::Command::new(nsh_media::ffprobe_binary())
            .args(["-v", "error", "-select_streams", "s", "-show_entries", "stream=codec_name:stream_tags=language"])
            .args(["-of", "csv=p=0"])
            .arg(dir.path().join("a.mp4"))
            .output()
            .expect("ffprobe runs");
        assert_eq!(String::from_utf8_lossy(&listed.stdout).trim(), "mov_text,eng");
        let outside = json!({ "entry": "silent.tsx", "output": "b.mp4", "subtitles": ["eng=/etc/en.srt"] });
        assert!(render_tool(&outside, dir.path(), &Extensions::default()).is_err());
    }

    #[test]
    fn add_tool_copies_items_and_keeps_to_the_working_directory() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        let (err, listed) = call_in(&root, "add", json!({ "list": true }));
        assert!(!err, "{listed}");
        assert!(listed["items"].as_array().is_some_and(|items| items.iter().any(|item| item["name"] == "divider")));

        let (err, report) = call_in(&root, "add", json!({ "names": ["divider"], "dryRun": true }));
        assert!(!err, "{report}");
        assert!(!root.join("components").exists());

        let (err, report) = call_in(&root, "add", json!({ "names": ["divider"] }));
        assert!(!err, "{report}");
        assert_eq!(report["files"][0]["path"], "components/divider.tsx");
        assert!(root.join("supermotion.lock.json").is_file());
        assert!(report.get("warning").is_none(), "{report}");

        std::fs::write(root.join("components/divider.tsx"), "mine\n").expect("edit");
        let (err, message) = call_in(&root, "add", json!({ "names": ["divider"] }));
        assert!(err && message.to_string().contains("has your changes"), "{message}");
        let (err, report) = call_in(&root, "add", json!({ "names": ["divider"], "diff": true }));
        assert!(!err && report["files"][0]["diff"].as_str().is_some_and(|diff| diff.contains("-mine")), "{report}");

        for (arguments, expected) in [
            (json!({ "names": ["divider"], "dir": "../out" }), "not inside the project"),
            (json!({ "names": ["../elsewhere"] }), "outside the working directory"),
            (json!({ "names": ["https://example.com/a.json"] }), "command line"),
            (json!({ "names": ["divider"], "diff": true, "force": true }), "not both"),
            (json!({}), "names"),
        ] {
            let (err, message) = call_in(&root, "add", arguments.clone());
            assert!(err && message.to_string().contains(expected), "{arguments}: {message}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn add_tool_does_not_follow_an_item_file_out_of_the_working_directory() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let outside = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        std::fs::create_dir(root.join("item")).expect("item");
        std::fs::write(outside.path().join("item.json"), "{}").expect("manifest");
        std::os::unix::fs::symlink(outside.path().join("item.json"), root.join("item/item.json")).expect("link");
        std::fs::create_dir(outside.path().join("deep")).expect("deep");
        std::os::unix::fs::symlink(outside.path().join("deep"), root.join("deep")).expect("link");
        for name in ["./item", "item/item.json", "deep/../item.json"] {
            let (err, message) = call_in(&root, "add", json!({ "names": [name] }));
            assert!(err && message.to_string().contains("outside the working directory"), "{name}: {message}");
        }
    }

    #[test]
    fn add_tool_warns_that_an_item_from_a_folder_is_not_official() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        std::fs::create_dir(root.join("item")).expect("item");
        let manifest = json!({
            "name": "card", "type": "registry:component", "description": "A card.",
            "files": [{ "path": "card.tsx", "type": "registry:component",
                "content": "import { View } from \"nsh\";\nexport const Card = () => <View />;\n" }],
            "meta": { "version": "1.0.0", "license": "MIT", "maintainer": "someone", "released": "2026-12-24",
                "engine": "0.1.0", "plain": ["a box"], "technical": ["card"] }
        });
        std::fs::write(root.join("item/item.json"), manifest.to_string()).expect("manifest");
        let (err, report) = call_in(&root, "add", json!({ "names": ["./item"] }));
        assert!(!err, "{report}");
        assert_eq!(report["unofficial"], json!(["components/card.tsx"]));
        assert!(report["warning"].as_str().is_some_and(|text| text.contains("runs when you render")), "{report}");
    }

    #[test]
    fn a_request_that_is_not_an_object_is_an_invalid_request() {
        let response = handle(&json!(5), Path::new("."), &Extensions::default()).expect("a reply");
        assert_eq!(response["error"]["code"], INVALID_REQUEST);
        assert!(response["id"].is_null());
    }

    #[test]
    fn an_argument_the_tool_does_not_take_is_refused() {
        let response = reply(&request(
            "tools/call",
            json!({ "name": "render", "arguments": { "entry": "a.tsx", "output": "a.mp4", "prop": {} } }),
        ));
        assert_eq!(response["error"]["code"], INVALID_PARAMS);
        assert!(response["error"]["message"].as_str().is_some_and(|message| message.contains("\"prop\"")));
    }

    #[test]
    fn notifications_get_no_reply_and_unknown_methods_get_an_error() {
        let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(handle(&notification, Path::new("."), &Extensions::default()).is_none());
        let response = reply(&request("nope/nope", json!({})));
        assert_eq!(response["error"]["code"], METHOD_NOT_FOUND);
    }

    #[test]
    fn the_skill_tool_returns_the_guide_or_a_named_page() {
        let guide = skill_tool(&json!({})).expect("the guide");
        assert!(guide.contains("supermotion"));
        let page = skill_tool(&json!({ "area": "data" })).expect("the data page");
        assert!(page.contains("Data and automation") || page.contains("batch"));
        assert!(skill_tool(&json!({ "area": "unknown-page" })).is_err());
    }

    #[test]
    fn paths_stay_inside_the_working_directory() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        std::fs::create_dir_all(root.join("out")).expect("out");
        std::fs::write(root.join("video.tsx"), "").expect("entry");
        assert_eq!(confined(&root, "video.tsx", true).expect("inside"), root.join("video.tsx"));
        assert_eq!(confined(&root, "out/new.png", false).expect("inside"), root.join("out/new.png"));
        assert!(confined(&root, "../escape.png", false).is_err());
        assert!(confined(&root, "out/../../escape.png", false).is_err());
        assert!(confined(&root, "/definitely/outside.png", false).is_err());
        assert!(confined(&root, "missing.tsx", true).is_err());
    }

    #[test]
    fn a_tool_error_is_a_result_with_is_error_set() {
        let response = reply(&request("tools/call", json!({ "name": "skill", "arguments": { "area": "nope" } })));
        assert_eq!(response["result"]["isError"], true);
    }

    #[test]
    fn unknown_tool_and_unexpected_tool_arguments_are_refused() {
        let missing = reply(&request("tools/call", json!({ "name": "nope", "arguments": {} })));
        assert_eq!(missing["error"]["code"], INVALID_PARAMS);
        assert!(missing["error"]["message"].as_str().is_some_and(|m| m.contains("doctor")));

        let bad_doctor = reply(&request("tools/call", json!({ "name": "doctor", "arguments": { "extra": true } })));
        assert_eq!(bad_doctor["error"]["code"], INVALID_PARAMS);

        let bad_strip = reply(&request(
            "tools/call",
            json!({ "name": "strip", "arguments": { "entry": "a.tsx", "output": "s.png", "unknown": 1 } }),
        ));
        assert_eq!(bad_strip["error"]["code"], INVALID_PARAMS);
    }

    fn call_in(cwd: &Path, name: &str, arguments: Value) -> (bool, Value) {
        let req = request("tools/call", json!({ "name": name, "arguments": arguments }));
        let resp = handle(&req, cwd, &Extensions::default()).expect("a reply");
        assert!(resp.get("error").is_none(), "unexpected JSON-RPC error: {resp}");
        let is_error = resp["result"]["isError"].as_bool().expect("isError");
        let text = resp["result"]["content"][0]["text"].as_str().expect("text");
        let body = if is_error { Value::String(text.to_owned()) } else { serde_json::from_str(text).expect("json") };
        (is_error, body)
    }

    #[test]
    fn audio_tools_measure_a_file_and_list_the_clips_at_a_time() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let made = std::process::Command::new(nsh_media::ffmpeg_binary())
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=2", "-ac", "2"])
            .arg(dir.path().join("tone.wav"))
            .status()
            .is_ok_and(|status| status.success());
        if !made {
            return;
        }
        let (is_error, report) =
            call_in(dir.path(), "audio_analyze", json!({ "entry": "tone.wav", "waveform": "w.png" }));
        assert!(!is_error, "{report}");
        assert!(report["integratedLufs"].as_f64().is_some(), "{report}");
        assert!(dir.path().join("w.png").is_file());
        std::fs::write(
            dir.path().join("video.tsx"),
            "import { mount } from \"nsh\";\nimport { Audio, Composition } from \"supermotion\";\n\nfunction Scene() {\n  return <Audio src=\"tone.wav\" from={15} />;\n}\n\nmount(() => <Composition id=\"main\" width={320} height={180} fps={30} durationInFrames={60} component={Scene} />);\n",
        )
        .unwrap();
        let (is_error, report) = call_in(dir.path(), "audio_at", json!({ "entry": "video.tsx", "times": "0.25s,30" }));
        assert!(!is_error, "{report}");
        assert_eq!(report["times"][0]["clips"].as_array().expect("clips").len(), 0, "{report}");
        assert_eq!(report["times"][1]["clips"][0]["fileSeconds"], 0.5, "{report}");
        let (is_error, _) = call_in(dir.path(), "audio_at", json!({ "entry": "video.tsx", "times": "soon" }));
        assert!(is_error);
        std::fs::write(
            dir.path().join("scenes.tsx"),
            "import { mount } from \"nsh\";\nimport { Audio, Composition, Sequence } from \"supermotion\";\n\nfunction Scene() {\n  return <Sequence name=\"Intro\" from={0} durationInFrames={30}><Audio src=\"tone.wav\" /></Sequence>;\n}\n\nmount(() => <Composition id=\"main\" width={320} height={180} fps={30} durationInFrames={60} component={Scene} />);\n",
        )
        .unwrap();
        let (is_error, report) =
            call_in(dir.path(), "audio_at", json!({ "entry": "scenes.tsx", "times": "Intro@50%,75%,end" }));
        assert!(!is_error, "{report}");
        let frames: Vec<&Value> =
            report["times"].as_array().expect("times").iter().map(|time| &time["frame"]).collect();
        assert_eq!(frames, [15, 44, 59], "{report}");
        assert_eq!(report["times"][0]["clips"][0]["fileSeconds"], 0.5, "{report}");
        assert_eq!(report["times"][1]["clips"].as_array().expect("clips").len(), 0, "{report}");
    }

    #[test]
    fn a_refused_audio_analyze_call_leaves_no_waveform_directory() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (is_error, _) =
            call_in(dir.path(), "audio_analyze", json!({ "entry": "missing.wav", "waveform": "out/w.png" }));
        assert!(is_error);
        let (is_error, _) = call_in(
            dir.path(),
            "audio_analyze",
            json!({ "entry": "video.tsx", "frames": "nonsense", "waveform": "out/w.png" }),
        );
        assert!(is_error);
        assert!(!dir.path().join("out").exists());
    }

    fn write_moving_scene(dir: &Path, text_x: &str) -> PathBuf {
        let entry = dir.join("video.tsx");
        std::fs::write(
            &entry,
            format!(
                r##"import {{ mount, Text, View }} from "nsh";
import {{ AbsoluteFill, Composition, Sequence, useCurrentFrame }} from "supermotion";

function Scene() {{
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{{{ backgroundColor: "#101820" }}}}>
      <Sequence from={{0}} durationInFrames={{6}} name="Intro">
        <View style={{{{ position: "absolute", left: frame() * 20, top: 20, width: 40, height: 40, backgroundColor: "#38bdf8" }}}} />
        <Text style={{{{ position: "absolute", left: {text_x}, top: 80, fontSize: 32, color: "#ffffff" }}}}>Hello Motion</Text>
      </Sequence>
    </AbsoluteFill>
  );
}}

mount(() => <Composition id="main" width={{320}} height={{180}} fps={{30}} durationInFrames={{6}} component={{Scene}} />);
"##
            ),
        )
        .expect("entry");
        entry
    }

    #[test]
    fn doctor_tool_returns_structured_environment_status() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (is_error, body) = call_in(dir.path(), "doctor", json!({}));
        assert!(!is_error);
        assert_eq!(body["command"], "doctor");
        assert!(body["ok"].is_boolean());
        let checks = body["checks"].as_array().expect("checks");
        let names: Vec<&str> = checks.iter().filter_map(|item| item["name"].as_str()).collect();
        assert!(names.contains(&"ffmpeg") && names.contains(&"painters"));
    }

    #[test]
    fn strip_tool_generates_plain_and_onion_sheets_and_validates_inputs() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        write_moving_scene(&root, "16");

        let (err, plain) = call_in(
            &root,
            "strip",
            json!({
                "entry": "video.tsx",
                "output": "out/plain.png",
                "count": 4,
                "cols": 2,
                "scale": 1.0,
                "onion": false,
            }),
        );
        assert!(!err, "{plain}");
        assert_eq!(plain["command"], "strip");
        assert_eq!(plain["onion"], false);
        assert_eq!(plain["frames"], json!([0, 2, 3, 5]));

        let (err, onion) = call_in(
            &root,
            "strip",
            json!({
                "entry": "video.tsx",
                "output": "out/onion.png",
                "count": 4,
                "cols": 2,
                "scale": 1.0,
                "onion": true,
            }),
        );
        assert!(!err, "{onion}");
        assert_eq!(onion["onion"], true);
        assert_eq!((&onion["width"], &onion["height"]), (&plain["width"], &plain["height"]));
        assert_ne!(
            std::fs::read(root.join("out/plain.png")).expect("plain"),
            std::fs::read(root.join("out/onion.png")).expect("onion")
        );

        let (conflict, msg) =
            call_in(&root, "strip", json!({ "entry": "video.tsx", "output": "out/bad.png", "count": 4, "every": 0.5 }));
        assert!(conflict);
        assert!(msg.as_str().is_some_and(|text| text.contains("not both")));

        let (escape, _) = call_in(&root, "strip", json!({ "entry": "video.tsx", "output": "../escape.png" }));
        assert!(escape);
    }

    #[test]
    fn check_tool_validates_and_reports_findings() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        write_moving_scene(&root, "16");
        let (err, clean) = call_in(&root, "check", json!({ "entry": "video.tsx", "scale": 1.0 }));
        assert!(!err, "{clean}");
        assert_eq!(clean["command"], "check");
        assert_eq!(clean["composition"], "main");
        assert_eq!(clean["errors"], 0);

        write_moving_scene(&root, "290");
        let (err, clipped) = call_in(&root, "check", json!({ "entry": "video.tsx", "scale": 1.0 }));
        assert!(!err, "{clipped}");
        assert_eq!(clipped["errors"], 1);
        assert_eq!(clipped["findings"][0]["code"], "MOTION_E001");

        std::fs::write(root.join("broken.tsx"), "mount(() => <Composition id=\"x\"").expect("broken");
        let (err, _) = call_in(&root, "check", json!({ "entry": "broken.tsx" }));
        assert!(err);
    }

    #[test]
    fn diff_tool_compares_stills_and_writes_diff_image() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        write_moving_scene(&root, "16");
        let (err, _) = call_in(&root, "still", json!({ "entry": "video.tsx", "output": "a.png", "frame": 0 }));
        assert!(!err);
        let (err, _) = call_in(&root, "still", json!({ "entry": "video.tsx", "output": "b.png", "frame": 4 }));
        assert!(!err);

        let (err, same) = call_in(&root, "diff", json!({ "a": "a.png", "b": "a.png" }));
        assert!(!err, "{same}");
        assert_eq!(same["passed"], true);
        assert_eq!(same["compared"], 1);
        assert!(same["image"].is_null());

        let (err, changed) =
            call_in(&root, "diff", json!({ "a": "a.png", "b": "b.png", "output": "out/diff.png", "threshold": 0.999 }));
        assert!(!err, "{changed}");
        assert_eq!(changed["passed"], false);
        assert_eq!(changed["worst"]["frame"], 0);
        assert!(root.join("out/diff.png").is_file());

        let (bad_ext, _) = call_in(&root, "diff", json!({ "a": "a.png", "b": "b.png", "output": "out/diff.jpg" }));
        assert!(bad_ext);
    }

    #[test]
    fn inspect_tool_returns_scene_tree_tracks_and_texts() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        write_moving_scene(&root, "frame() * 10");

        let (err, f0) = call_in(&root, "inspect", json!({ "entry": "video.tsx", "frame": 0 }));
        assert!(!err, "{f0}");
        let (err, f4) = call_in(&root, "inspect", json!({ "entry": "video.tsx", "frame": 4 }));
        assert!(!err, "{f4}");

        assert_eq!(f0["command"], "inspect");
        assert_eq!(f0["composition"], "main");
        assert_eq!(f0["tracks"][0]["name"], "Intro");
        assert_ne!(f0["displayListHash"], f4["displayListHash"]);
        assert_eq!(f0["texts"][0]["text"], "Hello Motion");
        let x0 = f0["texts"][0]["bounds"]["left"].as_f64().expect("x0");
        let x4 = f4["texts"][0]["bounds"]["left"].as_f64().expect("x4");
        assert!((x4 - x0 - 40.0).abs() < 0.1, "x0={x0}, x4={x4}");
        assert_eq!(f0["tree"]["kind"], "root");
        assert!(!f0["tree"]["children"].as_array().expect("children").is_empty());

        let (oob, _) = call_in(&root, "inspect", json!({ "entry": "video.tsx", "frame": 99 }));
        assert!(oob);
    }

    #[test]
    fn inspect_tool_takes_a_scene_offset_and_lists_element_boxes() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        write_moving_scene(&root, "20");
        let (err, report) =
            call_in(&root, "inspect", json!({ "entry": "video.tsx", "frame": "Intro@end", "elements": true }));
        assert!(!err, "{report}");
        assert_eq!(report["frame"], 5);
        let elements = report["elements"].as_array().expect("elements");
        assert_eq!(elements.len(), 1, "{report}");
        assert_eq!(elements[0]["label"], "Hello Motion");
        assert_eq!(elements[0]["bounds"]["left"], 20.0);
    }

    #[test]
    fn still_tool_checks_ids_before_rendering_and_zooms_when_scale_is_null() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        write_moving_scene(&root, "20");
        let (err, _) = call_in(&root, "still", json!({ "entry": "video.tsx", "output": "a.jpg", "ids": true }));
        assert!(err);
        assert!(!root.join("a.jpg").exists(), "nothing is rendered before the arguments are checked");
        let (err, report) = call_in(
            &root,
            "still",
            json!({ "entry": "video.tsx", "output": "z.png", "crop": "0,0,40,20", "scale": null }),
        );
        assert!(!err, "{report}");
        let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(root.join("z.png")).expect("png")));
        let (width, _) = decoder.read_info().expect("info").info().size();
        assert_eq!(width, 320, "{report}");
    }

    #[test]
    fn render_tool_advises_a_scale_that_gives_even_sides() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        std::fs::write(
            root.join("video.tsx"),
            r#"import { mount } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";
mount(() => <Composition id="v" component={AbsoluteFill} width={1000} height={562} fps={30} durationInFrames={2} />);
"#,
        )
        .expect("the entry");
        let render =
            |scale: f64| call_in(&root, "render", json!({ "entry": "video.tsx", "output": "out.mp4", "scale": scale }));
        let (err, text) = render(0.5);
        assert!(err, "{text}");
        let text = text.as_str().expect("an error message");
        let (_, rest) = text.split_once("; a scale of ").unwrap_or_else(|| panic!("no scale advised: {text}"));
        let (err, report) = render(rest.split(' ').next().unwrap().parse().expect("a number"));
        assert!(!err, "{report}");
    }

    #[test]
    fn every_tool_that_reads_an_entry_takes_a_studio_document_inside_the_folder() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        write_moving_scene(&root, "20");
        let sidecar = json!({ "format": 2, "compositions": { "main": { "layers": [
            { "id": "plate", "kind": "shape", "name": "Plate", "shape": "rect", "width": 320, "height": 180, "fill": "#ff0000" },
            { "id": "words", "kind": "text", "name": "Words", "text": "Over it", "x": 20, "y": 20, "width": 200, "height": 60 },
        ] } } });
        std::fs::write(root.join("video.studio.json"), sidecar.to_string()).expect("sidecar");
        let with = |name: &str, extra: Value| {
            let mut arguments = json!({ "entry": "video.tsx", "studio": "video.studio.json" });
            arguments.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            call_in(&root, name, arguments)
        };
        let (_, plain) = call_in(&root, "inspect", json!({ "entry": "video.tsx", "frame": 2 }));
        let (err, report) = with("inspect", json!({ "frame": 2 }));
        assert!(!err && report["texts"][1]["text"] == "Over it", "{report}");
        assert_ne!(report["displayListHash"], plain["displayListHash"]);
        let (err, report) = with("still", json!({ "frame": 2, "output": "a.png", "ids": true }));
        assert!(!err && report["ids"].as_array().is_some_and(|ids| ids.len() == 2), "{report}");
        let image = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(root.join("a.png")).expect("png")));
        let mut reader = image.read_info().expect("info");
        let mut pixels = vec![0; reader.output_buffer_size().expect("size")];
        reader.next_frame(&mut pixels).expect("pixels");
        assert_eq!(pixels[(170 * 320 + 300) * 4..][..3], [255, 0, 0], "the still shows the plate");
        for (name, extra) in [
            ("strip", json!({ "output": "s.png", "count": 2 })),
            ("check", json!({})),
            ("timeline", json!({})),
            ("audio_at", json!({ "times": "1" })),
        ] {
            let (_, report) = with(name, extra.clone());
            assert!(!report.to_string().contains("no argument named"), "{name}: {report}");
            let mut outside = extra;
            outside["studio"] = json!("../video.studio.json");
            let (err, report) = with(name, outside);
            assert!(err, "{name} reads a document outside the folder: {report}");
        }
    }

    #[test]
    fn inspect_refuses_a_scale_that_is_not_positive() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        let entry = write_moving_scene(&root, "20");
        let mut source = ReviewSource::new(&entry);
        source.scale = 0.0;
        let error =
            inspect_composition(&source, &TimePoint::At(timespec::Offset::Frame(0)), false).expect_err("scale 0");
        assert!(error.to_string().contains("scale"), "{error}");
    }

    #[test]
    fn timeline_tool_lists_scenes_with_frame_and_second_ranges() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        write_moving_scene(&root, "20");
        let (err, report) = call_in(&root, "timeline", json!({ "entry": "video.tsx" }));
        assert!(!err, "{report}");
        assert_eq!(report["command"], "timeline");
        assert_eq!(report["durationInFrames"], 6);
        assert_eq!(
            report["scenes"],
            json!([{ "index": 1, "name": "Intro", "start": 0, "end": 5, "startSeconds": 0.0, "endSeconds": 0.2, "depth": 1 }])
        );
        assert_eq!(report["audio"], json!([]));
    }

    #[test]
    fn still_tool_reuses_session_and_invalidates_on_source_change() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        let entry = write_moving_scene(&root, "20");
        let extensions = Extensions::default();
        let mut state = McpState::default();

        let call_still = |state: &mut McpState, args: Value| -> Value {
            let req = request("tools/call", json!({ "name": "still", "arguments": args }));
            let resp = handle_with(&req, &root, &extensions, state).expect("reply");
            assert_eq!(resp["result"]["isError"], false, "{resp}");
            let text = resp["result"]["content"][0]["text"].as_str().expect("text");
            serde_json::from_str(text).expect("json")
        };

        let first = call_still(&mut state, json!({ "entry": "video.tsx", "output": "f0.png", "frame": 0 }));
        assert_eq!(first["frame"], 0);
        let first_bundle = Arc::clone(state.still_cache.as_ref().expect("cached").session.bundle());

        let second = call_still(&mut state, json!({ "entry": "video.tsx", "output": "f3.png", "frame": 3 }));
        assert_eq!(second["frame"], 3);
        let second_bundle = Arc::clone(state.still_cache.as_ref().expect("cached").session.bundle());
        assert!(Arc::ptr_eq(&first_bundle, &second_bundle), "consecutive still calls reuse the cached session");

        let ref_path = root.join("ref3.png");
        let mut ref_job = crate::StillJob::new(&entry, &ref_path);
        ref_job.frame = 3;
        crate::render_still(&ref_job).expect("render_still");
        assert_eq!(
            std::fs::read(root.join("f3.png")).expect("f3"),
            std::fs::read(&ref_path).expect("ref3"),
            "cached MCP still matches fresh render_still byte-for-byte"
        );

        let before = std::fs::read(root.join("f3.png")).expect("before");
        let updated = std::fs::read_to_string(&entry).expect("source").replace("#101820", "#b91c1c");
        std::fs::write(&entry, updated).expect("update source");
        let third = call_still(&mut state, json!({ "entry": "video.tsx", "output": "f3-updated.png", "frame": 3 }));
        assert_eq!(third["frame"], 3);
        let third_bundle = Arc::clone(state.still_cache.as_ref().expect("cached").session.bundle());
        assert!(!Arc::ptr_eq(&second_bundle, &third_bundle), "source edit invalidates cached session");
        assert_ne!(
            std::fs::read(root.join("f3-updated.png")).expect("after"),
            before,
            "updated source renders new pixels"
        );
    }

    #[test]
    fn still_tool_blocks_path_tracing_on_cpu_until_allow_slow_cpu_is_true() {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().canonicalize().expect("canonical");
        std::fs::write(
            root.join("traced.tsx"),
            r##"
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

mount(() => <Composition id="traced" width={64} height={48} fps={30} durationInFrames={1} component={Scene} />);
"##,
        )
        .expect("writes traced.tsx");

        let extensions = Extensions::default();
        let mut state = McpState::default();
        let blocked_req = request(
            "tools/call",
            json!({
                "name": "still",
                "arguments": { "entry": "traced.tsx", "output": "blocked.png", "frame": 0, "renderer": "cpu" }
            }),
        );
        let blocked = handle_with(&blocked_req, &root, &extensions, &mut state).expect("reply");
        assert_eq!(blocked["result"]["isError"], true, "{blocked}");
        let msg = blocked["result"]["content"][0]["text"].as_str().expect("error text");
        assert!(msg.contains("ERR_MOTION_SLOW_CPU"), "{msg}");
        assert!(msg.contains("path tracing"), "{msg}");
        assert!(msg.contains("allow_slow_cpu: true"), "{msg}");
        assert!(!root.join("blocked.png").exists());

        let allowed_req = request(
            "tools/call",
            json!({
                "name": "still",
                "arguments": {
                    "entry": "traced.tsx",
                    "output": "allowed.png",
                    "frame": 0,
                    "renderer": "cpu",
                    "allow_slow_cpu": true
                }
            }),
        );
        let allowed = handle_with(&allowed_req, &root, &extensions, &mut state).expect("reply");
        assert_eq!(allowed["result"]["isError"], false, "{allowed}");
        assert!(root.join("allowed.png").is_file());
    }
}
