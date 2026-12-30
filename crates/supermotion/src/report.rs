use std::{io::Write, path::Path};

use nsh_media::ProbeInfo;
use serde_json::{Map, Value, json};

use crate::{
    AudioSummary, CompositionMeta, FramesSummary, RenderSummary, StillSummary,
    batch::{Outcome, Status, Summary},
    doctor::Check,
    light_mix::Mixed,
};

pub(crate) fn emit(value: &Value) {
    let _ = writeln!(std::io::stdout(), "{value}");
}

pub(crate) fn left_out(left_out: &[(String, u64)]) -> Value {
    Value::Array(left_out.iter().map(|(kind, count)| json!({ "kind": kind, "count": count })).collect())
}

pub(crate) fn lights(mixed: &Mixed, output: Option<&Path>) -> Value {
    let level = |value: f32| (f64::from(value) * 1e4).round() / 1e4;
    let targets: Vec<Value> = mixed
        .targets
        .iter()
        .map(|target| {
            json!({
                "name": target.name,
                "asked": level(target.asked),
                "before": level(target.before),
                "after": level(target.after),
                "reached": target.reached(),
            })
        })
        .collect();
    let lights: Vec<Value> = mixed
        .lights
        .iter()
        .map(|light| {
            json!({
                "type": light.kind,
                "color": light.color,
                "position": light.position,
                "before": light.before,
                "intensity": light.intensity,
            })
        })
        .collect();
    json!({
        "type": "result",
        "command": "lights",
        "composition": mixed.composition,
        "frame": mixed.frame,
        "time": mixed.seconds,
        "scenes": mixed.scenes,
        "targets": targets,
        "lights": lights,
        "notAdditive": mixed.drawn_once,
        "output": output.map(|path| path.display().to_string()),
    })
}

pub(crate) fn render(summary: &RenderSummary) -> Value {
    json!({
        "type": "result",
        "command": "render",
        "output": summary.output.display().to_string(),
        "frames": summary.frames,
        "painted": summary.painted,
        "held": summary.deduped,
        "seconds": summary.elapsed.as_secs_f64(),
        "fps": summary.fps,
        "renderer_used": summary.renderer_used,
        "gpu_adapter": summary.gpu_adapter,
        "encoder_used": summary.encoder_used,
        "vram_bytes": summary.vram_bytes,
        "size_bytes": summary.size_bytes,
        "warnings": summary.warnings,
        "leftOut": left_out(&summary.left_out),
        "audioLeftOut": summary.audio_left_out,
    })
}

pub(crate) fn audio(summary: &AudioSummary) -> Value {
    json!({
        "type": "result",
        "command": "render",
        "output": summary.output.display().to_string(),
        "frames": summary.frames,
        "audioSeconds": summary.duration_s,
        "seconds": summary.elapsed.as_secs_f64(),
    })
}

pub(crate) fn still(summary: &StillSummary) -> Value {
    json!({
        "type": "result",
        "command": "still",
        "output": summary.path.display().to_string(),
        "frame": summary.frame,
        "width": summary.width,
        "height": summary.height,
        "seconds": summary.elapsed.as_secs_f64(),
    })
}

pub(crate) fn handout(output: &Path, frames: &[u32], seconds: f64) -> Value {
    json!({
        "type": "result",
        "command": "handout",
        "output": output.display().to_string(),
        "frames": frames,
        "seconds": seconds,
    })
}

pub(crate) fn frames(summary: &FramesSummary) -> Value {
    json!({
        "type": "result",
        "command": "frames",
        "dir": summary.dir.display().to_string(),
        "frames": summary.frames,
        "seconds": summary.elapsed.as_secs_f64(),
    })
}

pub(crate) fn compositions(entry: &Path, list: &[CompositionMeta]) -> Value {
    json!({
        "type": "result",
        "command": "compositions",
        "entry": entry.display().to_string(),
        "compositions": list.iter().map(composition).collect::<Vec<Value>>(),
    })
}

pub(crate) fn composition(meta: &CompositionMeta) -> Value {
    json!({
        "id": meta.id,
        "width": meta.width,
        "height": meta.height,
        "fps": meta.fps,
        "durationInFrames": meta.duration_in_frames,
        "seconds": f64::from(meta.duration_in_frames) / meta.fps,
        "schema": meta.schema,
    })
}

pub(crate) fn inspect(video: &Path, info: &ProbeInfo) -> Value {
    json!({
        "type": "result",
        "command": "inspect",
        "video": video.display().to_string(),
        "codec": info.codec,
        "width": info.width,
        "height": info.height,
        "pixFmt": info.pix_fmt,
        "fps": info.fps.as_f64(),
        "frames": info.frames,
        "seconds": info.duration,
        "hasAudio": info.has_audio,
        "colorSpace": info.color_space,
        "colorPrimaries": info.color_primaries,
        "colorTransfer": info.color_transfer,
        "colorRange": info.color_range,
    })
}

pub(crate) fn outcome(outcome: &Outcome) -> Value {
    let mut fields = Map::new();
    fields.insert("type".into(), json!("row"));
    fields.insert("index".into(), json!(outcome.index));
    fields.insert("total".into(), json!(outcome.total));
    fields.insert("id".into(), json!(outcome.id));
    fields.insert("output".into(), json!(outcome.output.display().to_string()));
    let status = match &outcome.status {
        Status::Rendered { frames, seconds } => {
            json!({ "status": "rendered", "frames": frames, "seconds": seconds })
        }
        Status::Skipped => json!({ "status": "skipped" }),
        Status::Failed { code, message } => {
            json!({ "status": "failed", "error": { "code": code, "message": message } })
        }
    };
    if let Value::Object(extra) = status {
        fields.extend(extra);
    }
    Value::Object(fields)
}

pub(crate) fn batch(summary: &Summary) -> Value {
    json!({
        "type": "result",
        "command": "batch",
        "rows": summary.rows,
        "rendered": summary.rendered,
        "skipped": summary.skipped,
        "failed": summary.failed,
        "notRun": summary.not_run,
        "seconds": summary.elapsed.as_secs_f64(),
    })
}

pub(crate) fn schema_summary(schema: &Value) -> String {
    let Some(fields) = schema.get("fields").and_then(Value::as_object) else {
        return String::new();
    };
    fields
        .iter()
        .map(|(name, field)| {
            let kind = field.get("type").and_then(Value::as_str).unwrap_or("value");
            let required = field.get("required").and_then(Value::as_bool).unwrap_or(false);
            if required { format!("{name}: {kind}") } else { format!("{name}?: {kind}") }
        })
        .collect::<Vec<String>>()
        .join(", ")
}

pub(crate) fn check(check: &Check) -> Value {
    json!({ "type": "check", "name": check.name, "status": check.status.as_str(), "detail": check.detail })
}
