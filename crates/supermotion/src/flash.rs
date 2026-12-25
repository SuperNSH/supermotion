use nsh_media::{Frame, FrameSize};

use crate::{
    Crop, FrameRange,
    review::{Finding, Severity},
};

const COLUMNS: usize = 32;
const ROWS: usize = 18;
const FULL: u64 = 65_535;
const CHANGE: u64 = 6_554;
const DARK: u64 = 52_428;
const RED_DISTANCE: f64 = 0.2;
const RED_SCALE: u64 = 320;
const DIMMEST_RED: u64 = 20 * FULL;
const MAX_FLASHES: usize = 3;
const TRIPPING: usize = 2 * (MAX_FLASHES + 1);
const FLASHING: &str = "MOTION_W018";

#[rustfmt::skip]
const LINEAR: [u16; 256] = [
    0, 20, 40, 60, 80, 99, 119, 139, 159, 179, 199, 219, 241, 264, 288, 313,
    340, 367, 396, 427, 458, 491, 526, 562, 599, 637, 677, 718, 761, 805, 851, 898,
    947, 997, 1048, 1101, 1156, 1212, 1270, 1330, 1391, 1453, 1517, 1583, 1651, 1720, 1790, 1863,
    1937, 2013, 2090, 2170, 2250, 2333, 2418, 2504, 2592, 2681, 2773, 2866, 2961, 3058, 3157, 3258,
    3360, 3464, 3570, 3678, 3788, 3900, 4014, 4129, 4247, 4366, 4488, 4611, 4736, 4864, 4993, 5124,
    5257, 5392, 5530, 5669, 5810, 5953, 6099, 6246, 6395, 6547, 6700, 6856, 7014, 7174, 7335, 7500,
    7666, 7834, 8004, 8177, 8352, 8528, 8708, 8889, 9072, 9258, 9445, 9635, 9828, 10022, 10219, 10417,
    10619, 10822, 11028, 11235, 11446, 11658, 11873, 12090, 12309, 12530, 12754, 12980, 13209, 13440, 13673, 13909,
    14146, 14387, 14629, 14874, 15122, 15371, 15623, 15878, 16135, 16394, 16656, 16920, 17187, 17456, 17727, 18001,
    18277, 18556, 18837, 19121, 19407, 19696, 19987, 20281, 20577, 20876, 21177, 21481, 21787, 22096, 22407, 22721,
    23038, 23357, 23678, 24002, 24329, 24658, 24990, 25325, 25662, 26001, 26344, 26688, 27036, 27386, 27739, 28094,
    28452, 28813, 29176, 29542, 29911, 30282, 30656, 31033, 31412, 31794, 32179, 32567, 32957, 33350, 33745, 34143,
    34544, 34948, 35355, 35764, 36176, 36591, 37008, 37429, 37852, 38278, 38706, 39138, 39572, 40009, 40449, 40891,
    41337, 41785, 42236, 42690, 43147, 43606, 44069, 44534, 45002, 45473, 45947, 46423, 46903, 47385, 47871, 48359,
    48850, 49344, 49841, 50341, 50844, 51349, 51858, 52369, 52884, 53401, 53921, 54445, 54971, 55500, 56032, 56567,
    57105, 57646, 58190, 58737, 59287, 59840, 60396, 60955, 61517, 62082, 62650, 63221, 63795, 64372, 64952, 65535,
];

#[derive(Clone, Copy, Default)]
struct Cell {
    low: u64,
    high: u64,
    extreme: u64,
    rising: Option<bool>,
}

impl Cell {
    fn see(&mut self, value: u64) -> bool {
        let dark = |darker: u64| darker < DARK;
        let turned = match self.rising {
            None => {
                self.low = self.low.min(value);
                self.high = self.high.max(value);
                if value - self.low >= CHANGE && dark(self.low) {
                    Some(true)
                } else if self.high - value >= CHANGE && dark(value) {
                    Some(false)
                } else {
                    None
                }
            }
            Some(true) => {
                self.extreme = self.extreme.max(value);
                (self.extreme - value >= CHANGE && dark(value)).then_some(false)
            }
            Some(false) => {
                self.extreme = self.extreme.min(value);
                (value - self.extreme >= CHANGE && dark(self.extreme)).then_some(true)
            }
        };
        if let Some(rising) = turned {
            self.rising = Some(rising);
            self.extreme = value;
        }
        turned.is_some()
    }
}

#[derive(Clone, Copy)]
struct Hue {
    red: bool,
    u: f64,
    v: f64,
}

impl Hue {
    fn of([r, g, b]: [u64; 3]) -> Self {
        let saturated = r > 0 && 5 * r >= 4 * (r + g + b);
        // why: WCAG 2.0's working definition scores a red as (R-G-B)x320 and ignores 20 or less; 2.2's ratio alone counts near-black.
        let red = saturated && RED_SCALE * (r - g - b) > DIMMEST_RED;
        let [r, g, b] = [r, g, b].map(|channel| if saturated && !red { 0.0 } else { channel as f64 / FULL as f64 });
        let x = 0.4124 * r + 0.3576 * g + 0.1805 * b;
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let z = 0.0193 * r + 0.1192 * g + 0.9505 * b;
        let sum = x + 15.0 * y + 3.0 * z;
        let (u, v) = if sum > 0.0 { (4.0 * x / sum, 9.0 * y / sum) } else { (0.0, 0.0) };
        Self { red, u, v }
    }

    fn follow(&mut self, next: Self) -> bool {
        if self.red == next.red {
            *self = next;
            return false;
        }
        let far = ((self.u - next.u).powi(2) + (self.v - next.v).powi(2)).sqrt() > RED_DISTANCE;
        if far {
            *self = next;
        }
        far
    }
}

#[derive(Default)]
pub(crate) struct FlashScreen {
    columns: usize,
    rows: usize,
    light: Vec<Cell>,
    hues: Vec<Hue>,
    general: Vec<Vec<u32>>,
    red: Vec<Vec<u32>>,
}

impl FlashScreen {
    pub(crate) fn see(&mut self, frame: u32, image: &Frame) {
        let FrameSize { width, height } = image.size();
        let (width, height) = (width as usize, height as usize);
        if width == 0 || height == 0 {
            return;
        }
        let (columns, rows) = (COLUMNS.min(width), ROWS.min(height));
        let mut sums = vec![[0u64; 3]; columns * rows];
        let mut counts = vec![0u64; columns * rows];
        for (row, line) in image.data().chunks_exact(width * 4).enumerate() {
            let band = row * rows / height * columns;
            for (column, pixel) in line.as_chunks::<4>().0.iter().enumerate() {
                let cell = band + column * columns / width;
                for channel in 0..3 {
                    sums[cell][channel] += u64::from(LINEAR[usize::from(pixel[channel])]);
                }
                counts[cell] += 1;
            }
        }
        let means: Vec<[u64; 3]> =
            sums.iter().zip(&counts).map(|(sum, &count)| sum.map(|channel| channel / count.max(1))).collect();
        let luminance = |[r, g, b]: [u64; 3]| (2126 * r + 7152 * g + 722 * b) / 10_000;
        if (self.columns, self.rows) != (columns, rows) {
            *self = Self {
                columns,
                rows,
                light: means
                    .iter()
                    .map(|&mean| Cell { low: luminance(mean), high: luminance(mean), ..Cell::default() })
                    .collect(),
                hues: means.iter().map(|&mean| Hue::of(mean)).collect(),
                general: vec![Vec::new(); means.len()],
                red: vec![Vec::new(); means.len()],
            };
            return;
        }
        for (cell, &mean) in means.iter().enumerate() {
            if self.light[cell].see(luminance(mean)) {
                self.general[cell].push(frame);
            }
            if self.hues[cell].follow(Hue::of(mean)) {
                self.red[cell].push(frame);
            }
        }
    }

    pub(crate) fn findings(&self, fps: f64, width: u32, height: u32) -> Vec<Finding> {
        let second = fps.round().max(1.0) as u32;
        let mut findings = self.over(&self.general, "the picture", second, width, height);
        findings.extend(self.over(&self.red, "a saturated red", second, width, height));
        findings
    }

    fn over(&self, transitions: &[Vec<u32>], what: &str, second: u32, width: u32, height: u32) -> Vec<Finding> {
        let mut flashing: std::collections::BTreeMap<u32, Vec<(usize, usize)>> = Default::default();
        for (cell, frames) in transitions.iter().enumerate() {
            for start in 0..frames.len().saturating_sub(TRIPPING - 1) {
                let end = start + TRIPPING - 1;
                if frames[end] - frames[start] >= second {
                    continue;
                }
                let count = frames[start..].partition_point(|&frame| frame - frames[start] < second) / 2;
                for frame in frames[start]..=frames[end] {
                    let cells = flashing.entry(frame).or_default();
                    match cells.iter_mut().find(|(known, _)| *known == cell) {
                        Some((_, most)) => *most = (*most).max(count),
                        None => cells.push((cell, count)),
                    }
                }
            }
        }
        let (wide, tall) = (self.columns.div_ceil(3), self.rows.div_ceil(3));
        let large: Vec<(&u32, &Vec<(usize, usize)>)> = flashing
            .iter()
            .filter(|(_, cells)| {
                (0..=self.rows - tall).any(|top| {
                    (0..=self.columns - wide).any(|left| {
                        let inside = cells.iter().filter(|(cell, _)| {
                            let (column, row) = (cell % self.columns, cell / self.columns);
                            (left..left + wide).contains(&column) && (top..top + tall).contains(&row)
                        });
                        4 * inside.count() > wide * tall
                    })
                })
            })
            .collect();
        large
            .chunk_by(|a, b| a.0 + 1 == *b.0)
            .map(|run| {
                let cells = || run.iter().flat_map(|(_, cells)| cells.iter());
                let most = cells().map(|&(_, count)| count).max().unwrap_or(MAX_FLASHES + 1);
                let region = self.crop(cells().map(|&(cell, _)| cell), width, height);
                let frames = FrameRange { start: *run[0].0, end: *run[run.len() - 1].0 };
                let message = format!(
                    "{what} flashes {most} times in one second over a {}x{} area, which can harm some viewers; this is a screening aid, not a certification (WCAG 2.3.1)",
                    region.width, region.height
                );
                let mut finding = Finding::new(FLASHING, Severity::Warning, Some(frames), message).with_fix(format!(
                    "flash at most {MAX_FLASHES} times in any second: slow the change, lower its contrast or shrink the area"
                ));
                finding.region = Some(region);
                finding
            })
            .collect()
    }

    fn crop(&self, cells: impl Iterator<Item = usize>, width: u32, height: u32) -> Crop {
        let (mut left, mut top, mut right, mut bottom) = (self.columns, self.rows, 0, 0);
        for cell in cells {
            let (column, row) = (cell % self.columns, cell / self.columns);
            (left, top) = (left.min(column), top.min(row));
            (right, bottom) = (right.max(column + 1), bottom.max(row + 1));
        }
        let along = |size: u32, cell: usize, cells: usize| (size as usize * cell / cells) as u32;
        let (x, y) = (along(width, left, self.columns), along(height, top, self.rows));
        Crop::new(x, y, along(width, right, self.columns) - x, along(height, bottom, self.rows) - y)
    }
}
