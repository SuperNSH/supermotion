use serde_json::{Map, Value};

use super::{
    Rule, Scene, list, over_disc, refused,
    smoke::{parallel_chunks, worker_count},
    whole,
};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["birth", "survive", "wrap"];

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

#[derive(Clone, Copy)]
struct CountList {
    items: [u8; 9],
    len: usize,
}

impl CountList {
    fn from_mask(mut mask: u16) -> Self {
        let mut items = [0u8; 9];
        let mut len = 0;
        while mask != 0 {
            let count = mask.trailing_zeros() as u8;
            mask &= mask - 1;
            if count <= 8 {
                items[len] = count;
                len += 1;
            }
        }
        Self { items, len }
    }

    #[inline(always)]
    fn as_slice(&self) -> &[u8] {
        &self.items[..self.len]
    }
}

#[derive(Clone, Copy)]
enum CountRule {
    ConwayB3S23,
    General { both: CountList, only_survive: CountList, only_birth: CountList },
}

impl CountRule {
    fn new(birth: u16, survive: u16) -> Self {
        if birth == (1 << 3) && survive == ((1 << 2) | (1 << 3)) {
            Self::ConwayB3S23
        } else {
            Self::General {
                both: CountList::from_mask(birth & survive),
                only_survive: CountList::from_mask(survive & !birth),
                only_birth: CountList::from_mask(birth & !survive),
            }
        }
    }
}

#[inline(always)]
fn eval_word(
    ul: u64,
    u: u64,
    ur: u64,
    ml: u64,
    alive: u64,
    mr: u64,
    dl: u64,
    d: u64,
    dr: u64,
    rule: impl Fn(u64, u64, u64, u64, u64) -> u64,
) -> u64 {
    let (s0, c0) = full_add(ul, u, ur);
    let (s1, c1) = full_add(dl, d, dr);
    let (s2, c2) = half_add(ml, mr);
    let (b0, cb0) = full_add(s0, s1, s2);
    let (s_1, cc_1) = full_add(c0, c1, c2);
    let (b1, cb1) = half_add(s_1, cb0);
    let (b2, b3) = half_add(cc_1, cb1);
    rule(alive, b0, b1, b2, b3)
}

#[inline(always)]
fn interior_neighbors(row: &[u64], word: usize) -> (u64, u64, u64) {
    let center = row[word];
    ((center << 1) | (row[word - 1] >> 63), center, (center >> 1) | ((row[word + 1] & 1) << 63))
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
        let rule = CountRule::new(self.birth, self.survive);
        let wrap = self.wrap;
        let now = &self.now;
        let next = &mut self.next;
        if workers <= 1 {
            step_row_band(now, next, width, height, words_per_row, 0, rule, wrap);
        } else {
            let band_rows = height.div_ceil(workers);
            let band_words = band_rows * words_per_row;
            parallel_chunks(next, band_words, |index, dst| {
                step_row_band(now, dst, width, height, words_per_row, index * band_rows, rule, wrap);
            });
        }
        std::mem::swap(&mut self.now, &mut self.next);
    }

    pub(super) fn record(&self, colors: Option<[[f32; 4]; 2]>, out: &mut Vec<u8>) {
        let rows = self.now.len() / self.words_per_row;
        let cells = rows * self.width;
        let start = out.len();
        let width = self.width;
        let words_per_row = self.words_per_row;
        match colors {
            None => {
                out.resize(start + cells, 0);
                let dst = &mut out[start..start + cells];
                for (row_words, dst_row) in self.now.chunks_exact(words_per_row).zip(dst.chunks_exact_mut(width)) {
                    let mut col = 0usize;
                    for &word in row_words {
                        let count = (width - col).min(64);
                        if word != 0 {
                            let mut bits = word;
                            for slot in &mut dst_row[col..col + count] {
                                *slot = if bits & 1 != 0 { 255 } else { 0 };
                                bits >>= 1;
                            }
                        }
                        col += count;
                    }
                }
            }
            Some([low, high]) => {
                let byte = |value: f32| (value * 255.0).round() as u8;
                let diff = [high[0] - low[0], high[1] - low[1], high[2] - low[2], high[3] - low[3]];
                let low_px = [byte(low[0]), byte(low[1]), byte(low[2]), byte(low[3])];
                let high_px = [
                    byte(low[0] + diff[0]),
                    byte(low[1] + diff[1]),
                    byte(low[2] + diff[2]),
                    byte(low[3] + diff[3]),
                ];
                out.resize(start + cells * 4, 0);
                let dst = &mut out[start..start + cells * 4];
                for (row_words, dst_row) in
                    self.now.chunks_exact(words_per_row).zip(dst.chunks_exact_mut(width * 4))
                {
                    let pixels = dst_row.as_chunks_mut::<4>().0;
                    let mut col = 0usize;
                    for &word in row_words {
                        let count = (width - col).min(64);
                        if word == 0 {
                            pixels[col..col + count].fill(low_px);
                        } else {
                            let mut bits = word;
                            for pixel in &mut pixels[col..col + count] {
                                *pixel = if bits & 1 != 0 { high_px } else { low_px };
                                bits >>= 1;
                            }
                        }
                        col += count;
                    }
                }
            }
        }
    }

    #[cfg(test)]
    fn level(&self, cell: usize) -> f32 {
        let row = cell / self.width;
        let col = cell % self.width;
        f32::from(((self.now[row * self.words_per_row + (col >> 6)] >> (col & 63)) & 1) as u8)
    }
}

fn step_row_band_with(
    now: &[u64],
    next: &mut [u64],
    width: usize,
    height: usize,
    words_per_row: usize,
    start_row: usize,
    wrap: bool,
    eval: impl Fn(u64, u64, u64, u64, u64) -> u64,
) {
    let last_col = (width - 1) & 63;
    let tail_mask = if width & 63 == 0 { u64::MAX } else { (1u64 << (width & 63)) - 1 };
    let band_rows = next.len() / words_per_row;
    let last_word = words_per_row - 1;
    for local_row in 0..band_rows {
        let row = start_row + local_row;
        let up = row.checked_sub(1).or_else(|| wrap.then_some(height - 1));
        let down = (row + 1 < height).then_some(row + 1).or_else(|| wrap.then_some(0));
        let mid_row = &now[row * words_per_row..(row + 1) * words_per_row];
        let up_row = up.map(|r| &now[r * words_per_row..(r + 1) * words_per_row]);
        let down_row = down.map(|r| &now[r * words_per_row..(r + 1) * words_per_row]);
        let out_row = &mut next[local_row * words_per_row..(local_row + 1) * words_per_row];
        if let (Some(u_row), Some(d_row)) = (up_row, down_row)
            && words_per_row >= 2
        {
            let (ul, u, ur) = row_neighbors(u_row, 0, words_per_row, last_col, wrap);
            let (ml, alive, mr) = row_neighbors(mid_row, 0, words_per_row, last_col, wrap);
            let (dl, d, dr) = row_neighbors(d_row, 0, words_per_row, last_col, wrap);
            out_row[0] = eval_word(ul, u, ur, ml, alive, mr, dl, d, dr, &eval);
            for (word, slot) in out_row.iter_mut().enumerate().take(last_word).skip(1) {
                let (ul, u, ur) = interior_neighbors(u_row, word);
                let (ml, alive, mr) = interior_neighbors(mid_row, word);
                let (dl, d, dr) = interior_neighbors(d_row, word);
                *slot = eval_word(ul, u, ur, ml, alive, mr, dl, d, dr, &eval);
            }
            let (ul, u, ur) = row_neighbors(u_row, last_word, words_per_row, last_col, wrap);
            let (ml, alive, mr) = row_neighbors(mid_row, last_word, words_per_row, last_col, wrap);
            let (dl, d, dr) = row_neighbors(d_row, last_word, words_per_row, last_col, wrap);
            out_row[last_word] = eval_word(ul, u, ur, ml, alive, mr, dl, d, dr, &eval) & tail_mask;
        } else {
            for (word, slot) in out_row.iter_mut().enumerate() {
                let (ul, u, ur) = up_row.map_or((0, 0, 0), |r| row_neighbors(r, word, words_per_row, last_col, wrap));
                let (ml, alive, mr) = row_neighbors(mid_row, word, words_per_row, last_col, wrap);
                let (dl, d, dr) = down_row.map_or((0, 0, 0), |r| row_neighbors(r, word, words_per_row, last_col, wrap));
                let value = eval_word(ul, u, ur, ml, alive, mr, dl, d, dr, &eval);
                *slot = if word == last_word { value & tail_mask } else { value };
            }
        }
    }
}

fn step_row_band(
    now: &[u64],
    next: &mut [u64],
    width: usize,
    height: usize,
    words_per_row: usize,
    start_row: usize,
    rule: CountRule,
    wrap: bool,
) {
    match rule {
        CountRule::ConwayB3S23 => {
            step_row_band_with(now, next, width, height, words_per_row, start_row, wrap, |alive, b0, b1, b2, b3| {
                !b3 & !b2 & b1 & (alive | b0)
            });
        }
        CountRule::General { both, only_survive, only_birth } => {
            step_row_band_with(now, next, width, height, words_per_row, start_row, wrap, |alive, b0, b1, b2, b3| {
                let n0 = !b0;
                let n1 = !b1;
                let p00 = n1 & n0;
                let p01 = n1 & b0;
                let p10 = b1 & n0;
                let p11 = b1 & b0;
                let n3 = !b3;
                let lo = n3 & !b2;
                let hi = n3 & b2;
                let eq = [lo & p00, lo & p01, lo & p10, lo & p11, hi & p00, hi & p01, hi & p10, hi & p11, b3];
                let mut out = 0u64;
                for &c in both.as_slice() {
                    out |= eq[c as usize];
                }
                let mut surv = 0u64;
                for &c in only_survive.as_slice() {
                    surv |= eq[c as usize];
                }
                let mut born = 0u64;
                for &c in only_birth.as_slice() {
                    born |= eq[c as usize];
                }
                out | (alive & surv) | (!alive & born)
            });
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
