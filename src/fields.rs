//! Building blocks shared by geometry and finish: procedural noise, the stroke-direction field,
//! edge-preserving smoothing and ink-line detection. Plain image maths, no training data.

use crate::analysis::Analysis;
use crate::util::*;
use rayon::prelude::*;

// ------------------------------------------------------------------ noise

/// Fast lattice hash -> [0,1).
#[inline]
pub fn hash2(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Smooth value noise, 0..1, one bump per unit of x / y.
#[inline]
pub fn vnoise(x: f32, y: f32, seed: u32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (ix, iy) = (fx as i32, fy as i32);
    let (u, v) = (x - fx, y - fy);
    let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
    let a = hash2(ix, iy, seed) * (1.0 - u) + hash2(ix + 1, iy, seed) * u;
    let b = hash2(ix, iy + 1, seed) * (1.0 - u) + hash2(ix + 1, iy + 1, seed) * u;
    a * (1.0 - v) + b * v
}

/// Several octaves of value noise, 0..1.
pub fn fbm(x: f32, y: f32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut f) = (0.0, 1.0, 0.0, 1.0);
    for o in 0..octaves {
        sum += amp * vnoise(x * f + o as f32 * 17.3, y * f - o as f32 * 9.1, seed.wrapping_add(o * 101));
        norm += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    sum / norm
}

/// Noise smeared along a direction: bristles, pencil grain. 0..1 with boosted contrast.
pub fn streak(x: f32, y: f32, ang: f32, grain: f32, half_len: f32, seed: u32) -> f32 {
    let (dx, dy) = (ang.cos(), ang.sin());
    const N: i32 = 9;
    let step = half_len / N as f32;
    let mut s = 0.0;
    for j in -N..=N {
        let t = j as f32 * step;
        s += vnoise((x + dx * t) / grain, (y + dy * t) / grain, seed);
    }
    let m = s / (2 * N + 1) as f32;
    ((m - 0.5) * 3.4 + 0.5).clamp(0.0, 1.0)
}

/// Distance to the nearest cell border of a random Voronoi pattern (0 on the border).
pub fn crackle(x: f32, y: f32, seed: u32) -> f32 {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let (mut d1, mut d2) = (9.0f32, 9.0f32);
    for j in -1..=1 {
        for i in -1..=1 {
            let (cx, cy) = (ix + i, iy + j);
            let px = cx as f32 + hash2(cx, cy, seed);
            let py = cy as f32 + hash2(cx, cy, seed ^ 0x55);
            let d = ((px - x).powi(2) + (py - y).powi(2)).sqrt();
            if d < d1 {
                d2 = d1;
                d1 = d;
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    d2 - d1
}

// ------------------------------------------------------------------ direction field

/// Which way strokes should run at every pixel: along edges, smoothly filled in where the photo
/// is flat. Stored as (cos 2a, sin 2a) because a stroke has no front or back.
pub struct Flow {
    w: usize,
    h: usize,
    c: Vec<f32>,
    s: Vec<f32>,
    /// 0..1, how clear the direction is.
    pub coherence: Vec<f32>,
}

impl Flow {
    /// `sigma`: smoothing in work px. `follow` 1 = along the picture's shapes, 0 = always `angle` (radians).
    pub fn new(a: &Analysis, sigma: f32, follow: f32, angle: f32, seed: u64) -> Flow {
        let (w, h) = (a.w, a.h);
        let xx: Vec<f32> = a.gx.par_iter().map(|v| v * v).collect();
        let yy: Vec<f32> = a.gy.par_iter().map(|v| v * v).collect();
        let xy: Vec<f32> = a.gx.par_iter().zip(&a.gy).map(|(x, y)| x * y).collect();
        let (xx, yy, xy) = (blur(&xx, w, h, sigma), blur(&yy, w, h, sigma), blur(&xy, w, h, sigma));
        let energy: Vec<f32> = xx.par_iter().zip(&yy).map(|(x, y)| x + y).collect();
        let norm = percentile(&energy, 0.7).max(1e-6);
        let follow = follow.clamp(0.0, 1.0);
        let v: Vec<(f32, f32, f32)> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                // tangent = gradient turned by 90 degrees -> sign flip of the doubled angle
                let (tx, ty) = (-(xx[i] - yy[i]), -2.0 * xy[i]);
                let strength = (energy[i] / norm).min(1.0);
                let len = (tx * tx + ty * ty).sqrt().max(1e-9);
                let coh = (len / energy[i].max(1e-9)).min(1.0);
                let k = strength.sqrt() * coh;
                let (x, y) = ((i % w) as f32 / a.unit, (i / w) as f32 / a.unit);
                let wander = angle + (vnoise(x / 220.0, y / 220.0, seed as u32 ^ 77) - 0.5) * 2.4 * follow;
                let (fc, fs) = ((2.0 * wander).cos(), (2.0 * wander).sin());
                let m = follow * (k / (k + 0.12));
                let (c, s) = (tx / len * m + fc * (1.0 - m), ty / len * m + fs * (1.0 - m));
                (c, s, coh * strength)
            })
            .collect();
        Flow { w, h, c: v.iter().map(|p| p.0).collect(), s: v.iter().map(|p| p.1).collect(), coherence: v.iter().map(|p| p.2).collect() }
    }

    /// Stroke angle (radians) at a work-pixel position.
    pub fn angle(&self, x: f32, y: f32) -> f32 {
        0.5 * sample(&self.s, self.w, self.h, x, y).atan2(sample(&self.c, self.w, self.h, x, y))
    }

    /// Walk along the field from `p` for up to `len`; stops at the picture border or when `stop` says so.
    pub fn trace(&self, p: [f32; 2], sign: f32, len: f32, step: f32, stop: &dyn Fn([f32; 2], f32) -> bool) -> Vec<[f32; 2]> {
        let mut out = Vec::new();
        let a = self.angle(p[0], p[1]);
        let (mut dx, mut dy) = (a.cos() * sign, a.sin() * sign);
        let (mut q, mut done) = (p, 0.0);
        while done < len {
            q = [q[0] + dx * step, q[1] + dy * step];
            done += step;
            if q[0] < -step || q[1] < -step || q[0] > self.w as f32 + step || q[1] > self.h as f32 + step || stop(q, done) {
                break;
            }
            out.push(q);
            let a = self.angle(q[0], q[1]);
            let (mut nx, mut ny) = (a.cos(), a.sin());
            if nx * dx + ny * dy < 0.0 {
                nx = -nx;
                ny = -ny;
            }
            if nx * dx + ny * dy < 0.5 {
                break; // too sharp a turn for one stroke
            }
            dx = nx;
            dy = ny;
        }
        out
    }
}

// ------------------------------------------------------------------ image helpers

pub fn channel(px: &[[f32; 3]], k: usize) -> Vec<f32> {
    px.par_iter().map(|p| p[k]).collect()
}

pub fn blur_rgb(px: &[[f32; 3]], w: usize, h: usize, sigma: f32) -> Vec<[f32; 3]> {
    if sigma < 0.3 {
        return px.to_vec();
    }
    let c: Vec<Vec<f32>> = (0..3).into_par_iter().map(|k| blur(&channel(px, k), w, h, sigma)).collect();
    (0..px.len()).into_par_iter().map(|i| [c[0][i], c[1][i], c[2][i]]).collect()
}

pub fn sample_rgb(px: &[[f32; 3]], w: usize, h: usize, x: f32, y: f32) -> [f32; 3] {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (u, v) = (x - x0 as f32, y - y0 as f32);
    let (a, b, c, d) = (px[y0 * w + x0], px[y0 * w + x1], px[y1 * w + x0], px[y1 * w + x1]);
    let f = |k: usize| (a[k] * (1.0 - u) + b[k] * u) * (1.0 - v) + (c[k] * (1.0 - u) + d[k] * u) * v;
    [f(0), f(1), f(2)]
}

/// Anisotropic Kuwahara filter: flattens texture into paint-like patches but keeps edges.
/// Each pixel takes the calmest of 8 wedges of an ellipse stretched along the flow.
pub fn kuwahara(src: &[[f32; 3]], w: usize, h: usize, flow: &Flow, radius: f32) -> Vec<[f32; 3]> {
    const N: usize = 110;
    // directions and stretches the sample positions are prepared for
    const TURNS: usize = 64;
    const STRETCHES: usize = 8;
    let src = blur_rgb(src, w, h, radius * 0.12);
    // r g b and square-sum: together one SIMD register
    let src: Vec<[f32; 4]> = src.par_iter().map(|c| [c[0], c[1], c[2], c[0] * c[0] + c[1] * c[1] + c[2] * c[2]]).collect();
    // sample pattern on the unit disk: x, y, wedge, weight in this wedge, weight in the next one
    let mut pat: Vec<(f32, f32, usize, f32, f32)> = (0..N)
        .map(|i| {
            let r = ((i as f32 + 0.5) / N as f32).sqrt();
            let t = (i as f32 * 2.399_963_2).rem_euclid(std::f32::consts::TAU);
            let k = t / std::f32::consts::TAU * 8.0;
            let wt = (-2.0 * r * r).exp();
            (r * t.cos(), r * t.sin(), k as usize % 8, wt * (1.0 - k.fract()), wt * k.fract())
        })
        .collect();
    pat.sort_by_key(|p| p.2);
    let mut wedge = [(0usize, 0usize); 8]; // range in `pat`
    let mut weight = [0.0f32; 8];
    for k in 0..8 {
        wedge[k] = (pat.partition_point(|p| p.2 < k), pat.partition_point(|p| p.2 <= k));
    }
    for p in &pat {
        weight[p.2] += p.3;
        weight[(p.2 + 1) % 8] += p.4;
    }
    // pixel offsets for every direction and stretch
    let kernels: Vec<[(i32, i32); N]> = (0..TURNS * STRETCHES)
        .map(|n| {
            let ang = (n / STRETCHES) as f32 / TURNS as f32 * std::f32::consts::PI;
            let st = 1.0 + (n % STRETCHES) as f32 / (STRETCHES - 1) as f32 * 0.9;
            let (sa, ca) = ang.sin_cos();
            std::array::from_fn(|i| {
                let (ex, ey) = (pat[i].0 * radius * st, pat[i].1 * radius / st);
                ((ex * ca - ey * sa).round() as i32, (ex * sa + ey * ca).round() as i32)
            })
        })
        .collect();
    let steps: Vec<[isize; N]> = kernels.iter().map(|k| k.map(|(x, y)| y as isize * w as isize + x as isize)).collect();
    let reach = (radius * 1.9).ceil() as usize + 1;

    let mut out = vec![[0.0f32; 3]; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let mut spots = [0usize; N];
        for (x, o) in row.iter_mut().enumerate() {
            let i = y * w + x;
            let turn = flow.angle(x as f32, y as f32) / std::f32::consts::PI * TURNS as f32;
            let turn = (turn.round() as i32).rem_euclid(TURNS as i32) as usize;
            let stretch = (flow.coherence[i].clamp(0.0, 1.0) * (STRETCHES - 1) as f32).round() as usize;
            let n = turn * STRETCHES + stretch;
            if x >= reach && y >= reach && x + reach < w && y + reach < h {
                for (s, d) in spots.iter_mut().zip(&steps[n]) {
                    *s = (i as isize + d) as usize;
                }
            } else {
                for (s, d) in spots.iter_mut().zip(&kernels[n]) {
                    let xx = (x as i32 + d.0).clamp(0, w as i32 - 1) as usize;
                    let yy = (y as i32 + d.1).clamp(0, h as i32 - 1) as usize;
                    *s = yy * w + xx;
                }
            }
            let mut acc = [[0.0f32; 4]; 8];
            for (k, &(from, to)) in wedge.iter().enumerate() {
                let (mut here, mut next) = ([0.0f32; 4], [0.0f32; 4]);
                for (p, &s) in pat[from..to].iter().zip(&spots[from..to]) {
                    let c = src[s];
                    for j in 0..4 {
                        here[j] += c[j] * p.3;
                        next[j] += c[j] * p.4;
                    }
                }
                for j in 0..4 {
                    acc[k][j] += here[j];
                    acc[(k + 1) % 8][j] += next[j];
                }
            }
            let (mut sum, mut tot) = ([0.0f32; 3], 0.0f32);
            for (a, n) in acc.iter().zip(weight) {
                let n = 1.0 / n.max(1e-6);
                let m = [a[0] * n, a[1] * n, a[2] * n];
                let var = (a[3] * n - m[0] * m[0] - m[1] * m[1] - m[2] * m[2]).max(0.0) * 6000.0;
                let ww = 1.0 / (1.0 + var * var * var);
                for k in 0..3 {
                    sum[k] += m[k] * ww;
                }
                tot += ww;
            }
            *o = [sum[0] / tot, sum[1] / tot, sum[2] / tot];
        }
    });
    out
}

/// Ink-line strength (flow-guided difference of Gaussians). Positive on the dark side of edges.
/// Kept as a smooth field so it can be cut into crisp lines at any output size.
pub fn ink_field(a: &Analysis, flow: &Flow, width: f32) -> Vec<f32> {
    let (w, h) = (a.w, a.h);
    let sigma = (width * a.unit).max(0.6);
    let l: Vec<f32> = a.lab.par_iter().map(|p| p[0] / 100.0).collect();
    let (g1, g2) = (blur(&l, w, h, sigma), blur(&l, w, h, sigma * 1.9 + 0.4));
    let d: Vec<f32> = g2.par_iter().zip(&g1).map(|(b, a)| b - a).collect();
    // smooth along the line direction so lines are long and clean
    let step = sigma.max(1.0);
    (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            let t = flow.angle(x, y);
            let (dx, dy) = (t.cos() * step, t.sin() * step);
            (-3..=3).map(|j| sample(&d, w, h, x + dx * j as f32, y + dy * j as f32)).sum::<f32>() / 7.0
        })
        .collect()
}
