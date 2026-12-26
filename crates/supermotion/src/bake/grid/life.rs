use serde_json::{Map, Value};

use super::{Rule, Scene, list, over_disc, refused, whole};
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
        let words_per_row = self.words_per_row;
        let last_col = (self.width - 1) & 63;
        let tail_mask = if self.width & 63 == 0 { u64::MAX } else { (1u64 << (self.width & 63)) - 1 };
        let wrap = self.wrap;
        for row in 0..height {
            let up = row.checked_sub(1).or_else(|| wrap.then_some(height - 1));
            let down = (row + 1 < height).then_some(row + 1).or_else(|| wrap.then_some(0));
            let mid_row = &self.now[row * words_per_row..(row + 1) * words_per_row];
            let up_row = up.map(|r| &self.now[r * words_per_row..(r + 1) * words_per_row]);
            let down_row = down.map(|r| &self.now[r * words_per_row..(r + 1) * words_per_row]);
            let out_row = &mut self.next[row * words_per_row..(row + 1) * words_per_row];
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
                let value = (alive & match_counts(self.survive, b0, b1, b2, b3))
                    | (!alive & match_counts(self.birth, b0, b1, b2, b3));
                *slot = if word + 1 == words_per_row { value & tail_mask } else { value };
            }
        }
        std::mem::swap(&mut self.now, &mut self.next);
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
}
