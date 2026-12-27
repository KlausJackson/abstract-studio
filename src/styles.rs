//! Turns an analysed photo + settings into a Scene, one function per style.

use crate::analysis::Analysis;
use crate::fields::Flow;
use crate::marks;
use crate::palette::Mapper;
use crate::points;
use crate::scene::*;
use crate::settings::*;
use crate::tone;
use crate::util::*;
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

pub fn build(a: &Analysis, s: &Settings) -> Scene {
    match s.style {
        Style::LowPoly => triangles(a, s, false),
        Style::CurvedShards => triangles(a, s, true),
        Style::Wireframe => wireframe(a, s),
        Style::Crystals => crystals(a, s),
        Style::Organic => organic(a, s, false),
        Style::LineArt => organic(a, s, true),
        Style::Strokes => marks::strokes(a, s),
        Style::Threads => marks::threads(a, s),
        Style::Dots => marks::dots(a, s),
        Style::FlowLines => marks::flow_lines(a, s),
        Style::Ridges => marks::ridges(a, s),
        Style::Tiles => tiles(a, s),
        Style::Photo => tone::photo(a, s),
        Style::Halftone => tone::halftone(a, s),
        Style::Sketch => tone::sketch(a, s),
        Style::CrossHatch => tone::cross_hatch(a, s),
    }
}

// ------------------------------------------------------------------ shared bits

pub fn bg_color(a: &Analysis, s: &Settings) -> Rgba {
    let c = match s.background {
        Background::Auto => {
            if a.bg_confidence > 0.3 {
                to_u8(a.bg_rgb)
            } else {
                [0, 0, 0]
            }
        }
        Background::Black => [0, 0, 0],
        Background::White => [255, 255, 255],
        Background::Custom => s.bg_custom,
        Background::Transparent => return [0, 0, 0, 0],
    };
    [c[0], c[1], c[2], 255]
}

pub fn rgba(c: [f32; 3]) -> Rgba {
    let u = to_u8(c);
    [u[0], u[1], u[2], 255]
}

fn rgba3(c: [u8; 3]) -> Rgba {
    [c[0], c[1], c[2], 255]
}

/// Pixels inside a triangle (pixel centres).
fn tri_pixels(a: &Analysis, v: [[f32; 2]; 3], out: &mut Vec<usize>) {
    out.clear();
    let minx = v.iter().map(|p| p[0]).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
    let maxx = (v.iter().map(|p| p[0]).fold(f32::MIN, f32::max).ceil() as usize).min(a.w - 1);
    let miny = v.iter().map(|p| p[1]).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
    let maxy = (v.iter().map(|p| p[1]).fold(f32::MIN, f32::max).ceil() as usize).min(a.h - 1);
    let area = (v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[1][1] - v[0][1]) * (v[2][0] - v[0][0]);
    if area.abs() < 1e-6 {
        return;
    }
    let sgn = area.signum();
    let ef = |p: [f32; 2], q: [f32; 2], x: f32, y: f32| ((q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0])) * sgn;
    for y in miny..=maxy {
        for x in minx..=maxx {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            if ef(v[0], v[1], fx, fy) >= 0.0 && ef(v[1], v[2], fx, fy) >= 0.0 && ef(v[2], v[0], fx, fy) >= 0.0 {
                out.push(y * a.w + x);
            }
        }
    }
}

/// Colour (sRGB) and Lab of a set of pixels according to the sampling mode.
fn color_of(a: &Analysis, px: &[usize], mode: ColorSample, fallback: usize, bg: Option<([f32; 3], f32)>) -> ([f32; 3], [f32; 3]) {
    if px.is_empty() || mode == ColorSample::Center {
        return (a.rgb[fallback], a.lab[fallback]);
    }
    let mean = |ids: &mut dyn Iterator<Item = usize>| {
        let mut s = [0.0f32; 4];
        for i in ids {
            let c = a.rgb[i];
            s[0] += c[0];
            s[1] += c[1];
            s[2] += c[2];
            s[3] += 1.0;
        }
        let n = s[3].max(1.0);
        [s[0] / n, s[1] / n, s[2] / n]
    };
    if mode == ColorSample::Average || px.len() < 6 {
        let c = mean(&mut px.iter().copied());
        return (c, rgb_to_lab(c));
    }
    // Dominant: split into two colour groups, keep the bigger one.
    // That way a sliver of a neighbouring area doesn't muddy the shape's colour.
    let step = (px.len() / 600).max(1);
    let sub: Vec<[f32; 3]> = px.iter().step_by(step).map(|&i| a.lab[i]).collect();
    let mut c0 = sub.iter().fold([0.0; 3], |acc, p| [acc[0] + p[0], acc[1] + p[1], acc[2] + p[2]]);
    let n = sub.len() as f32;
    c0 = [c0[0] / n, c0[1] / n, c0[2] / n];
    let mut c1 = *sub
        .iter()
        .max_by(|x, y| lab_dist2(**x, c0).partial_cmp(&lab_dist2(**y, c0)).unwrap())
        .unwrap();
    if lab_dist2(c1, c0) < 36.0 {
        let c = mean(&mut px.iter().copied());
        return (c, rgb_to_lab(c));
    }
    let mut assign = vec![false; sub.len()];
    for _ in 0..5 {
        let (mut s0, mut s1, mut n0, mut n1) = ([0.0f32; 3], [0.0f32; 3], 0.0f32, 0.0f32);
        for (k, p) in sub.iter().enumerate() {
            let one = lab_dist2(*p, c1) < lab_dist2(*p, c0);
            assign[k] = one;
            let (s, n) = if one { (&mut s1, &mut n1) } else { (&mut s0, &mut n0) };
            s[0] += p[0];
            s[1] += p[1];
            s[2] += p[2];
            *n += 1.0;
        }
        if n0 > 0.0 {
            c0 = [s0[0] / n0, s0[1] / n0, s0[2] / n0];
        }
        if n1 > 0.0 {
            c1 = [s1[0] / n1, s1[1] / n1, s1[2] / n1];
        }
    }
    let n1 = assign.iter().filter(|x| **x).count();
    let mut want = n1 * 2 > assign.len();
    // If the bigger group is just background and the subject still covers 30 %, keep the subject.
    if let Some((bgl, tol)) = bg {
        let (big, small_share) = if want { (c1, 1.0 - n1 as f32 / assign.len() as f32) } else { (c0, n1 as f32 / assign.len() as f32) };
        if lab_dist2(big, bgl) < (tol * 2.0).powi(2) && small_share >= 0.3 {
            want = !want;
        }
    }
    let c = mean(&mut px.iter().step_by(step).zip(assign.iter()).filter(|(_, &g)| g == want).map(|(&i, _)| i));
    (c, rgb_to_lab(c))
}

/// Share of a shape's pixels that are plain background (0 when cleaning is off).
fn bg_share(a: &Analysis, s: &Settings, px: &[usize], fallback: usize) -> f32 {
    if !a.clean_bg_active(s) {
        return 0.0;
    }
    if px.is_empty() {
        return if a.is_bg_px(s, fallback) { 1.0 } else { 0.0 };
    }
    let step = (px.len() / 300).max(1);
    let (mut n, mut b) = (0, 0);
    for &i in px.iter().step_by(step) {
        n += 1;
        if a.is_bg_px(s, i) {
            b += 1;
        }
    }
    b as f32 / n as f32
}

/// Faux 3D: light/dark per facet from the slope of the image's brightness + a little randomness.
fn shade(c: [f32; 3], amount: f32, slope: f32, jitter: f32) -> [f32; 3] {
    if amount <= 0.001 {
        return c;
    }
    let mut l = rgb_to_lab(c);
    l[0] = (l[0] + amount * (slope * 40.0 + (jitter - 0.5) * 22.0)).clamp(0.0, 100.0);
    lab_to_rgb(l)
}

fn triangulate(pts: &[[f32; 2]]) -> delaunator::Triangulation {
    let dp: Vec<delaunator::Point> = pts.iter().map(|p| delaunator::Point { x: p[0] as f64, y: p[1] as f64 }).collect();
    delaunator::triangulate(&dp)
}

fn next_he(e: usize) -> usize {
    if e % 3 == 2 {
        e - 2
    } else {
        e + 1
    }
}

// ------------------------------------------------------------------ low poly & curved shards

fn triangles(a: &Analysis, s: &Settings, curved: bool) -> Scene {
    let pts = points::generate(a, s);
    let tri = triangulate(&pts);
    let nt = tri.triangles.len() / 3;
    let mapper = Mapper::new(a, s);
    let unit = a.unit;
    let light = {
        let l = [-0.45f32, -0.65, 0.62];
        let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        [l[0] / n, l[1] / n, l[2] / n]
    };
    let hscale = 45.0 * unit;
    let bgref = a.clean_bg_active(s).then_some((a.bg_lab, s.bg_tolerance));

    // colour every triangle in parallel
    let fills: Vec<Option<[f32; 3]>> = (0..nt)
        .into_par_iter()
        .map_init(Vec::new, |buf, t| {
            let v = [pts[tri.triangles[3 * t]], pts[tri.triangles[3 * t + 1]], pts[tri.triangles[3 * t + 2]]];
            let cx = (v[0][0] + v[1][0] + v[2][0]) / 3.0;
            let cy = (v[0][1] + v[1][1] + v[2][1]) / 3.0;
            tri_pixels(a, v, buf);
            let (rgb, _lab) = color_of(a, buf, s.color_sample, a.idx(cx, cy), bgref);
            if bg_share(a, s, buf, a.idx(cx, cy)) > 0.6 {
                return None;
            }
            let c = mapper.map(rgb);
            // facet normal from the brightness "height" at the corners
            let z: Vec<f32> = v.iter().map(|p| sample(&a.height, a.w, a.h, p[0], p[1]) * hscale).collect();
            let e1 = [v[1][0] - v[0][0], v[1][1] - v[0][1], z[1] - z[0]];
            let e2 = [v[2][0] - v[0][0], v[2][1] - v[0][1], z[2] - z[0]];
            let mut n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
            if n[2] < 0.0 {
                n = [-n[0], -n[1], -n[2]];
            }
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
            let d = (n[0] * light[0] + n[1] * light[1] + n[2] * light[2]) / len;
            let slope = d - light[2];
            let jit = hash01(t as u64, 17, s.seed);
            Some(shade(c, s.shading, slope, jit))
        })
        .collect();

    // curved sides: one control point per shared edge, so neighbours still fit perfectly
    let mut ctrl: Vec<[f32; 2]> = Vec::new();
    if curved {
        // flow field: very smooth brightness gradient (big shapes of the picture, not texture)
        let gxs = blur(&a.gx, a.w, a.h, 30.0 * unit);
        let gys = blur(&a.gy, a.w, a.h, 30.0 * unit);
        let gnorm = percentile(&gxs.iter().zip(&gys).map(|(x, y)| (x * x + y * y).sqrt()).collect::<Vec<_>>(), 0.9).max(1e-4);
        // how far each edge may bow before the triangle folds over itself
        let alt_limit: Vec<f32> = (0..tri.triangles.len())
            .map(|e| {
                let t = e / 3;
                let v = [pts[tri.triangles[3 * t]], pts[tri.triangles[3 * t + 1]], pts[tri.triangles[3 * t + 2]]];
                let area2 = ((v[1][0] - v[0][0]) * (v[2][1] - v[0][1]) - (v[1][1] - v[0][1]) * (v[2][0] - v[0][0])).abs();
                let p = pts[tri.triangles[e]];
                let q = pts[tri.triangles[next_he(e)]];
                let len = ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt().max(1e-3);
                area2 / len * 0.7
            })
            .collect();
        ctrl = vec![[0.0, 0.0]; tri.triangles.len()];
        for e in 0..tri.triangles.len() {
            let twin = tri.halfedges[e];
            if twin != delaunator::EMPTY && twin < e {
                ctrl[e] = ctrl[twin];
                continue;
            }
            let (i, j) = (tri.triangles[e], tri.triangles[next_he(e)]);
            let (lo, hi) = if i < j { (i, j) } else { (j, i) };
            let (p, q) = (pts[lo], pts[hi]);
            let mid = [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5];
            if twin == delaunator::EMPTY || fills[e / 3].is_none() || fills[twin / 3].is_none() {
                ctrl[e] = mid; // keep the picture border and the subject's silhouette straight
                continue;
            }
            let d = [q[0] - p[0], q[1] - p[1]];
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-3);
            let perp = [-d[1] / len, d[0] / len];
            let rnd = hash01(lo as u64, hi as u64, s.seed);
            let mut sign = if rnd < 0.5 { -1.0 } else { 1.0 };
            if s.curve_flow {
                // Every edge bows the same way along a slow, smooth flow field. Each shape then
                // has one convex and one concave side -> crescents stacked like feathers / scales.
                let fx = sample(&gxs, a.w, a.h, mid[0], mid[1]) / gnorm;
                let fy = sample(&gys, a.w, a.h, mid[0], mid[1]) / gnorm;
                let (dx, dy) = if fx * fx + fy * fy > 0.02 {
                    (fx, fy)
                } else {
                    let ang = (mid[0] / a.w as f32 * 2.0 + mid[1] / a.h as f32 * 1.3) * std::f32::consts::PI;
                    (ang.cos(), ang.sin())
                };
                let dot = perp[0] * dx + perp[1] * dy;
                sign = if dot >= 0.0 { 1.0 } else { -1.0 };
            }
            let want = s.curve.clamp(0.0, 1.5) * len * 0.36 * (0.7 + 0.3 * rnd);
            let lim = alt_limit[e].min(alt_limit[twin]);
            let off = want.min(lim) * sign;
            ctrl[e] = [mid[0] + perp[0] * off, mid[1] + perp[1] * off];
        }
    }

    let outline = (s.outline > 0.0).then(|| (rgba3(s.outline_color), s.outline * unit));
    let mut shapes = Vec::with_capacity(nt);
    for t in 0..nt {
        let Some(c) = fills[t] else { continue };
        let v = [pts[tri.triangles[3 * t]], pts[tri.triangles[3 * t + 1]], pts[tri.triangles[3 * t + 2]]];
        let geom = if curved {
            Geom::Curved { v, c: [ctrl[3 * t], ctrl[3 * t + 1], ctrl[3 * t + 2]] }
        } else {
            Geom::Poly(v.to_vec())
        };
        shapes.push(Shape { geom, fill: Some(rgba(c)), stroke: outline });
    }
    Scene::Vector(VectorScene { w: a.w, h: a.h, bg: bg_color(a, s), shapes, layered: false })
}

// ------------------------------------------------------------------ wireframe

fn wireframe(a: &Analysis, s: &Settings) -> Scene {
    let pts = points::generate(a, s);
    let tri = triangulate(&pts);
    let mapper = Mapper::new(a, s);
    let width = (s.line_width * a.unit).max(0.3);
    let mut shapes = Vec::new();
    for e in 0..tri.triangles.len() {
        let twin = tri.halfedges[e];
        if twin != delaunator::EMPTY && twin < e {
            continue;
        }
        let p = pts[tri.triangles[e]];
        let q = pts[tri.triangles[next_he(e)]];
        let ids = [a.idx(p[0], p[1]), a.idx(q[0], q[1]), a.idx((p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0)];
        if ids.iter().all(|&i| a.is_bg_px(s, i)) {
            continue;
        }
        let col = match s.line_color {
            LineColor::Single => rgba3(s.outline_color),
            LineColor::Image => {
                let mut c = [0.0f32; 3];
                for &i in &ids {
                    for k in 0..3 {
                        c[k] += a.rgb[i][k] / 3.0;
                    }
                }
                // lift dark lines a bit so they show on a dark background
                let mut l = rgb_to_lab(mapper.map(c));
                l[0] = l[0].max(35.0);
                rgba(lab_to_rgb(l))
            }
        };
        shapes.push(Shape { geom: Geom::Line(p, q), fill: None, stroke: Some((col, width)) });
    }
    Scene::Vector(VectorScene { w: a.w, h: a.h, bg: bg_color(a, s), shapes, layered: false })
}

// ------------------------------------------------------------------ region helpers

fn region_scene(a: &Analysis, s: &Settings, labels: Vec<u32>, n: usize, lines: bool) -> Scene {
    // pixel lists per region
    let mut lists: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, &l) in labels.iter().enumerate() {
        lists[l as usize].push(i);
    }
    let mapper = Mapper::new(a, s);
    let bg = bg_color(a, s);
    let bgref = a.clean_bg_active(s).then_some((a.bg_lab, s.bg_tolerance));
    let mode = if s.color_sample == ColorSample::Center { ColorSample::Average } else { s.color_sample };
    let res: Vec<(Rgba, bool)> = lists
        .par_iter()
        .enumerate()
        .map(|(k, px)| {
            if px.is_empty() {
                return (bg, true);
            }
            let (rgb, _lab) = color_of(a, px, mode, px[px.len() / 2], bgref);
            if bg_share(a, s, px, px[px.len() / 2]) > 0.6 {
                return (bg, true);
            }
            let c = shade(mapper.map(rgb), s.shading * 0.6, 0.0, hash01(k as u64, 99, s.seed));
            (rgba(c), false)
        })
        .collect();
    let (colors, is_bg): (Vec<Rgba>, Vec<bool>) = res.into_iter().unzip();
    let outline = (s.outline > 0.0).then(|| (rgba3(s.outline_color), s.outline * a.unit));
    let lines = lines.then(|| {
        let single = (s.line_color == LineColor::Single).then(|| rgba3(s.outline_color));
        ((s.line_width * a.unit).max(0.5), single)
    });
    // free-form borders are rounded off; straight tile edges are not
    let smooth = if s.style == Style::Tiles && matches!(s.tile_shape, TileShape::Grid | TileShape::Brick) { 0.0 } else { 1.8 };
    Scene::Regions(RegionScene { w: a.w, h: a.h, labels, colors, is_bg, bg, smooth, outline, lines })
}

// ------------------------------------------------------------------ crystals (Voronoi)

fn crystals(a: &Analysis, s: &Settings) -> Scene {
    let pts = points::generate(a, s);
    let (w, h) = (a.w, a.h);
    let cs = ((s.min_size * a.unit).max(3.0)) * 1.5;
    let gw = (w as f32 / cs).ceil() as usize + 1;
    let gh = (h as f32 / cs).ceil() as usize + 1;
    let mut grid: Vec<Vec<u32>> = vec![Vec::new(); gw * gh];
    for (i, p) in pts.iter().enumerate() {
        let cx = ((p[0] / cs) as usize).min(gw - 1);
        let cy = ((p[1] / cs) as usize).min(gh - 1);
        grid[cy * gw + cx].push(i as u32);
    }
    let mut labels = vec![0u32; w * h];
    labels.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let fy = y as f32 + 0.5;
        let cy = ((fy / cs) as isize).min(gh as isize - 1);
        for (x, out) in row.iter_mut().enumerate() {
            let fx = x as f32 + 0.5;
            let cx = ((fx / cs) as isize).min(gw as isize - 1);
            let mut best = (f32::MAX, 0u32);
            let mut ring = 0isize;
            loop {
                for yy in (cy - ring).max(0)..=(cy + ring).min(gh as isize - 1) {
                    for xx in (cx - ring).max(0)..=(cx + ring).min(gw as isize - 1) {
                        if (yy - cy).abs() != ring && (xx - cx).abs() != ring {
                            continue;
                        }
                        for &i in &grid[yy as usize * gw + xx as usize] {
                            let p = pts[i as usize];
                            let d = (p[0] - fx).powi(2) + (p[1] - fy).powi(2);
                            if d < best.0 {
                                best = (d, i);
                            }
                        }
                    }
                }
                let reach = ring as f32 * cs;
                if (best.0 < f32::MAX && best.0 <= reach * reach) || ring > (gw.max(gh) as isize) {
                    break;
                }
                ring += 1;
            }
            *out = best.1;
        }
    });
    region_scene(a, s, labels, pts.len(), false)
}

// ------------------------------------------------------------------ tiles

fn tiles(a: &Analysis, s: &Settings) -> Scene {
    let (w, h) = (a.w, a.h);
    let t = (s.cell * a.unit).max(3.0);
    if s.tile_shape == TileShape::Flow {
        let (labels, n) = mosaic(a, s, t);
        return region_scene(a, s, labels, n, false);
    }
    // regular layouts: the tile number comes straight from the position
    let cols = (w as f32 / t) as usize + 3;
    let row_h = match s.tile_shape {
        TileShape::Brick => t * 0.5,
        TileShape::Hex => t * 0.866,
        _ => t,
    };
    let rows = (h as f32 / row_h) as usize + 3;
    let mut labels = vec![0u32; w * h];
    labels.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
        let fy = y as f32 + 0.5;
        for (x, l) in out.iter_mut().enumerate() {
            let fx = x as f32 + 0.5;
            // every other row is shifted by half a tile
            let cell = |r: usize| (fx / t + if r % 2 == 1 { 0.5 } else { 0.0 }) as usize;
            let (c, r) = match s.tile_shape {
                TileShape::Grid => ((fx / t) as usize, (fy / t) as usize),
                TileShape::Brick => {
                    let r = (fy / row_h) as usize;
                    (cell(r), r)
                }
                _ => {
                    // hexagons = nearest centre of a staggered grid
                    let r0 = (fy / row_h) as usize;
                    let mut best = (f32::MAX, 0, 0);
                    for r in r0.saturating_sub(1)..=r0 + 1 {
                        let c = cell(r);
                        let cx = (c as f32 + 0.5 - if r % 2 == 1 { 0.5 } else { 0.0 }) * t;
                        let d = (cx - fx).powi(2) + ((r as f32 + 0.5) * row_h - fy).powi(2);
                        if d < best.0 {
                            best = (d, c, r);
                        }
                    }
                    (best.1, best.2)
                }
            };
            *l = (r.min(rows - 1) * cols + c.min(cols - 1)) as u32;
        }
    });
    region_scene(a, s, labels, rows * cols, false)
}

/// Hand-laid mosaic (after Hausner): Voronoi cells measured with a square ruler turned along the
/// picture's flow, relaxed a few times. Strong edges push tiles aside, so rows follow outlines.
fn mosaic(a: &Analysis, s: &Settings, t: f32) -> (Vec<u32>, usize) {
    const ROUNDS: usize = 10;
    let (w, h) = (a.w, a.h);
    let flow = Flow::new(a, (t * 0.7).max(3.0), s.follow, s.angle.to_radians(), s.seed);
    let mut rng = Rng::new(s.seed);
    let mut pts: Vec<[f32; 2]> = Vec::new();
    let mut y = t * 0.5;
    while y < h as f32 + t * 0.5 {
        let mut x = t * 0.5;
        while x < w as f32 + t * 0.5 {
            pts.push([
                (x + (rng.f32() - 0.5) * t * 0.4).clamp(0.0, w as f32 - 1.0),
                (y + (rng.f32() - 0.5) * t * 0.4).clamp(0.0, h as f32 - 1.0),
            ]);
            x += t;
        }
        y += t;
    }
    let (gw, gh) = ((w as f32 / t) as usize + 1, (h as f32 / t) as usize + 1);
    let mut labels = vec![0u32; w * h];
    for round in 1..=ROUNDS {
        let mut grid: Vec<Vec<u32>> = vec![Vec::new(); gw * gh];
        let axes: Vec<(f32, f32)> = pts.iter().map(|p| flow.angle(p[0], p[1])).map(|a| (a.cos(), a.sin())).collect();
        for (i, p) in pts.iter().enumerate() {
            grid[((p[1] / t) as usize).min(gh - 1) * gw + ((p[0] / t) as usize).min(gw - 1)].push(i as u32);
        }
        labels.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let gy = ((y as f32 / t) as usize).min(gh - 1);
            for (x, out) in row.iter_mut().enumerate() {
                let gx = ((x as f32 / t) as usize).min(gw - 1);
                let mut best = (f32::MAX, *out);
                for r in [1usize, 3] {
                    for cy in gy.saturating_sub(r)..=(gy + r).min(gh - 1) {
                        for cx in gx.saturating_sub(r)..=(gx + r).min(gw - 1) {
                            for &i in &grid[cy * gw + cx] {
                                let (p, (c, s)) = (pts[i as usize], axes[i as usize]);
                                let (dx, dy) = (x as f32 - p[0], y as f32 - p[1]);
                                let d = (dx * c + dy * s).abs().max((dy * c - dx * s).abs());
                                if d < best.0 {
                                    best = (d, i);
                                }
                            }
                        }
                    }
                    if best.0 < t {
                        break;
                    }
                }
                *out = best.1;
            }
        });
        if round == ROUNDS {
            break;
        }
        let mut acc = vec![[0.0f64; 3]; pts.len()];
        for (i, &l) in labels.iter().enumerate() {
            let wt = (1.0 - 0.95 * a.edge[i]) as f64;
            let c = &mut acc[l as usize];
            c[0] += (i % w) as f64 * wt;
            c[1] += (i / w) as f64 * wt;
            c[2] += wt;
        }
        for (p, c) in pts.iter_mut().zip(&acc) {
            if c[2] > 0.5 {
                *p = [(c[0] / c[2]) as f32, (c[1] / c[2]) as f32];
            }
        }
    }
    (labels, pts.len())
}

// ------------------------------------------------------------------ organic shapes

/// SLIC superpixels (Lab + position), done per pixel so it runs in parallel.
fn slic(a: &Analysis, step: f32, compact: f32) -> (Vec<u32>, usize) {
    let (w, h) = (a.w, a.h);
    let gw = ((w as f32 / step).ceil() as usize).max(1);
    let gh = ((h as f32 / step).ceil() as usize).max(1);
    let mut centers: Vec<[f32; 5]> = Vec::with_capacity(gw * gh);
    for gy in 0..gh {
        for gx in 0..gw {
            let x = ((gx as f32 + 0.5) * step).min(w as f32 - 1.0);
            let y = ((gy as f32 + 0.5) * step).min(h as f32 - 1.0);
            let l = a.lab[a.idx(x, y)];
            centers.push([l[0], l[1], l[2], x, y]);
        }
    }
    let m = compact / step;
    let mut labels = vec![0u32; w * h];
    for _ in 0..6 {
        labels.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let gy = ((y as f32 / step) as isize).min(gh as isize - 1);
            for (x, out) in row.iter_mut().enumerate() {
                let gx = ((x as f32 / step) as isize).min(gw as isize - 1);
                let p = a.lab[y * w + x];
                let mut best = (f32::MAX, 0u32);
                for yy in (gy - 1).max(0)..=(gy + 1).min(gh as isize - 1) {
                    for xx in (gx - 1).max(0)..=(gx + 1).min(gw as isize - 1) {
                        let k = yy as usize * gw + xx as usize;
                        let c = centers[k];
                        let dc = (p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2);
                        let ds = (x as f32 - c[3]).powi(2) + (y as f32 - c[4]).powi(2);
                        let d = dc + ds * m * m;
                        if d < best.0 {
                            best = (d, k as u32);
                        }
                    }
                }
                *out = best.1;
            }
        });
        let mut acc = vec![[0.0f64; 6]; centers.len()];
        for (i, &l) in labels.iter().enumerate() {
            let p = a.lab[i];
            let s = &mut acc[l as usize];
            s[0] += p[0] as f64;
            s[1] += p[1] as f64;
            s[2] += p[2] as f64;
            s[3] += (i % w) as f64;
            s[4] += (i / w) as f64;
            s[5] += 1.0;
        }
        for (c, s) in centers.iter_mut().zip(&acc) {
            if s[5] > 0.0 {
                let n = s[5];
                *c = [(s[0] / n) as f32, (s[1] / n) as f32, (s[2] / n) as f32, (s[3] / n) as f32, (s[4] / n) as f32];
            }
        }
    }
    let min = (step * step * 0.25) as usize;
    connected(&labels, w, h, min)
}

/// Split labels into 4-connected pieces, relabelled 0..n.
/// Pieces smaller than `min_size` pixels are absorbed by a neighbouring piece.
fn connected(labels: &[u32], w: usize, h: usize, min_size: usize) -> (Vec<u32>, usize) {
    let mut out = vec![u32::MAX; w * h];
    let mut n = 0u32;
    let mut stack = Vec::new();
    let mut members = Vec::new();
    for start in 0..w * h {
        if out[start] != u32::MAX {
            continue;
        }
        let l = labels[start];
        out[start] = n;
        stack.push(start);
        members.clear();
        let mut neighbour = u32::MAX;
        while let Some(i) = stack.pop() {
            members.push(i);
            let (x, y) = (i % w, i / w);
            let mut nb = [usize::MAX; 4];
            if x > 0 {
                nb[0] = i - 1;
            }
            if x + 1 < w {
                nb[1] = i + 1;
            }
            if y > 0 {
                nb[2] = i - w;
            }
            if y + 1 < h {
                nb[3] = i + w;
            }
            for j in nb {
                if j == usize::MAX {
                    continue;
                }
                if labels[j] == l {
                    if out[j] == u32::MAX {
                        out[j] = n;
                        stack.push(j);
                    }
                } else if out[j] != u32::MAX && out[j] != n {
                    neighbour = out[j]; // an already-finished piece next to us
                }
            }
        }
        if members.len() < min_size && neighbour != u32::MAX {
            for &i in &members {
                out[i] = neighbour;
            }
        } else {
            n += 1;
        }
    }
    (out, n as usize)
}

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        parent[x as usize] = parent[parent[x as usize] as usize];
        x = parent[x as usize];
    }
    x
}

/// Merge neighbouring superpixels into bigger shapes: similar colours merge first, small bits
/// merge first, strong edges and features (eyes) resist merging, and nothing grows past max size.
fn merge_regions(a: &Analysis, s: &Settings, labels: &mut [u32], n: usize) -> usize {
    let (w, h) = (a.w, a.h);
    let unit = a.unit;
    let min_area = (s.min_size * unit).powi(2) * 0.8;
    let max_area = (s.max_size * unit).powi(2) * 0.9;
    let mut sum = vec![[0.0f64; 6]; n]; // L a b count feature background-pixels
    for i in 0..w * h {
        let r = &mut sum[labels[i] as usize];
        let p = a.lab[i];
        r[0] += p[0] as f64;
        r[1] += p[1] as f64;
        r[2] += p[2] as f64;
        r[3] += 1.0;
        r[4] += a.feature[i] as f64;
        if a.is_bg_px(s, i) {
            r[5] += 1.0;
        }
    }
    // adjacency: (boundary length, summed edge strength)
    let mut adj: Vec<HashMap<u32, (f32, f32)>> = vec![HashMap::new(); n];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let l = labels[i];
            for j in [if x + 1 < w { Some(i + 1) } else { None }, if y + 1 < h { Some(i + w) } else { None }]
                .into_iter()
                .flatten()
            {
                let m = labels[j];
                if m != l {
                    let e = (a.edge[i] + a.edge[j]) * 0.5;
                    let v = adj[l as usize].entry(m).or_insert((0.0, 0.0));
                    v.0 += 1.0;
                    v.1 += e;
                    let v = adj[m as usize].entry(l).or_insert((0.0, 0.0));
                    v.0 += 1.0;
                    v.1 += e;
                }
            }
        }
    }
    let is_bg = |r: &[f64; 6]| r[5] > r[3] * 0.6;
    let detail = s.detail.clamp(0.0, 1.0);
    let threshold = 12.0 + 22.0 * (1.0 - detail);
    // regions are pulled towards a middle size between min and max
    let mid_area = (s.min_size * s.max_size).max(1.0) * unit * unit * 0.6;
    let cost = |ra: &[f64; 6], rb: &[f64; 6], bl: (f32, f32)| -> Option<f32> {
        let (na, nb) = (ra[3] as f32, rb[3] as f32);
        let bga = is_bg(ra);
        let bgb = is_bg(rb);
        if bga || bgb {
            // background stays out of the merging; it's all painted as one background anyway
            return None;
        }
        let small = na.min(nb);
        if na + nb > max_area && small >= min_area {
            return None;
        }
        let dl = [
            (ra[0] / ra[3] - rb[0] / rb[3]) as f32,
            (ra[1] / ra[3] - rb[1] / rb[3]) as f32,
            (ra[2] / ra[3] - rb[2] / rb[3]) as f32,
        ];
        let dc = (dl[0] * dl[0] + dl[1] * dl[1] + dl[2] * dl[2]).sqrt();
        let edge = bl.1 / bl.0.max(1.0);
        let feat = ((ra[4] / ra[3]).max(rb[4] / rb[3])) as f32;
        let size = (small / mid_area).max(0.03).powf(0.5);
        let c = dc * (1.0 + 2.0 * s.edge_snap * edge * edge) * (1.0 + 4.0 * s.feature_boost * feat.powi(3)) * size;
        if small < min_area * 0.35 {
            return Some(c.min(threshold * 0.5)); // crumbs always merge
        }
        Some(c)
    };

    let mut parent: Vec<u32> = (0..n as u32).collect();
    let mut version = vec![0u32; n];
    let mut heap: BinaryHeap<Reverse<(u32, u32, u32, u32, u32)>> = BinaryHeap::new();
    let key = |c: f32| (c * 1000.0) as u32;
    for (i, m) in adj.iter().enumerate() {
        for (&j, &bl) in m {
            if (i as u32) < j {
                if let Some(c) = cost(&sum[i], &sum[j as usize], bl) {
                    heap.push(Reverse((key(c), i as u32, j, 0, 0)));
                }
            }
        }
    }
    let mut count = n;
    while let Some(Reverse((c, i, j, vi, vj))) = heap.pop() {
        if version[i as usize] != vi || version[j as usize] != vj {
            continue;
        }
        if c as f32 / 1000.0 > threshold {
            break;
        }
        // merge j into i
        let (iu, ju) = (i as usize, j as usize);
        for k in 0..6 {
            sum[iu][k] += sum[ju][k];
        }
        parent[ju] = i;
        version[iu] += 1;
        version[ju] += 1;
        count -= 1;
        let nj = std::mem::take(&mut adj[ju]);
        adj[iu].remove(&j);
        for (k, bl) in nj {
            if k == i {
                continue;
            }
            let e = adj[iu].entry(k).or_insert((0.0, 0.0));
            e.0 += bl.0;
            e.1 += bl.1;
            let mk = &mut adj[k as usize];
            if let Some(old) = mk.remove(&j) {
                let e = mk.entry(i).or_insert((0.0, 0.0));
                e.0 += old.0;
                e.1 += old.1;
            }
        }
        let vi = version[iu];
        let neigh: Vec<(u32, (f32, f32))> = adj[iu].iter().map(|(k, v)| (*k, *v)).collect();
        for (k, bl) in neigh {
            if let Some(c) = cost(&sum[iu], &sum[k as usize], bl) {
                let (x, y, vx, vy) = if i < k { (i, k, vi, version[k as usize]) } else { (k, i, version[k as usize], vi) };
                heap.push(Reverse((key(c), x, y, vx, vy)));
            }
        }
    }
    // compact ids
    let mut remap = vec![u32::MAX; n];
    let mut next = 0u32;
    for l in labels.iter_mut() {
        let r = find(&mut parent, *l) as usize;
        if remap[r] == u32::MAX {
            remap[r] = next;
            next += 1;
        }
        *l = remap[r];
    }
    let _ = count;
    next as usize
}

fn organic(a: &Analysis, s: &Settings, lines: bool) -> Scene {
    let unit = a.unit;
    let step = (s.min_size * unit * 1.1).max(4.0);
    let (mut labels, n) = slic(a, step, 12.0);
    let n = merge_regions(a, s, &mut labels, n);
    // round everything off into smooth curves
    let r = s.smooth.clamp(0.0, 1.0) * (step * 1.4 + 2.0);
    let labels = smooth_labels(&labels, a.w, a.h, r, if r > 3.0 { 2 } else { 1 });
    let (labels, n2) = connected(&labels, a.w, a.h, 4);
    let _ = n;
    region_scene(a, s, labels, n2, lines)
}
