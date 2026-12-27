//! Where to put the corners of the shapes.
//!
//! The old Python methods (edge / corner / hybrid / random / silhouette) are ported 1:1,
//! plus the new "smart" sampler that keeps shapes between a min and max size and packs
//! them tighter on details and features, so eyes and claws don't melt into neighbours.

use crate::analysis::Analysis;
use crate::settings::{PointMethod, Settings};
use crate::util::*;

/// Spatial grid for "is there already a point within r?" queries.
pub struct PGrid {
    cs: f32,
    gw: usize,
    gh: usize,
    cells: Vec<Vec<u32>>,
    pts: Vec<[f32; 2]>,
}

impl PGrid {
    pub fn new(w: usize, h: usize, cs: f32) -> PGrid {
        let cs = cs.max(1.5);
        let gw = (w as f32 / cs).ceil() as usize + 1;
        let gh = (h as f32 / cs).ceil() as usize + 1;
        PGrid { cs, gw, gh, cells: vec![Vec::new(); gw * gh], pts: Vec::new() }
    }
    fn cell(&self, p: [f32; 2]) -> (usize, usize) {
        (
            ((p[0] / self.cs) as usize).min(self.gw - 1),
            ((p[1] / self.cs) as usize).min(self.gh - 1),
        )
    }
    pub fn near(&self, p: [f32; 2], r: f32) -> bool {
        let (cx, cy) = self.cell(p);
        let k = (r / self.cs).ceil() as isize;
        let r2 = r * r;
        for yy in (cy as isize - k).max(0)..=(cy as isize + k).min(self.gh as isize - 1) {
            for xx in (cx as isize - k).max(0)..=(cx as isize + k).min(self.gw as isize - 1) {
                for &i in &self.cells[yy as usize * self.gw + xx as usize] {
                    let q = self.pts[i as usize];
                    let dx = q[0] - p[0];
                    let dy = q[1] - p[1];
                    if dx * dx + dy * dy < r2 {
                        return true;
                    }
                }
            }
        }
        false
    }
    pub fn insert(&mut self, p: [f32; 2]) -> usize {
        let (cx, cy) = self.cell(p);
        let i = self.pts.len();
        self.pts.push(p);
        self.cells[cy * self.gw + cx].push(i as u32);
        i
    }
}

/// Bridson-style Poisson disk growth with a spacing that varies over the image.
fn grow(grid: &mut PGrid, w: usize, h: usize, rng: &mut Rng, radius: &dyn Fn([f32; 2]) -> f32) {
    let mut active: Vec<usize> = (0..grid.pts.len()).collect();
    if active.is_empty() {
        let p = [w as f32 / 2.0, h as f32 / 2.0];
        active.push(grid.insert(p));
    }
    let (wf, hf) = (w as f32 - 0.5, h as f32 - 0.5);
    while !active.is_empty() {
        let ai = rng.range(active.len());
        let p = grid.pts[active[ai]];
        let r = radius(p);
        let mut found = false;
        for _ in 0..24 {
            let a = rng.f32() * std::f32::consts::TAU;
            let d = r * (1.0 + rng.f32());
            let c = [p[0] + a.cos() * d, p[1] + a.sin() * d];
            if c[0] < 0.0 || c[1] < 0.0 || c[0] > wf || c[1] > hf {
                continue;
            }
            if !grid.near(c, radius(c)) {
                let i = grid.insert(c);
                active.push(i);
                found = true;
                break;
            }
        }
        if !found {
            active.swap_remove(ai);
        }
    }
}

/// Scattered points whose spacing (work px) varies over the picture. `min_r` = smallest spacing.
pub fn scatter(w: usize, h: usize, seed: u64, min_r: f32, radius: &dyn Fn([f32; 2]) -> f32) -> Vec<[f32; 2]> {
    let mut grid = PGrid::new(w, h, min_r);
    grow(&mut grid, w, h, &mut Rng::new(seed), radius);
    grid.pts
}

fn corners(w: usize, h: usize) -> Vec<[f32; 2]> {
    let (x1, y1) = (w as f32 - 1.0, h as f32 - 1.0);
    vec![[0.0, 0.0], [x1, 0.0], [0.0, y1], [x1, y1]]
}

/// Points along the image border, spaced by the local radius, so the mesh covers everything.
fn border_points(w: usize, h: usize, radius: &dyn Fn([f32; 2]) -> f32) -> Vec<[f32; 2]> {
    let mut out = Vec::new();
    let (x1, y1) = (w as f32 - 1.0, h as f32 - 1.0);
    let mut walk = |from: [f32; 2], to: [f32; 2]| {
        let len = ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2)).sqrt();
        let mut t = 0.0;
        loop {
            let p = [from[0] + (to[0] - from[0]) * t / len, from[1] + (to[1] - from[1]) * t / len];
            t += radius(p).max(2.0);
            if t >= len - 1.0 {
                break;
            }
            out.push([from[0] + (to[0] - from[0]) * t / len, from[1] + (to[1] - from[1]) * t / len]);
        }
    };
    walk([0.0, 0.0], [x1, 0.0]);
    walk([0.0, y1], [x1, y1]);
    walk([0.0, 0.0], [0.0, y1]);
    walk([x1, 0.0], [x1, y1]);
    out
}

/// Thin edges: keep pixels that are the local maximum across the edge.
fn non_max(mag: &[f32], gx: &[f32], gy: &[f32], w: usize, h: usize) -> Vec<bool> {
    let mut out = vec![false; w * h];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w - 1 {
            let i = y * w + x;
            let m = mag[i];
            if m <= 0.0 {
                continue;
            }
            let ang = gy[i].atan2(gx[i]).to_degrees().rem_euclid(180.0);
            let (a, b) = if !(22.5..157.5).contains(&ang) {
                (mag[i - 1], mag[i + 1])
            } else if ang < 67.5 {
                (mag[i - w - 1], mag[i + w + 1])
            } else if ang < 112.5 {
                (mag[i - w], mag[i + w])
            } else {
                (mag[i - w + 1], mag[i + w - 1])
            };
            out[i] = m >= a && m >= b;
        }
    }
    out
}

/// OpenCV-style Canny (5x5 blur, Sobel L1 magnitude, thresholds on 0..255 gray).
pub fn canny(a: &Analysis, lo: f32, hi: f32) -> Vec<bool> {
    let (w, h) = (a.w, a.h);
    let g = blur(&a.gray, w, h, 1.1);
    let (gx, gy) = sobel(&g, w, h);
    let mag: Vec<f32> = gx.iter().zip(&gy).map(|(x, y)| x.abs() + y.abs()).collect();
    let thin = non_max(&mag, &gx, &gy, w, h);
    let mut out = vec![false; w * h];
    let mut stack: Vec<usize> = (0..w * h).filter(|&i| thin[i] && mag[i] >= hi).collect();
    for &i in &stack {
        out[i] = true;
    }
    while let Some(i) = stack.pop() {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        for dy in -1..=1isize {
            for dx in -1..=1isize {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as isize || ny >= h as isize {
                    continue;
                }
                let j = ny as usize * w + nx as usize;
                if !out[j] && thin[j] && mag[j] >= lo {
                    out[j] = true;
                    stack.push(j);
                }
            }
        }
    }
    out
}

fn edge_points(a: &Analysis, n: usize, rng: &mut Rng) -> Vec<[f32; 2]> {
    let e = canny(a, 50.0, 150.0);
    let mut px: Vec<[f32; 2]> = (0..a.w * a.h)
        .filter(|&i| e[i])
        .map(|i| [(i % a.w) as f32, (i / a.w) as f32])
        .collect();
    if px.is_empty() {
        return random_points(a, n, rng);
    }
    if px.len() <= n {
        return px;
    }
    // partial Fisher-Yates = random sample without replacement
    for i in 0..n {
        let j = i + rng.range(px.len() - i);
        px.swap(i, j);
    }
    px.truncate(n);
    px
}

fn random_points(a: &Analysis, n: usize, rng: &mut Rng) -> Vec<[f32; 2]> {
    (0..n)
        .map(|_| [rng.f32() * (a.w - 1) as f32, rng.f32() * (a.h - 1) as f32])
        .collect()
}

/// Shi-Tomasi "good features to track" (quality 0.01, min distance 10 px of the original).
fn corner_points(a: &Analysis, n: usize, rng: &mut Rng) -> Vec<[f32; 2]> {
    let (w, h) = (a.w, a.h);
    let (gx, gy) = sobel(&a.gray, w, h);
    let xx: Vec<f32> = gx.iter().map(|v| v * v).collect();
    let yy: Vec<f32> = gy.iter().map(|v| v * v).collect();
    let xy: Vec<f32> = gx.iter().zip(&gy).map(|(a, b)| a * b).collect();
    let (sxx, syy, sxy) = (blur(&xx, w, h, 0.8), blur(&yy, w, h, 0.8), blur(&xy, w, h, 0.8));
    let eig: Vec<f32> = (0..w * h)
        .map(|i| {
            let (p, q, r) = (sxx[i], syy[i], sxy[i]);
            (p + q) * 0.5 - (((p - q) * 0.5).powi(2) + r * r).sqrt()
        })
        .collect();
    let mx = eig.iter().cloned().fold(0.0f32, f32::max);
    if mx <= 0.0 {
        return random_points(a, n, rng);
    }
    let th = mx * 0.01;
    let mut cand: Vec<(f32, usize)> = Vec::new();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let v = eig[i];
            if v < th {
                continue;
            }
            let mut is_max = true;
            'o: for dy in -1..=1isize {
                for dx in -1..=1isize {
                    if eig[(i as isize + dy * w as isize + dx) as usize] > v {
                        is_max = false;
                        break 'o;
                    }
                }
            }
            if is_max {
                cand.push((v, i));
            }
        }
    }
    cand.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let min_d = (10.0 * a.w.max(a.h) as f32 / a.orig_long as f32).max(2.0);
    let mut grid = PGrid::new(w, h, min_d);
    for (_, i) in cand {
        let p = [(i % w) as f32, (i / w) as f32];
        if !grid.near(p, min_d) {
            grid.insert(p);
            if grid.pts.len() >= n {
                break;
            }
        }
    }
    grid.pts
}

fn silhouette_points(a: &Analysis, s: &Settings, n: usize, rng: &mut Rng) -> Vec<[f32; 2]> {
    let (w, h) = (a.w, a.h);
    let _ = s;
    let fg = |i: usize| !a.bg_mask.get(i).copied().unwrap_or(false);
    let mut px = Vec::new();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            if fg(i) && (!fg(i - 1) || !fg(i + 1) || !fg(i - w) || !fg(i + w)) {
                px.push([x as f32, y as f32]);
            }
        }
    }
    if px.is_empty() {
        return edge_points(a, n, rng);
    }
    for i in 0..n.min(px.len()) {
        let j = i + rng.range(px.len() - i);
        px.swap(i, j);
    }
    px.truncate(n);
    px
}

/// Main entry. Returns points in work-image pixels.
pub fn generate(a: &Analysis, s: &Settings) -> Vec<[f32; 2]> {
    let mut rng = Rng::new(s.seed);
    let (w, h) = (a.w, a.h);
    let min_r = (s.min_size.max(1.0) * a.unit).max(2.0);
    let max_r = (s.max_size.max(s.min_size + 1.0) * a.unit).max(min_r + 1.0);
    let n = s.points.max(3) as usize;

    match s.method {
        PointMethod::Smart => {
            let imp = a.importance(s);
            let radius = |p: [f32; 2]| {
                let t = sample(&imp, w, h, p[0], p[1]);
                max_r + (min_r - max_r) * t
            };
            let mut grid = PGrid::new(w, h, min_r);
            for p in corners(w, h).into_iter().chain(border_points(w, h, &radius)) {
                grid.insert(p);
            }
            // Outline of the subject (plain backgrounds): corners on the silhouette keep it crisp,
            // instead of long triangles spiking out into the background.
            if a.clean_bg_active(s) {
                let m = |i: usize| a.bg_mask[i];
                for y in 1..h - 1 {
                    for x in 1..w - 1 {
                        let i = y * w + x;
                        if !m(i) && (m(i - 1) || m(i + 1) || m(i - w) || m(i + w)) {
                            let p = [x as f32, y as f32];
                            if !grid.near(p, radius(p) * 0.8) {
                                grid.insert(p);
                            }
                        }
                    }
                }
            }
            // Edge snapping: put corners exactly on the strongest edges first,
            // so triangle sides run along outlines instead of across them.
            if s.edge_snap > 0.01 {
                let thin = non_max(&a.edge, &a.gx, &a.gy, w, h);
                let th = 0.55 - 0.35 * s.edge_snap;
                let mut ridge: Vec<(f32, usize)> = (0..w * h)
                    .filter(|&i| thin[i] && a.edge[i] > th && !a.is_bg_px(s, i))
                    .map(|i| (a.edge[i] + 0.5 * a.feature[i], i))
                    .collect();
                ridge.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap());
                let spacing = 1.25 - 0.4 * s.edge_snap;
                for (_, i) in ridge {
                    let p = [(i % w) as f32, (i / w) as f32];
                    if !grid.near(p, radius(p) * spacing) {
                        grid.insert(p);
                    }
                }
            }
            grow(&mut grid, w, h, &mut rng, &radius);
            grid.pts
        }
        _ => {
            let mut pts = corners(w, h);
            pts.extend(match s.method {
                PointMethod::Hybrid => {
                    let ne = (n as f32 * 0.8) as usize;
                    let mut v = edge_points(a, ne, &mut rng);
                    v.extend(random_points(a, n - ne, &mut rng));
                    v
                }
                PointMethod::Edge => edge_points(a, n, &mut rng),
                PointMethod::Corner => corner_points(a, n, &mut rng),
                PointMethod::Random => random_points(a, n, &mut rng),
                PointMethod::Silhouette => silhouette_points(a, s, n, &mut rng),
                PointMethod::Smart => unreachable!(),
            });
            if s.cap_big {
                // The fix for the "small areas good, big areas way too big" picture:
                // fill every empty hole so no shape grows past max size.
                let mut grid = PGrid::new(w, h, max_r * 0.5);
                for p in pts {
                    grid.insert(p);
                }
                let radius = |_p: [f32; 2]| max_r;
                for p in border_points(w, h, &radius) {
                    if !grid.near(p, max_r * 0.5) {
                        grid.insert(p);
                    }
                }
                grow(&mut grid, w, h, &mut rng, &radius);
                grid.pts
            } else {
                pts
            }
        }
    }
}
