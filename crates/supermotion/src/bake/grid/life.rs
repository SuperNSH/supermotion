use serde_json::{Map, Value};

use super::{Rule, Scene, list, over_disc, refused, whole};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["birth", "survive", "wrap"];

const PARALLEL_CELLS: usize = 131_072;
const MAX_WORKERS: usize = 8;

fn worker_count(width: usize, height: usize) -> usize {
    if width * height < PARALLEL_CELLS {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, |count| count.get()).min(MAX_WORKERS).min(height)
}

pub(super) struct Life {
    birth: u16,
    survive: u16,
    wrap: bool,
    width: usize,
    words_per_row: usize,
    now: Vec<u64>,
    next: Vec<u64>,
}

fn counts(at: &str, value: Option<&Value>, unset: &[usize]) -> Result<u16, Error> {
    let mut mask = 0u16;
    if value.is_none() {
        for &count in unset {
            mask |= 1u16 << count;
        }
    }
    for (index, value) in list(at, value, 9)?.iter().enumerate() {
        mask |= 1u16 << whole(&format!("{at}[{index}]"), Some(value), None, [0, 8])?;
    }
    Ok(mask)
}

#[inline]
fn half_add(a: u64, b: u64) -> (u64, u64) {
    (a ^ b, a & b)
}

#[inline]
fn full_add(a: u64, b: u64, c: u64) -> (u64, u64) {
    let ab = a ^ b;
    (ab ^ c, (a & b) | (ab & c))
}

#[inline]
fn row_neighbors(row: &[u64], word: usize, words_per_row: usize, last_col: usize, wrap: bool) -> (u64, u64, u64) {
    let center = row[word];
    let prev_bit = if word > 0 {
        row[word - 1] >> 63
    } else if wrap {
        (row[words_per_row - 1] >> last_col) & 1
    } else {
        0
    };
    let left = (center << 1) | prev_bit;
    let right = if word + 1 < words_per_row {
        (center >> 1) | ((row[word + 1] & 1) << 63)
    } else if wrap {
        (center >> 1) | ((row[0] & 1) << last_col)
    } else {
        center >> 1
    };
    (left, center, right)
}

#[inline]
fn match_counts(mask: u16, b0: u64, b1: u64, b2: u64, b3: u64) -> u64 {
    let mut out = 0u64;
    let mut bits = mask;
    while bits != 0 {
        let count = bits.trailing_zeros();
        bits &= bits - 1;
        let m0 = if count & 1 != 0 { b0 } else { !b0 };
        let m1 = if count & 2 != 0 { b1 } else { !b1 };
        let m2 = if count & 4 != 0 { b2 } else { !b2 };
        let m3 = if count & 8 != 0 { b3 } else { !b3 };
        out |= m0 & m1 & m2 & m3;
    }
    out
}

impl Life {
    pub(super) fn new(map: &Map<String, Value>, scene: &Scene) -> Result<Self, Error> {
        let wrap = match map.get("wrap") {
            None => true,
            Some(Value::Bool(wrap)) => *wrap,
            Some(other) => return Err(refused(format!("wrap must be true or false, got {other}"))),
        };
        let words_per_row = scene.width.div_ceil(64);
        let mut now = vec![0u64; scene.height * words_per_row];
        for (cell, &mark) in scene.marks().iter().enumerate() {
            if mark > 0.5 {
                let row = cell / scene.width;
                let col = cell % scene.width;
                now[row * words_per_row + (col >> 6)] |= 1u64 << (col & 63);
            }
        }
        Ok(Self {
            birth: counts("birth", map.get("birth"), &[3])?,
            survive: counts("survive", map.get("survive"), &[2, 3])?,
            wrap,
            width: scene.width,
            words_per_row,
            next: vec![0u64; now.len()],
            now,
        })
    }

    fn step_grid(&mut self, height: usize) {
        self.step_grid_with_workers(height, worker_count(self.width, height));
    }

    pub(super) fn step_grid_with_workers(&mut self, height: usize, workers: usize) {
        let workers = workers.clamp(1, height.max(1));
        let words_per_row = self.words_per_row;
        let width = self.width;
        let birth = self.birth;
        let survive = self.survive;
        let wrap = self.wrap;
        let now = &self.now;
        let next = &mut self.next;
        if workers <= 1 {
            step_row_band(now, next, width, height, words_per_row, 0, birth, survive, wrap);
        } else {
            let band_rows = height.div_ceil(workers);
            let band_words = band_rows * words_per_row;
            std::thread::scope(|scope| {
                for (index, dst) in next.chunks_mut(band_words).enumerate() {
                    let start_row = index * band_rows;
                    scope.spawn(move || {
                        step_row_band(now, dst, width, height, words_per_row, start_row, birth, survive, wrap);
                    });
                }
            });
        }
        std::mem::swap(&mut self.now, &mut self.next);
    }
}

fn step_row_band(
    now: &[u64],
    next: &mut [u64],
    width: usize,
    height: usize,
    words_per_row: usize,
    start_row: usize,
    birth: u16,
    survive: u16,
    wrap: bool,
) {
    let last_col = (width - 1) & 63;
    let tail_mask = if width & 63 == 0 { u64::MAX } else { (1u64 << (width & 63)) - 1 };
    let band_rows = next.len() / words_per_row;
    for local_row in 0..band_rows {
        let row = start_row + local_row;
        let up = row.checked_sub(1).or_else(|| wrap.then_some(height - 1));
        let down = (row + 1 < height).then_some(row + 1).or_else(|| wrap.then_some(0));
        let mid_row = &now[row * words_per_row..(row + 1) * words_per_row];
        let up_row = up.map(|r| &now[r * words_per_row..(r + 1) * words_per_row]);
        let down_row = down.map(|r| &now[r * words_per_row..(r + 1) * words_per_row]);
        let out_row = &mut next[local_row * words_per_row..(local_row + 1) * words_per_row];
        for (word, slot) in out_row.iter_mut().enumerate() {
            let (ul, u, ur) = up_row.map_or((0, 0, 0), |r| row_neighbors(r, word, words_per_row, last_col, wrap));
            let (ml, alive, mr) = row_neighbors(mid_row, word, words_per_row, last_col, wrap);
            let (dl, d, dr) = down_row.map_or((0, 0, 0), |r| row_neighbors(r, word, words_per_row, last_col, wrap));
            let (s0, c0) = full_add(ul, u, ur);
            let (s1, c1) = full_add(dl, d, dr);
            let (s2, c2) = half_add(ml, mr);
            let (b0, cb0) = full_add(s0, s1, s2);
            let (s_1, cc_1) = full_add(c0, c1, c2);
            let (b1, cb1) = half_add(s_1, cb0);
            let (b2, b3) = half_add(cc_1, cb1);
            let value =
                (alive & match_counts(survive, b0, b1, b2, b3)) | (!alive & match_counts(birth, b0, b1, b2, b3));
            *slot = if word + 1 == words_per_row { value & tail_mask } else { value };
        }
    }
}

impl Rule for Life {
    fn step(&mut self, scene: &Scene, [_, to]: [f64; 2]) {
        self.step_grid(scene.height);
        for obstacle in &scene.obstacles {
            let radius = obstacle.radius;
            over_disc(scene, obstacle.at(to), radius, |cell, dx, dy| {
                if dx * dx + dy * dy < radius * radius {
                    let row = cell / self.width;
                    let col = cell % self.width;
                    self.now[row * self.words_per_row + (col >> 6)] |= 1u64 << (col & 63);
                }
            });
        }
    }

    fn level(&self, cell: usize) -> f32 {
        let row = cell / self.width;
        let col = cell % self.width;
        f32::from(((self.now[row * self.words_per_row + (col >> 6)] >> (col & 63)) & 1) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive_step(
        cells: &[u8],
        width: usize,
        height: usize,
        birth: [bool; 9],
        survive: [bool; 9],
        wrap: bool,
    ) -> Vec<u8> {
        let around = |at: usize, side: usize| -> [Option<usize>; 3] {
            let before = at.checked_sub(1).or_else(|| wrap.then(|| side - 1));
            let after = Some(at + 1).filter(|&after| after < side).or_else(|| wrap.then_some(0));
            [before, Some(at), after]
        };
        let mut next = vec![0u8; cells.len()];
        for row in 0..height {
            let rows = around(row, height);
            for col in 0..width {
                let at = row * width + col;
                let mut sum = 0u8;
                for r in rows.into_iter().flatten() {
                    for c in around(col, width).into_iter().flatten() {
                        sum += cells[r * width + c];
                    }
                }
                let alive = cells[at];
                let rule = if alive == 1 { &survive } else { &birth };
                next[at] = u8::from(rule[usize::from(sum - alive)]);
            }
        }
        next
    }

    #[test]
    fn bit_packed_step_matches_scalar_across_widths_and_wrap_modes() {
        let birth_arr = [false, false, false, true, false, false, true, false, false];
        let survive_arr = [false, false, true, true, false, false, false, false, false];
        let birth = (0..9).fold(0u16, |m, i| m | (u16::from(birth_arr[i]) << i));
        let survive = (0..9).fold(0u16, |m, i| m | (u16::from(survive_arr[i]) << i));
        for width in [16usize, 37, 63, 64, 65, 127, 128, 130] {
            let height = 19;
            let mut state: Vec<u8> = (0..width * height).map(|i| u8::from((i * 1103515245 + 12345) % 5 < 2)).collect();
            for wrap in [true, false] {
                let words_per_row = width.div_ceil(64);
                let mut now = vec![0u64; height * words_per_row];
                for (cell, &alive) in state.iter().enumerate() {
                    if alive == 1 {
                        now[(cell / width) * words_per_row + ((cell % width) >> 6)] |= 1u64 << ((cell % width) & 63);
                    }
                }
                let mut life = Life { birth, survive, wrap, width, words_per_row, next: vec![0u64; now.len()], now };
                let mut expected = state.clone();
                for step in 0..4 {
                    life.step_grid(height);
                    expected = naive_step(&expected, width, height, birth_arr, survive_arr, wrap);
                    for (cell, &want) in expected.iter().enumerate() {
                        assert_eq!(life.level(cell), f32::from(want), "w={width} wrap={wrap} step={step} cell={cell}");
                    }
                }
                state.reverse();
            }
        }
    }

    #[test]
    fn parallel_step_grid_is_bit_identical_across_worker_counts() {
        let birth = (0..9).fold(0u16, |m, i| m | (u16::from(i == 3) << i));
        let survive = (0..9).fold(0u16, |m, i| m | (u16::from(i == 2 || i == 3) << i));
        for wrap in [true, false] {
            let (width, height) = (133usize, 47usize);
            let words_per_row = width.div_ceil(64);
            let mut base_now = vec![0u64; height * words_per_row];
            for row in 0..height {
                for col in 0..width {
                    if ((row * 131 + col * 17) % 7) < 3 {
                        base_now[row * words_per_row + (col >> 6)] |= 1u64 << (col & 63);
                    }
                }
            }
            let run_workers = |workers| {
                let mut life = Life {
                    birth,
                    survive,
                    wrap,
                    width,
                    words_per_row,
                    next: vec![0u64; base_now.len()],
                    now: base_now.clone(),
                };
                for _ in 0..6 {
                    life.step_grid_with_workers(height, workers);
                }
                life.now
            };
            let single = run_workers(1);
            for workers in [2, 3, 4, 8] {
                assert_eq!(single, run_workers(workers), "wrap={wrap} workers={workers}");
            }
        }
    }
}
