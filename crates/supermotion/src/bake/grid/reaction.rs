use serde_json::{Map, Value};

use super::{
    Rule, Scene, number, over_disc,
    smoke::{parallel_chunks2, worker_count},
};
use crate::Error;

pub(super) const FIELDS: &[&str] = &["feed", "kill"];

pub(super) const SEEDED: f32 = 0.5;
pub(super) const SHOWN: f32 = 2.5;

#[inline(always)]
fn laplacian_vals(
    up_l: f32,
    up_c: f32,
    up_r: f32,
    mid_l: f32,
    mid_c: f32,
    mid_r: f32,
    dn_l: f32,
    dn_c: f32,
    dn_r: f32,
) -> f32 {
    let sides = up_c + dn_c + mid_l + mid_r;
    let corners = up_l + up_r + dn_l + dn_r;
    0.2 * sides + 0.05 * corners - mid_c
}

#[inline(always)]
fn laplacian(up: &[f32], mid: &[f32], down: &[f32], left: usize, col: usize, right: usize) -> f32 {
    laplacian_vals(up[left], up[col], up[right], mid[left], mid[col], mid[right], down[left], down[col], down[right])
}

fn step_band(
    u: &[f32],
    v: &[f32],
    next_u: &mut [f32],
    next_v: &mut [f32],
    width: usize,
    height: usize,
    start_row: usize,
    feed: f32,
    kill: f32,
) {
    let rows = next_u.len() / width;
    let feed_kill = feed + kill;
    for local_row in 0..rows {
        let row = start_row + local_row;
        let (up, down) = (row.saturating_sub(1) * width, (row + 1).min(height - 1) * width);
        let middle = row * width;
        let dst = local_row * width;
        let dst_u = &mut next_u[dst..dst + width];
        let dst_v = &mut next_v[dst..dst + width];
        let (u_up, u_mid, u_dn) = (&u[up..up + width], &u[middle..middle + width], &u[down..down + width]);
        let (v_up, v_mid, v_dn) = (&v[up..up + width], &v[middle..middle + width], &v[down..down + width]);
        if width < 2 {
            for col in 0..width {
                let (u_at, v_at) = (u_mid[col], v_mid[col]);
                let react = u_at * v_at * v_at;
                dst_u[col] =
                    (u_at + laplacian(u_up, u_mid, u_dn, col, col, col) - react + feed * (1.0 - u_at)).clamp(0.0, 1.0);
                dst_v[col] = (v_at + 0.5 * laplacian(v_up, v_mid, v_dn, col, col, col) + react - feed_kill * v_at)
                    .clamp(0.0, 1.0);
            }
            continue;
        }
        let last = width - 1;
        let (u0, v0) = (u_mid[0], v_mid[0]);
        let react0 = u0 * v0 * v0;
        dst_u[0] = (u0 + laplacian(u_up, u_mid, u_dn, 0, 0, 1) - react0 + feed * (1.0 - u0)).clamp(0.0, 1.0);
        dst_v[0] = (v0 + 0.5 * laplacian(v_up, v_mid, v_dn, 0, 0, 1) + react0 - feed_kill * v0).clamp(0.0, 1.0);
        let interior = width - 2;
        let du_in = &mut dst_u[1..1 + interior];
        let dv_in = &mut dst_v[1..1 + interior];
        let (u_ul, u_uc, u_ur) = (&u_up[..interior], &u_up[1..1 + interior], &u_up[2..2 + interior]);
        let (u_ml, u_mc, u_mr) = (&u_mid[..interior], &u_mid[1..1 + interior], &u_mid[2..2 + interior]);
        let (u_dl, u_dc, u_dr) = (&u_dn[..interior], &u_dn[1..1 + interior], &u_dn[2..2 + interior]);
        let (v_ul, v_uc, v_ur) = (&v_up[..interior], &v_up[1..1 + interior], &v_up[2..2 + interior]);
        let (v_ml, v_mc, v_mr) = (&v_mid[..interior], &v_mid[1..1 + interior], &v_mid[2..2 + interior]);
        let (v_dl, v_dc, v_dr) = (&v_dn[..interior], &v_dn[1..1 + interior], &v_dn[2..2 + interior]);
        for i in 0..interior {
            let (u_at, v_at) = (u_mc[i], v_mc[i]);
            let react = u_at * v_at * v_at;
            let lap_u = laplacian_vals(u_ul[i], u_uc[i], u_ur[i], u_ml[i], u_at, u_mr[i], u_dl[i], u_dc[i], u_dr[i]);
            let lap_v = laplacian_vals(v_ul[i], v_uc[i], v_ur[i], v_ml[i], v_at, v_mr[i], v_dl[i], v_dc[i], v_dr[i]);
            du_in[i] = (u_at + lap_u - react + feed * (1.0 - u_at)).clamp(0.0, 1.0);
            dv_in[i] = (v_at + 0.5 * lap_v + react - feed_kill * v_at).clamp(0.0, 1.0);
        }
        let (ul, vl) = (u_mid[last], v_mid[last]);
        let react_l = ul * vl * vl;
        dst_u[last] =
            (ul + laplacian(u_up, u_mid, u_dn, last - 1, last, last) - react_l + feed * (1.0 - ul)).clamp(0.0, 1.0);
        dst_v[last] =
            (vl + 0.5 * laplacian(v_up, v_mid, v_dn, last - 1, last, last) + react_l - feed_kill * vl).clamp(0.0, 1.0);
    }
}

pub(super) struct Reaction {
    pub(super) feed: f32,
    pub(super) kill: f32,
    pub(super) now: [Vec<f32>; 2],
    next: [Vec<f32>; 2],
}

impl Reaction {
    pub(super) fn new(map: &Map<String, Value>, scene: &Scene) -> Result<Self, Error> {
        let feed = number("feed", map.get("feed"), Some(0.0545), [0.0, 0.1])? as f32;
        let kill = number("kill", map.get("kill"), Some(0.062), [0.0, 0.1])? as f32;
        let marks = scene.marks();
        let now = [
            marks.iter().map(|mark| 1.0 - SEEDED * mark).collect::<Vec<f32>>(),
            marks.iter().map(|mark| SEEDED * mark).collect(),
        ];
        Ok(Self { feed, kill, next: now.clone(), now })
    }
}

impl Rule for Reaction {
    fn step(&mut self, scene: &Scene, [_, to]: [f64; 2]) {
        let (width, height) = (scene.width, scene.height);
        let [u, v] = &self.now;
        let [next_u, next_v] = &mut self.next;
        let workers = worker_count(width, height);
        let (feed, kill) = (self.feed, self.kill);
        if workers <= 1 {
            step_band(u, v, next_u, next_v, width, height, 0, feed, kill);
        } else {
            let band_rows = height.div_ceil(workers);
            let band_len = band_rows * width;
            parallel_chunks2(next_u, next_v, band_len, |index, dst_u, dst_v| {
                step_band(u, v, dst_u, dst_v, width, height, index * band_rows, feed, kill);
            });
        }
        std::mem::swap(&mut self.now, &mut self.next);
        for obstacle in &scene.obstacles {
            let radius = obstacle.radius;
            over_disc(scene, obstacle.at(to), radius, |cell, dx, dy| {
                if dx * dx + dy * dy < radius * radius {
                    self.now[1][cell] = self.now[1][cell].max(SEEDED);
                }
            });
        }
    }
}
