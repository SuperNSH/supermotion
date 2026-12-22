use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU32, Ordering},
    },
    thread,
};

use nsh_media::{Decoders, ScaledPictures, ToneMapping, VideoShape, VideoSource, View, read_ffmpeg};
use nsh_render::Painter;
use nsh_scene::display::Pixels;

use super::{
    media::{Clip, Image, Strip, Tile, paint},
    protocol::{HostError, Ticket, UNSUPPORTED},
};
use crate::stage::lock;

const SEEKERS: usize = 6;
const POSTER_SECONDS: f64 = 3.0;
const CONTINUOUS_STEP_SECONDS: f64 = 0.5;
const KEYFRAME_STEP_SECONDS: f64 = 8.0;
const END_MARGIN_SECONDS: f64 = 0.05;

type Sought = Result<Option<Vec<u8>>, HostError>;

pub(super) struct Reel<'a> {
    ticket: &'a Ticket,
    path: &'a Path,
    seconds: Option<f64>,
    video: &'a VideoShape,
    tile: Tile,
    scaled: ScaledPictures,
    decoded: Option<VideoSource>,
}

struct Player {
    source: VideoSource,
    decoders: Decoders,
    painter: Painter,
}

impl<'a> Reel<'a> {
    pub(super) fn new(
        ticket: &'a Ticket,
        path: &'a Path,
        clip: &Clip,
        video: &'a VideoShape,
        tile: Tile,
    ) -> Result<Self, HostError> {
        let scaled = video.scaled(tile.width, tile.height);
        let decoded = clip.decoded(ticket, path)?;
        Ok(Self { ticket, path, seconds: clip.shape.seconds, video, tile, scaled, decoded })
    }

    pub(super) fn poster(&self) -> Result<Vec<u8>, HostError> {
        let at = self.seconds.map_or(0.0, |seconds| (seconds * 0.1).min(POSTER_SECONDS));
        match self.seek(&mut self.player(), at, false)? {
            Some(picture) => Ok(picture),
            None => self.first(),
        }
    }

    pub(super) fn strip(&self, strip: &Strip) -> Result<Vec<Vec<u8>>, HostError> {
        let step = (strip.to - strip.from) / f64::from(strip.count);
        let last = self.seconds.map_or(f64::MAX, |seconds| (seconds - END_MARGIN_SECONDS).max(0.0));
        let times: Vec<f64> =
            (0..strip.count).map(|index| (strip.from + (f64::from(index) + 0.5) * step).clamp(0.0, last)).collect();
        let tiles = if step > CONTINUOUS_STEP_SECONDS || strip.count == 1 {
            self.sought(&times, SEEKERS, step >= KEYFRAME_STEP_SECONDS)?
        } else if self.decoded.is_some() {
            self.sought(&times, 1, false)?
        } else {
            self.run(times[0], step, strip.count)?
        };
        let mut shown = match tiles.iter().flatten().next() {
            Some(first) => first.clone(),
            None => self.first()?,
        };
        let held = tiles.into_iter().map(|tile| {
            if let Some(tile) = tile {
                shown = tile;
            }
            shown.clone()
        });
        Ok(held.collect())
    }

    fn player(&self) -> Option<Player> {
        self.decoded.as_ref().map(|source| Player {
            source: source.clone(),
            decoders: Decoders::new(self.ticket.children.clone(), 1),
            painter: Painter::new(),
        })
    }

    fn first(&self) -> Result<Vec<u8>, HostError> {
        self.seek(&mut self.player(), 0.0, false)?.ok_or_else(|| {
            HostError::new(UNSUPPORTED, format!("{} has no picture that can be read", self.path.display()))
        })
    }

    fn seek(&self, player: &mut Option<Player>, at: f64, keyframes: bool) -> Sought {
        if let Some(player) = player {
            return self.decode(player, at, keyframes).map(Some);
        }
        let mut input: Vec<String> = vec!["-threads".into(), "2".into()];
        if keyframes {
            input.extend(["-skip_frame", "nokey", "-noaccurate_seek"].map(Into::into));
        }
        input.extend(["-ss".into(), format!("{at:.6}")]);
        Ok(self.read(&input, self.scaled.filter(), 1)?.pop())
    }

    fn decode(&self, player: &mut Player, at: f64, keyframes: bool) -> Result<Vec<u8>, HostError> {
        let source = &player.source;
        let shown = source.frame_index(at);
        let keys = &source.info().keys;
        let index = match keys.partition_point(|key| *key <= shown).checked_sub(1) {
            Some(last) if keyframes => keys[last],
            _ => shown,
        };
        let level = source.level_for(self.tile.width as f32 / self.video.width as f32);
        let picture = player.decoders.picture(source, index, View { level, tone: ToneMapping::Auto });
        self.ticket.ensure_running()?;
        let picture = picture?;
        let natural = (picture.width(), picture.height());
        let pixels = Pixels {
            width: natural.0,
            height: natural.1,
            rgba: Arc::clone(picture.rgba()).into(),
            premultiplied: false,
        };
        let key = format!("{}#{index}", self.path.display()).into();
        paint(&mut player.painter, Image { key, data: None, pixels: Some(Arc::new(pixels)), natural }, &self.tile)
    }

    fn read(&self, input: &[String], filter: &str, count: usize) -> Result<Vec<Vec<u8>>, HostError> {
        let mut args: Vec<std::ffi::OsString> = Vec::new();
        args.extend(self.video.decoder_arguments().iter().map(Into::into));
        args.extend(input.iter().map(Into::into));
        args.extend(["-i".into(), self.path.as_os_str().to_owned()]);
        args.extend(["-map".into(), format!("0:{}", self.video.stream).into()]);
        args.extend(["-frames:v".into(), count.to_string().into(), "-vf".into(), filter.into()]);
        args.extend(["-f", "rawvideo", "-pix_fmt", self.scaled.pixel_format(), "-"].map(Into::into));
        let limit = self.scaled.frame_len() * count;
        let mut raw = Vec::new();
        let read = read_ffmpeg(args, &self.ticket.children, |bytes| {
            raw.extend_from_slice(&bytes[..bytes.len().min(limit.saturating_sub(raw.len()))]);
            true
        });
        self.ticket.ensure_running()?;
        read?;
        Ok(raw.chunks_exact(self.scaled.frame_len()).map(|picture| self.scaled.rgba(picture)).collect())
    }

    fn run(&self, from: f64, step: f64, count: u32) -> Result<Vec<Option<Vec<u8>>>, HostError> {
        let input = ["-ss".into(), format!("{from:.6}")];
        let filter = format!("fps=fps={:.6}:start_time=0:round=up,{}", 1.0 / step, self.scaled.filter());
        let mut tiles: Vec<_> = self.read(&input, &filter, count as usize)?.into_iter().map(Some).collect();
        tiles.resize(count as usize, None);
        Ok(tiles)
    }

    fn sought(&self, times: &[f64], seekers: usize, keyframes: bool) -> Result<Vec<Option<Vec<u8>>>, HostError> {
        let next = AtomicU32::new(0);
        let done = AtomicU32::new(0);
        let found: Mutex<BTreeMap<u32, Sought>> = Mutex::default();
        thread::scope(|scope| {
            for _ in 0..seekers.min(times.len()) {
                scope.spawn(|| {
                    let mut player = self.player();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(at) = times.get(index as usize).filter(|_| !self.ticket.is_cancelled()) else {
                            return;
                        };
                        let sought = self.seek(&mut player, *at, keyframes);
                        if sought.is_err() {
                            next.fetch_max(times.len() as u32, Ordering::Relaxed);
                        }
                        lock(&found).insert(index, sought);
                        self.ticket.progress(u64::from(done.fetch_add(1, Ordering::Relaxed) + 1), times.len() as u64);
                    }
                });
            }
        });
        self.ticket.ensure_running()?;
        found.into_inner().unwrap_or_else(PoisonError::into_inner).into_values().collect()
    }
}
