mod difference;
mod figure;
mod picture;
mod runtime;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use difference::Difference;
use picture::{Picture, levels, write_sheet};
use runtime::{Model, Spec};

type Fallible<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const USAGE: &str = "usage:
  ml-matte draw DIR
  ml-matte run RUNTIME:MODEL [--picture NAME] [--threads N] [--workers N] [--frames N] [--sheet FILE.png]
  ml-matte compare RUNTIME:MODEL RUNTIME:MODEL [--picture NAME] [--threads N]
RUNTIME is rten or tract. NAME is portrait, wide, room or a .png file.";

struct Options {
    words: Vec<String>,
    picture: String,
    threads: usize,
    workers: usize,
    frames: usize,
    sheet: Option<PathBuf>,
}

impl Options {
    fn parse(mut arguments: impl Iterator<Item = String>) -> Fallible<Self> {
        let mut options =
            Self { words: Vec::new(), picture: "portrait".to_owned(), threads: 1, workers: 1, frames: 1, sheet: None };
        while let Some(argument) = arguments.next() {
            if !argument.starts_with("--") {
                options.words.push(argument);
                continue;
            }
            let value = arguments.next().ok_or_else(|| format!("{argument} needs a value"))?;
            match argument.as_str() {
                "--picture" => options.picture = value,
                "--threads" => options.threads = value.parse()?,
                "--workers" => options.workers = value.parse()?,
                "--frames" => options.frames = value.parse()?,
                "--sheet" => options.sheet = Some(value.into()),
                _ => return Err(format!("unknown option {argument}\n{USAGE}").into()),
            }
        }
        Ok(options)
    }
}

fn main() -> Fallible<()> {
    let options = Options::parse(std::env::args().skip(1))?;
    let words: Vec<&str> = options.words.iter().map(String::as_str).collect();
    match words[..] {
        ["draw", directory] => draw(Path::new(directory)),
        ["run", spec] => run(&Spec::parse(spec)?, &options),
        ["compare", a, b] => compare(&Spec::parse(a)?, &Spec::parse(b)?, &options),
        _ => Err(USAGE.into()),
    }
}

fn draw(directory: &Path) -> Fallible<()> {
    std::fs::create_dir_all(directory)?;
    for name in ["portrait", "wide", "room"] {
        let picture = Picture::named(name, 0)?;
        let truth = picture.truth.clone().ok_or("a drawn picture has no truth")?;
        write_sheet(&directory.join(format!("{name}.png")), &picture, &truth)?;
    }
    Ok(())
}

fn run(spec: &Spec, options: &Options) -> Fallible<()> {
    let pictures: Vec<Picture> =
        (0..options.frames).map(|frame| Picture::named(&options.picture, frame)).collect::<Fallible<_>>()?;
    let first = pictures.first().ok_or("--frames must be at least 1")?;
    let started = Instant::now();
    let model = spec.load(first, options.threads)?;
    let load = started.elapsed().as_secs_f64();

    let started = Instant::now();
    let baked = bake(model.as_ref(), &pictures, options.workers, options.threads)?;
    let total = started.elapsed().as_secs_f64();
    let mut seconds: Vec<f64> = baked.iter().map(|frame| frame.seconds).collect();
    let cold = seconds[0];
    seconds.sort_by(f64::total_cmp);

    println!(
        "{} {} {} {}x{} threads={} workers={} frames={}",
        spec.runtime,
        spec.path.display(),
        first.name,
        first.width,
        first.height,
        options.threads,
        options.workers,
        options.frames
    );
    println!(
        "load={load:.3}s first={cold:.3}s median={:.3}s fastest={:.3}s frames_per_second={:.2}",
        seconds[seconds.len() / 2],
        seconds[0],
        options.frames as f64 / total
    );
    let floats = baked.iter().flat_map(|frame| &frame.matte).flat_map(|alpha| alpha.to_le_bytes());
    let bytes = baked.iter().flat_map(|frame| levels(&frame.matte));
    println!("floats={:016x} levels={:016x}", fingerprint(floats), fingerprint(bytes));
    for (frame, (picture, baked)) in pictures.iter().zip(&baked).enumerate() {
        if let Some(truth) = &picture.truth {
            let difference = Difference::between(&levels(&baked.matte), truth);
            report(&format!("frame {frame} against the drawing"), &difference);
        }
    }
    if let Some(path) = &options.sheet {
        write_sheet(path, first, &levels(&baked[0].matte))?;
    }
    Ok(())
}

fn compare(a: &Spec, b: &Spec, options: &Options) -> Fallible<()> {
    let pictures = [Picture::named(&options.picture, 0)?];
    let matte = |spec: &Spec| -> Fallible<Vec<f32>> {
        let model = spec.load(&pictures[0], options.threads)?;
        Ok(bake(model.as_ref(), &pictures, 1, options.threads)?.remove(0).matte)
    };
    let (a, b) = (matte(a)?, matte(b)?);
    let widest = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    let difference = Difference::between(&levels(&a), &levels(&b));
    report(&options.picture, &difference);
    println!("largest float difference {widest:e}, passes {}", difference.passes());
    Ok(())
}

fn report(what: &str, difference: &Difference) {
    println!(
        "{what}: mean {:.4} of 255, largest {}, within {} levels {:.4}%",
        difference.mean,
        difference.largest,
        difference::ALLOWED_LEVELS,
        difference.share_within_allowed * 100.0
    );
}

struct Baked {
    seconds: f64,
    matte: Vec<f32>,
}

fn bake(model: &dyn Model, pictures: &[Picture], workers: usize, threads: usize) -> Fallible<Vec<Baked>> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(pictures.len()));
    std::thread::scope(|scope| {
        let work = || -> Fallible<()> {
            let mut worker = model.worker(threads)?;
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(picture) = pictures.get(index) else { return Ok(()) };
                let started = Instant::now();
                let matte = worker(picture)?;
                let seconds = started.elapsed().as_secs_f64();
                done.lock().expect("a worker panicked").push((index, Baked { seconds, matte }));
            }
        };
        let running: Vec<_> = (0..workers).map(|_| scope.spawn(work)).collect();
        running.into_iter().try_for_each(|worker| worker.join().expect("a worker panicked"))
    })?;
    let mut baked = done.into_inner().expect("a worker panicked");
    baked.sort_by_key(|(index, _)| *index);
    Ok(baked.into_iter().map(|(_, frame)| frame).collect())
}

fn fingerprint(bytes: impl Iterator<Item = u8>) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    bytes.fold(FNV_OFFSET, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME))
}
