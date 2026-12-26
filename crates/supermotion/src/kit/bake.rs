use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use supermotion_3d::bake::{Bake, Track, TrackKind};

const MAX_NUMBERS: u64 = 1_000_000;

pub(super) fn run(name: &str, args: &Value, _: &super::Kit) -> Option<Result<Value, String>> {
    (name == "bake-track").then(|| {
        let text = |field: &str| args[field].as_str().ok_or_else(|| format!("useTrack needs a `{field}`"));
        let bake = crate::bake::shared().by_key(text("key")?, crate::remote::current().cache())?;
        let name = text("track")?;
        let track = bake.track(name).ok_or_else(|| format!("the bake has no track \"{name}\""))?;
        numbers(&bake, track)
    })
}

fn numbers(bake: &Bake, track: &Track) -> Result<Value, String> {
    let name = &track.name;
    let pose = track.kind == TrackKind::Pose;
    if !matches!(track.kind, TrackKind::Pose | TrackKind::Points | TrackKind::Scalar) {
        let held = track.kind.name();
        return Err(format!("track \"{name}\" holds {held} data; useTrack reads poses, points and numbers"));
    }
    let count = u64::from(bake.frames()) * u64::from(track.items) * u64::from(track.channels);
    if count > MAX_NUMBERS {
        return Err(format!(
            "track \"{name}\" holds {count} numbers; useTrack reads at most {MAX_NUMBERS}: lower the count or the duration"
        ));
    }
    let mut bytes = Vec::with_capacity(count as usize * size_of::<f32>());
    let mut row = vec![0.0; track.channels as usize];
    for frame in 0..bake.frames() {
        for item in 0..track.items {
            bake.row(track, item, frame, &mut row);
            for value in &row {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    Ok(json!({
        "frames": bake.frames(),
        "items": track.items,
        "channels": track.channels,
        "pose": pose,
        "start": track.start,
        "values": STANDARD.encode(&bytes),
    }))
}
