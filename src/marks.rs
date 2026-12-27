//! Geometry made of separate marks: brush strokes, threads, dots, flowing lines, ridge lines.

use crate::analysis::Analysis;
use crate::fields::*;
use crate::palette::Mapper;
use crate::points;
use crate::scene::*;
use crate::settings::*;
use crate::styles::{bg_color, rgba};
use crate::tone::Tone;
use crate::util::*;
use rayon::prelude::*;

/// What shows between strokes: the chosen background, or the photo's average colour.
fn ground(a: &Analysis, s: &Settings) -> Rgba {
    if s.background != Background::Auto || a.bg_confidence > 0.3 {
        return bg_color(a, s);
    }
    let mut m = [0.0f64; 3];
    for c in &a.rgb {
        for k in 0..3 {
            m[k] += c[k] as f64;
        }
    }
    let n = a.rgb.len() as f64;
    rgba(Mapper::new(a, s).map([(m[0] / n) as f32, (m[1] / n) as f32, (m[2] / n) as f32]))
}

/// Leave the backdrop unpainted? Only when the user asked for a different background.
fn skip_bg(a: &Analysis, s: &Settings, x: f32, y: f32) -> bool {
    s.background != Background::Auto && a.is_bg_px(s, a.idx(x, y))
}

/// Outline of a line whose half-width changes along the way.
fn ribbon(spine: &[[f32; 2]], half: &dyn Fn(usize) -> f32) -> Vec<[f32; 2]> {
    let n = spine.len();
    let (mut left, mut right) = (Vec::with_capacity(2 * n), Vec::with_capacity(n));
    for i in 0..n {
        let (p, q) = (spine[i.saturating_sub(1)], spine[(i + 1).min(n - 1)]);
        let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
        let l = (dx * dx + dy * dy).sqrt().max(1e-4);
        let (nx, ny, r) = (-dy / l, dx / l, half(i));
        left.push([spine[i][0] + nx * r, spine[i][1] + ny * r]);
        right.push([spine[i][0] - nx * r, spine[i][1] - ny * r]);
    }
    right.reverse();
    left.extend(right);
    left
}

fn both_ways(flow: &Flow, p: [f32; 2], len: f32, step: f32, stop: &dyn Fn([f32; 2], f32) -> bool) -> Vec<[f32; 2]> {
    let mut v = flow.trace(p, -1.0, len * 0.5, step, stop);
    v.reverse();
    v.push(p);
    v.extend(flow.trace(p, 1.0, len * 0.5, step, stop));
    v
}

fn shuffle<T>(v: &mut [T], rng: &mut Rng) {
    for i in (1..v.len()).rev() {
        v.swap(i, rng.range(i + 1));
    }
}

/// Grid of jittered start points in random painting order.
fn starts(a: &Analysis, gap: f32, rng: &mut Rng) -> Vec<[f32; 2]> {
    let (nx, ny) = ((a.w as f32 / gap).ceil() as usize, (a.h as f32 / gap).ceil() as usize);
    let mut v = Vec::with_capacity(nx * ny);
    for y in 0..ny {
        for x in 0..nx {
            v.push([(x as f32 + rng.f32()) * gap, (y as f32 + rng.f32()) * gap]);
        }
    }
    shuffle(&mut v, rng);
    v
}

/// Shift lightness and hue a little, different for every stroke.
fn vary(c: [f32; 3], amount: f32, r: [f32; 3]) -> [f32; 3] {
    let mut l = rgb_to_lab(c);
    l[0] = (l[0] + (r[0] - 0.5) * 26.0 * amount).clamp(0.0, 100.0);
    let hue = (r[1] - 0.5) * 1.3 * amount;
    let boost = 1.0 + r[2] * 0.7 * amount;
    let (x, y) = (l[1] * boost, l[2] * boost);
    l[1] = x * hue.cos() - y * hue.sin() + (r[1] - 0.5) * 14.0 * amount;
    l[2] = x * hue.sin() + y * hue.cos() + (r[2] - 0.5) * 14.0 * amount;
    lab_to_rgb(l)
}

/// Painting in layers (after Hertzmann): a wide brush covers everything, then ever smaller brushes
/// repaint only where the picture still differs from what the wider brush could show.
pub fn strokes(a: &Analysis, s: &Settings) -> Scene {
    let (w, h, unit) = (a.w, a.h, a.unit);
    let mapper = Mapper::new(a, s);
    let flow = Flow::new(a, 6.0 * unit, s.follow, s.angle.to_radians(), s.seed);
    let mut rng = Rng::new(s.seed);
    let mut shapes = Vec::new();
    let mut coarser: Option<Vec<[f32; 3]>> = None;
    let detail = s.detail.clamp(0.0, 1.0);
    // underpainting: flat dabs, so no bare canvas shows between strokes
    let pitch = (s.stroke_width * 0.9 * unit).max(3.0);
    let under = blur_rgb(&a.rgb, w, h, pitch * 0.3);
    for y in 0..=(h as f32 / pitch) as usize {
        for x in 0..=(w as f32 / pitch) as usize {
            let p = [(x as f32 + 0.5 * (y % 2) as f32) * pitch, (y as f32 + 0.5) * pitch];
            if !skip_bg(a, s, p[0], p[1]) {
                let c = vary(mapper.map(under[a.idx(p[0], p[1])]), s.jitter * 0.6, [rng.f32(), rng.f32(), rng.f32()]);
                shapes.push(Shape { geom: Geom::Circle(p, pitch * 0.72), fill: Some(rgba(c)), stroke: None });
            }
        }
    }
    let ratio = (s.stroke_length / s.stroke_width.max(1.0)).clamp(1.2, 30.0);
    for layer in 0..4 {
        let width = s.stroke_width * 0.5f32.powi(layer) * unit;
        if layer > 0 && (width < 1.6 * unit || detail < 0.02) {
            break;
        }
        let width = width.max(1.5);
        let len = width * ratio;
        let refs = blur_rgb(&a.rgb, w, h, width * 0.35);
        let need = (22.0 - 18.0 * detail).max(3.0);
        let gap = (width * len).sqrt() * if layer == 0 { 0.42 } else { 0.5 };
        let step = (width * 0.4).max(1.0);
        let jobs: Vec<([f32; 2], u64)> = starts(a, gap, &mut rng).into_iter().map(|p| (p, rng.next_u64())).collect();
        let made: Vec<Vec<Shape>> = jobs
            .par_iter()
            .map(|&(p, sd)| {
                let i = a.idx(p[0], p[1]);
                if skip_bg(a, s, p[0], p[1]) {
                    return Vec::new();
                }
                let base = refs[i];
                let lab = rgb_to_lab(base);
                if let Some(c) = &coarser {
                    if lab_dist2(rgb_to_lab(c[i]), lab) < need * need {
                        return Vec::new();
                    }
                }
                let mut r = Rng::new(sd);
                // stop a stroke once it would carry its colour into a different area
                let stop = |q: [f32; 2], done: f32| {
                    skip_bg(a, s, q[0], q[1]) || (done > width * 0.8 && lab_dist2(rgb_to_lab(refs[a.idx(q[0], q[1])]), lab) > 14.0 * 14.0)
                };
                let spine = both_ways(&flow, p, len * (0.7 + 0.6 * r.f32()), step, &stop);
                if spine.len() < 3 {
                    return Vec::new();
                }
                let c = vary(mapper.map(base), s.jitter, [r.f32(), r.f32(), r.f32()]);
                let n = spine.len() as f32 - 1.0;
                let press = 0.8 + 0.4 * r.f32();
                let lean = 0.3 + 0.4 * r.f32(); // where along the stroke the brush presses hardest
                let half = |k: usize| {
                    let t = k as f32 / n;
                    let t = if t < lean { t / lean } else { (1.0 - t) / (1.0 - lean) };
                    width * 0.5 * press * (0.3 + 0.7 * (t * std::f32::consts::FRAC_PI_2).sin().sqrt())
                };
                let mut out = vec![Shape { geom: Geom::Poly(ribbon(&spine, &half)), fill: Some(rgba(c)), stroke: None }];
                // a few bristle streaks in slightly different paint
                if width > 4.0 * unit && spine.len() > 4 {
                    for _ in 0..3 {
                        let side = (r.f32() - 0.5) * 1.3;
                        let line: Vec<[f32; 2]> = ribbon(&spine, &|k| half(k) * side)[..spine.len()].to_vec();
                        let (from, to) = (r.range(line.len() / 3 + 1), line.len() - r.range(line.len() / 3 + 1));
                        let mut l = rgb_to_lab(c);
                        l[0] = (l[0] + (r.f32() - 0.5) * 16.0).clamp(0.0, 100.0);
                        let mut k = rgba(lab_to_rgb(l));
                        k[3] = 150;
                        out.push(Shape { geom: Geom::Path(line[from..to].to_vec()), fill: None, stroke: Some((k, width * 0.1)) });
                    }
                }
                out
            })
            .collect();
        shapes.extend(made.into_iter().flatten());
        coarser = Some(refs);
    }
    Scene::Vector(VectorScene { w, h, bg: ground(a, s), shapes, layered: true })
}

/// Embroidery: straight stitches laid side by side; each has a shaded and a shiny side.
pub fn threads(a: &Analysis, s: &Settings) -> Scene {
    let unit = a.unit;
    let width = (s.stroke_width * unit).max(1.5);
    let len = (s.stroke_length * unit).max(width * 2.0);
    let mapper = Mapper::new(a, s);
    let flow = Flow::new(a, 8.0 * unit, s.follow, s.angle.to_radians(), s.seed);
    let refs = blur_rgb(&a.rgb, a.w, a.h, width * 0.4);
    let mut rng = Rng::new(s.seed);
    let gap = (width * len).sqrt() * 0.55;
    let jobs: Vec<([f32; 2], u64)> = starts(a, gap, &mut rng).into_iter().map(|p| (p, rng.next_u64())).collect();
    let light = s.light.light_angle.to_radians();
    let shapes = jobs
        .par_iter()
        .flat_map_iter(|&(p, sd)| {
            if skip_bg(a, s, p[0], p[1]) {
                return Vec::new();
            }
            let mut r = Rng::new(sd);
            let ang = flow.angle(p[0], p[1]) + (r.f32() - 0.5) * 0.12;
            let (dx, dy) = (ang.cos(), ang.sin());
            let base = refs[a.idx(p[0], p[1])];
            let lab = rgb_to_lab(base);
            // stitches end at colour borders
            let reach = |sg: f32| {
                let max = len * 0.5 * (0.75 + 0.5 * hash01(sd, sg.to_bits() as u64, 5));
                let mut t = width * 0.5;
                while t < max {
                    let q = [p[0] + dx * sg * t, p[1] + dy * sg * t];
                    if skip_bg(a, s, q[0], q[1]) || lab_dist2(rgb_to_lab(refs[a.idx(q[0], q[1])]), lab) > 16.0 * 16.0 {
                        break;
                    }
                    t += width * 0.5;
                }
                t
            };
            let (m, n) = (reach(-1.0), reach(1.0));
            let (p0, p1) = ([p[0] - dx * m, p[1] - dy * m], [p[0] + dx * n, p[1] + dy * n]);
            let c = rgb_to_lab(vary(mapper.map(base), s.jitter * 0.6, [r.f32(), r.f32(), r.f32()]));
            let tone = |dl: f32| rgba(lab_to_rgb([(c[0] + dl).clamp(0.0, 100.0), c[1], c[2]]));
            // side of the thread that faces the light (screen y points down)
            let side = if -dy * light.cos() - dx * light.sin() > 0.0 { 1.0 } else { -1.0 };
            let off = |k: f32, q: [f32; 2]| [q[0] - dy * side * width * k, q[1] + dx * side * width * k];
            let inner = |t: f32| [p0[0] + (p1[0] - p0[0]) * t, p0[1] + (p1[1] - p0[1]) * t];
            vec![
                Shape { geom: Geom::Line(p0, p1), fill: None, stroke: Some((tone(-20.0), width)) },
                Shape { geom: Geom::Line(off(0.08, p0), off(0.08, p1)), fill: None, stroke: Some((tone(0.0), width * 0.72)) },
                Shape { geom: Geom::Line(off(0.18, inner(0.2)), off(0.18, inner(0.8))), fill: None, stroke: Some((tone(14.0), width * 0.22)) },
            ]
        })
        .collect();
    Scene::Vector(VectorScene { w: a.w, h: a.h, bg: ground(a, s), shapes, layered: true })
}

/// Stippling and pointillism: spacing and dot size follow tone and detail.
pub fn dots(a: &Analysis, s: &Settings) -> Scene {
    let dot = (s.cell * a.unit).max(1.8);
    let t = Tone::new(a, s, dot * 0.3);
    let k = s.tone.clamp(0.0, 1.0);
    // full cover paints the true colours; tone-driven dots use colours that stand out from the paper
    let mapper = Mapper::new(a, s);
    let full = blur_rgb(&a.rgb, a.w, a.h, dot * 0.3);
    let imp = a.importance(s);
    let det = s.detail.clamp(0.0, 1.0) * 0.45;
    // even cover overlaps slightly, tone-driven dots stay apart
    let base = dot * (0.62 + 0.38 * k);
    let spacing = |p: [f32; 2]| {
        let q = t.ink_at(p[0], p[1]);
        let fine = 1.0 - det * sample(&imp, a.w, a.h, p[0], p[1]);
        base * fine * (1.0 + k * 3.2 * (1.0 - q).powi(2))
    };
    let pts = points::scatter(a.w, a.h, s.seed, base * (1.0 - det), &spacing);
    let mut order: Vec<usize> = (0..pts.len()).collect();
    shuffle(&mut order, &mut Rng::new(s.seed ^ 5));
    let shapes = order
        .par_iter()
        .filter_map(|&i| {
            let p = pts[i];
            let q = t.ink_at(p[0], p[1]);
            if q < 0.06 * k || skip_bg(a, s, p[0], p[1]) {
                return None;
            }
            let fine = 1.0 - det * sample(&imp, a.w, a.h, p[0], p[1]);
            let r = [0, 1, 2, 3].map(|n| hash01(i as u64, n, s.seed));
            let rad = dot * 0.5 * fine * (1.0 - k * 0.55 * (1.0 - q)) * (0.85 + 0.3 * r[3]);
            let mut c = t.color_at(p[0], p[1]);
            if t.single.is_none() {
                if k < 0.5 {
                    c = mapper.map(sample_rgb(&full, a.w, a.h, p[0], p[1]));
                }
                c = vary(c, s.jitter, [r[0], r[1], r[2]]);
            }
            Some(Shape { geom: Geom::Circle(p, rad), fill: Some(rgba(c)), stroke: None })
        })
        .collect();
    let bg = if k < 0.5 { ground(a, s) } else { bg_color(a, s) };
    Scene::Vector(VectorScene { w: a.w, h: a.h, bg, shapes, layered: true })
}

/// Evenly spaced streamlines, thicker where there is more ink.
pub fn flow_lines(a: &Analysis, s: &Settings) -> Scene {
    let unit = a.unit;
    let gap = (s.cell * unit).max(2.5);
    let t = Tone::new(a, s, gap * 0.4);
    let flow = Flow::new(a, 12.0 * unit, s.follow, s.angle.to_radians(), s.seed);
    let mut rng = Rng::new(s.seed);
    let mut grid = points::PGrid::new(a.w, a.h, gap);
    let step = (gap * 0.35).max(1.0);
    let lw = (s.line_width * unit).max(0.4);
    let mut shapes = Vec::new();
    for p in starts(a, gap * 0.8, &mut rng) {
        let blocked = |q: [f32; 2]| q[0] < 0.0 || q[1] < 0.0 || grid.near(q, gap * 0.7) || t.ink_at(q[0], q[1]) < 0.05;
        if grid.near(p, gap) || blocked(p) {
            continue;
        }
        let line = both_ways(&flow, p, (s.stroke_length * unit * 8.0).max(gap * 8.0), step, &|q, _| blocked(q));
        if (line.len() as f32) * step < gap * 2.5 {
            continue;
        }
        for q in &line {
            grid.insert([q[0].max(0.0), q[1].max(0.0)]);
        }
        // cut into short pieces so the colour can change along the line
        let n = line.len();
        let half = |k: usize| {
            let end = (k.min(n - 1 - k) as f32 / 4.0).min(1.0);
            lw * (0.2 + 0.9 * t.ink_at(line[k][0], line[k][1])) * (0.3 + 0.7 * end)
        };
        let piece = if t.single.is_some() { n } else { 10 };
        let mut i = 0;
        while i + 1 < n {
            let j = (i + piece).min(n - 1);
            let m = line[(i + j) / 2];
            let c = rgba(t.color_at(m[0], m[1]));
            shapes.push(Shape { geom: Geom::Poly(ribbon(&line[i..=j], &|k| half(i + k))), fill: Some(c), stroke: None });
            i = j;
        }
    }
    Scene::Vector(VectorScene { w: a.w, h: a.h, bg: bg_color(a, s), shapes, layered: true })
}

/// Rows of lines raised by brightness; nearer rows hide the ones behind.
pub fn ridges(a: &Analysis, s: &Settings) -> Scene {
    let unit = a.unit;
    let gap = (s.cell * unit).max(2.5);
    let t = Tone::new(a, s, gap * 0.35);
    let lw = (s.line_width * unit).max(0.4);
    let bg = bg_color(a, s);
    let lift = gap * 4.0;
    let step = (1.6 * unit).max(1.0);
    let n = (a.w as f32 / step).ceil() as usize + 1;
    let mut shapes = Vec::new();
    let mut y = gap;
    while y < a.h as f32 + lift {
        let line: Vec<[f32; 2]> = (0..=n)
            .map(|i| i as f32 * step)
            .map(|x| [x, y - lift * t.ink_at(x, y) - (vnoise(x / (5.0 * unit), y, s.seed as u32) - 0.5) * gap * 0.15])
            .collect();
        if bg[3] > 0 {
            let mut hide = line.clone();
            hide.push([n as f32 * step, y + gap]);
            hide.push([0.0, y + gap]);
            shapes.push(Shape { geom: Geom::Poly(hide), fill: Some(bg), stroke: None });
        }
        match t.single {
            Some(c) => shapes.push(Shape { geom: Geom::Path(line), fill: None, stroke: Some((rgba(c), lw)) }),
            None => {
                for i in (0..line.len() - 1).step_by(6) {
                    let seg = line[i..=(i + 6).min(line.len() - 1)].to_vec();
                    let c = rgba(t.color_at(seg[seg.len() / 2][0], y));
                    shapes.push(Shape { geom: Geom::Path(seg), fill: None, stroke: Some((c, lw)) });
                }
            }
        }
        y += gap;
    }
    Scene::Vector(VectorScene { w: a.w, h: a.h, bg, shapes, layered: true })
}
