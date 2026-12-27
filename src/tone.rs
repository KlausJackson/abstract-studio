//! Geometry made pixel by pixel from light and dark: smooth photo, halftone, sketch, hatching.
//! These are formulas evaluated at output size, so they stay crisp at any export size.

use crate::analysis::Analysis;
use crate::fields::*;
use crate::palette::Mapper;
use crate::scene::*;
use crate::settings::*;
use crate::styles::bg_color;
use crate::util::*;
use rayon::prelude::*;

/// Light/dark of the photo turned into "how much ink goes here".
pub struct Tone {
    pub w: usize,
    pub h: usize,
    /// Recoloured photo.
    pub color: Vec<[f32; 3]>,
    /// 0 = bare paper, 1 = full ink. On dark paper bright areas get the ink.
    pub ink: Vec<f32>,
    pub paper: [f32; 4],
    /// One ink colour, or None = colours from the image.
    pub single: Option<[f32; 3]>,
}

impl Tone {
    pub fn new(a: &Analysis, s: &Settings, sigma: f32) -> Tone {
        let (w, h) = (a.w, a.h);
        let bg = bg_color(a, s);
        let paper = [bg[0] as f32 / 255.0, bg[1] as f32 / 255.0, bg[2] as f32 / 255.0, bg[3] as f32 / 255.0];
        let single = (s.line_color == LineColor::Single).then(|| from_u8(s.outline_color));
        let paper_l = rgb_to_lab([paper[0], paper[1], paper[2]])[0];
        // see-through paper: decide by the ink colour instead
        let dark_paper = match (bg[3], single) {
            (0, Some(c)) => rgb_to_lab(c)[0] > 50.0,
            (0, None) => false,
            _ => paper_l < 50.0,
        };
        let mapper = Mapper::new(a, s);
        let src = blur_rgb(&a.rgb, w, h, sigma);
        let color: Vec<[f32; 3]> = src.par_iter().map(|&c| mapper.map(c)).collect();
        let light: Vec<f32> = color.par_iter().map(|&c| rgb_to_lab(c)[0]).collect();
        let (lo, hi) = (percentile(&light, 0.01), percentile(&light, 0.99));
        let ink = (0..w * h)
            .into_par_iter()
            .map(|i| {
                if a.is_bg_px(s, i) {
                    return 0.0;
                }
                let t = ((light[i] - lo) / (hi - lo).max(1.0)).clamp(0.0, 1.0);
                if dark_paper {
                    t
                } else {
                    1.0 - t
                }
            })
            .collect();
        // image colours must stay readable on the paper
        let color = color
            .into_par_iter()
            .map(|c| {
                let mut l = rgb_to_lab(c);
                l[0] = if dark_paper { l[0].max(45.0) } else { l[0].min(72.0) };
                lab_to_rgb(l)
            })
            .collect();
        Tone { w, h, color, ink, paper, single }
    }
    pub fn ink_at(&self, x: f32, y: f32) -> f32 {
        sample(&self.ink, self.w, self.h, x - 0.5, y - 0.5)
    }
    pub fn color_at(&self, x: f32, y: f32) -> [f32; 3] {
        self.single.unwrap_or_else(|| sample_rgb(&self.color, self.w, self.h, x - 0.5, y - 0.5))
    }
    /// Lay ink over the paper; `k` = coverage 0..1.
    fn over_paper(&self, c: [f32; 3], k: f32) -> [f32; 4] {
        let k = k.clamp(0.0, 1.0);
        let p = self.paper;
        let a = k + p[3] * (1.0 - k);
        if a <= 0.0 {
            return [0.0; 4];
        }
        let m = |i: usize| (c[i] * k + p[i] * p[3] * (1.0 - k)) / a;
        [m(0), m(1), m(2), a]
    }
}

pub fn photo(a: &Analysis, s: &Settings) -> Scene {
    let (w, h) = (a.w, a.h);
    let mut px = a.rgb.clone();
    let k = s.abstraction.clamp(0.0, 1.0);
    if k > 0.01 {
        let flow = Flow::new(a, 3.0 * a.unit, 1.0, 0.8, s.seed);
        let r = ((1.5 + 9.0 * k) * a.unit).max(1.5);
        for _ in 0..if k > 0.5 { 2 } else { 1 } {
            px = kuwahara(&px, w, h, &flow, r);
        }
    }
    let mapper = Mapper::new(a, s);
    let bg = bg_color(a, s);
    // swap the backdrop only when the user picked another background
    let hide: Option<Vec<f32>> = (a.clean_bg_active(s) && s.background != Background::Auto).then(|| {
        let m: Vec<f32> = (0..w * h).map(|i| a.is_bg_px(s, i) as u8 as f32).collect();
        blur(&m, w, h, 0.8)
    });
    let mut img = image::RgbaImage::new(w as u32, h as u32);
    img.as_mut().par_chunks_mut(4).enumerate().for_each(|(i, o)| {
        let mut c = mapper.map(px[i]);
        let mut al = 1.0;
        if let Some(m) = &hide {
            let t = m[i];
            if bg[3] == 0 {
                al = 1.0 - t;
            } else {
                for k in 0..3 {
                    c[k] += (bg[k] as f32 / 255.0 - c[k]) * t;
                }
            }
        }
        let u = to_u8(c);
        o.copy_from_slice(&[u[0], u[1], u[2], (al * 255.0) as u8]);
    });
    Scene::Raster(img)
}

/// Coverage of one print screen at (x, y). `q` gives the ink amount at a position.
fn screen(kind: Screen, x: f32, y: f32, cell: f32, ang: f32, px: f32, q: &dyn Fn(f32, f32) -> f32) -> (f32, [f32; 2]) {
    let (c, s) = (ang.cos(), ang.sin());
    let (u, v) = ((x * c + y * s) / cell, (y * c - x * s) / cell);
    let back = |u: f32, v: f32| [(u * c - v * s) * cell, (u * s + v * c) * cell];
    let aa = (px / cell * 0.7).max(1e-3);
    let edge = |d: f32| (0.5 - d / (2.0 * aa)).clamp(0.0, 1.0); // d < 0 = inside
    if kind == Screen::Line {
        let vc = v.floor() + 0.5;
        let half = q(x, y) * 0.5;
        return (if half < 0.02 { 0.0 } else { edge((v - vc).abs() - half) }, [x, y]);
    }
    let mut best = (0.0f32, back(u.floor() + 0.5, v.floor() + 0.5));
    for j in -1..=1 {
        for i in -1..=1 {
            let (cu, cv) = (u.floor() + i as f32 + 0.5, v.floor() + j as f32 + 0.5);
            let p = back(cu, cv);
            let t = q(p[0], p[1]);
            if t < 0.015 {
                continue;
            }
            let d = if kind == Screen::Square {
                (u - cu).abs().max((v - cv).abs()) - 0.5 * t.sqrt()
            } else {
                // radius for an area of t; the darkest cells grow until they close up
                ((u - cu).powi(2) + (v - cv).powi(2)).sqrt() - (t / std::f32::consts::PI).sqrt() * (1.0 + 0.25 * t * t)
            };
            let k = edge(d);
            if k > best.0 {
                best = (k, p);
            }
        }
    }
    best
}

pub fn halftone(a: &Analysis, s: &Settings) -> Scene {
    let cell = (s.cell * a.unit).max(2.5);
    let t = Tone::new(a, s, cell * 0.25);
    let (kind, ang) = (s.screen, s.angle.to_radians());
    let (w, h) = (a.w, a.h);
    if kind == Screen::Cmyk {
        let mapper = Mapper::new(a, s);
        // ink amounts per plate
        let cmyk: Vec<[f32; 4]> = blur_rgb(&a.rgb, w, h, cell * 0.2)
            .par_iter()
            .enumerate()
            .map(|(i, &c)| {
                if a.is_bg_px(s, i) && s.background != Background::Auto {
                    return [0.0; 4];
                }
                let c = mapper.map(c);
                let k = (1.0 - c[0].max(c[1]).max(c[2])) * 0.85;
                let f = |v: f32| ((1.0 - v - k) / (1.0 - k).max(0.05)).clamp(0.0, 1.0);
                [f(c[0]), f(c[1]), f(c[2]), k]
            })
            .collect();
        let plates: Vec<Vec<f32>> = (0..4).map(|k| cmyk.par_iter().map(|p| p[k]).collect()).collect();
        let paper = if s.background == Background::Auto { [0.98, 0.96, 0.91, 1.0] } else { t.paper };
        const INK: [[f32; 3]; 4] = [[0.0, 0.68, 0.94], [0.93, 0.0, 0.55], [1.0, 0.95, 0.0], [0.1, 0.09, 0.11]];
        let turn = [15.0f32, 75.0, 0.0, 45.0].map(|d| d.to_radians() + ang - 45f32.to_radians());
        let f = move |x: f32, y: f32, px: f32| {
            let (mut c, mut al) = ([paper[0], paper[1], paper[2]], paper[3]);
            if al == 0.0 {
                c = [1.0; 3];
            }
            for k in 0..4 {
                let q = |x: f32, y: f32| sample(&plates[k], w, h, x - 0.5, y - 0.5);
                let cov = screen(Screen::Dot, x, y, cell, turn[k], px, &q).0;
                for i in 0..3 {
                    c[i] *= 1.0 - cov * (1.0 - INK[k][i]);
                }
                al = al.max(cov);
            }
            [c[0], c[1], c[2], al]
        };
        return Scene::Shader(ShaderScene { w, h, f: Box::new(f) });
    }
    let f = move |x: f32, y: f32, px: f32| {
        let (k, p) = screen(kind, x, y, cell, ang, px, &|x, y| t.ink_at(x, y));
        t.over_paper(t.color_at(p[0], p[1]), k)
    };
    Scene::Shader(ShaderScene { w, h, f: Box::new(f) })
}

pub fn sketch(a: &Analysis, s: &Settings) -> Scene {
    let mut t = Tone::new(a, s, 0.7 * a.unit);
    if t.paper[3] > 0.0 && rgb_to_lab([t.paper[0], t.paper[1], t.paper[2]])[0] > 50.0 {
        // light areas still get faint shading, and pale colours are drawn because they are colours
        let colored = t.single.is_none();
        for (q, c) in t.ink.iter_mut().zip(&t.color) {
            if *q > 0.0 {
                let l = rgb_to_lab(*c);
                let chroma = if colored { ((l[1] * l[1] + l[2] * l[2]).sqrt() / 60.0).min(1.0) } else { 0.0 };
                *q = q.powf(0.78).max(0.62 * chroma.sqrt());
            }
        }
    }
    let soft = s.softness.clamp(0.0, 1.0);
    let flow = Flow::new(a, 9.0 * a.unit, s.follow, s.angle.to_radians(), s.seed);
    let (unit, seed) = (a.unit, s.seed as u32);
    let width = (s.stroke_width / 14.0).clamp(0.4, 4.0);
    let grain = (1.0 + 0.9 * soft) * width;
    let len = (s.stroke_length * 0.35).clamp(4.0, 60.0);
    let f = move |x: f32, y: f32, _px: f32| {
        let q = t.ink_at(x, y);
        if q < 0.02 {
            return t.over_paper([0.0; 3], 0.0);
        }
        let (u, v) = (x / unit, y / unit);
        let ang = flow.angle(x, y);
        let edge = 0.16 + 0.3 * soft;
        // a pass of strokes leaves marks wherever the grain is lower than the pressure
        let pass = |ang: f32, press: f32, sd: u32| {
            let n = streak(u, v, ang, grain, len, seed ^ sd);
            smoothstep(n - edge, n + edge, press)
        };
        let mut k = pass(ang, q * 1.05 - 0.05, 1) * (0.45 + 0.5 * q);
        if q > 0.35 {
            let k2 = pass(ang + 0.6, (q - 0.35) * 1.5, 2) * 0.75; // second layer, slightly turned
            k = 1.0 - (1.0 - k) * (1.0 - k2);
        }
        // the tooth of the paper stays bare unless pressed hard
        let tooth = fbm(u / (1.6 + soft), v / (1.6 + soft), 2, seed ^ 3);
        k *= smoothstep(0.0, 0.35 + 0.35 * soft, q * 1.3 + tooth - 0.45);
        // charcoal is smudged by hand
        k += (q * q * 0.75 - k) * soft * 0.35;
        t.over_paper(t.color_at(x, y), k)
    };
    Scene::Shader(ShaderScene { w: a.w, h: a.h, f: Box::new(f) })
}

pub fn cross_hatch(a: &Analysis, s: &Settings) -> Scene {
    let t = Tone::new(a, s, 1.2 * a.unit);
    let gap = (s.cell * a.unit).max(2.5);
    let (unit, seed, base) = (a.unit, s.seed as u32, s.angle.to_radians());
    let lw = (s.line_width * unit).max(0.4);
    let f = move |x: f32, y: f32, px: f32| {
        let q = t.ink_at(x, y);
        let mut k = 0.0f32;
        for (i, turn) in [0.0f32, 1.45, 0.72, 2.2].into_iter().enumerate() {
            let over = q - (0.14 + 0.2 * i as f32);
            if over <= 0.0 {
                break;
            }
            let ang = base + turn;
            let (c, sn) = (ang.cos(), ang.sin());
            let (u, v) = (x * c + y * sn, y * c - x * sn);
            // hand wobble, different for every line
            let v = v + (vnoise(u / (60.0 * unit), v / (gap * 3.0), seed ^ i as u32) - 0.5) * gap * 0.9;
            let line = (v / gap).floor();
            let d = (v - (line + 0.5) * gap).abs();
            // lines get thinner, then lift off, where the tone runs out
            let lift = vnoise(u / (14.0 * unit), line, seed ^ (40 + i as u32)) * 0.12;
            let half = lw * 0.5 * smoothstep(0.0, 0.18, over - lift) * (0.8 + 1.2 * q);
            if half > 0.05 * unit {
                k = k.max((0.5 - (d - half) / px.max(0.6 * unit)).clamp(0.0, 1.0));
            }
        }
        t.over_paper(t.color_at(x, y), k)
    };
    Scene::Shader(ShaderScene { w: a.w, h: a.h, f: Box::new(f) })
}
