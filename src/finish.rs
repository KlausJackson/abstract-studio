//! From drawing to finished picture. The geometry (scene.rs) is drawn at output size, then:
//!
//!   ink lines -> distortion -> pigment -> texture -> lighting -> margin -> glitch -> mix with a second look
//!
//! Every size is in px per 1000 px of the long side, so preview and export match.

use crate::analysis::Analysis;
use crate::fields::*;
use crate::scene::Scene;
use crate::settings::*;
use crate::util::*;
use image::RgbaImage;
use rayon::prelude::*;
use std::sync::Arc;

/// Finished drawings that can be reused while only the finish changes.
#[derive(Default)]
pub struct Cache(Vec<(Settings, Arc<Scene>)>);

impl Cache {
    pub fn clear(&mut self) {
        self.0.clear();
    }
    fn scene(&mut self, a: &Analysis, s: &Settings) -> Arc<Scene> {
        let key = s.drawing_key();
        if let Some(i) = self.0.iter().position(|c| c.0 == key) {
            let hit = self.0.remove(i);
            self.0.push(hit);
        } else {
            let scene = Arc::new(crate::styles::build(a, s));
            if self.0.len() >= 2 {
                self.0.remove(0); // room for this look and the one it is mixed with
            }
            self.0.push((key, scene));
        }
        self.0.last().unwrap().1.clone()
    }
}

/// Everything needed to draw the picture at any size.
pub struct Artwork {
    scene: Arc<Scene>,
    s: Settings,
    w: usize,
    h: usize,
    ink: Option<Vec<f32>>,
    flow: Option<Flow>,
    /// Colour of the bare margin.
    margin: [f32; 4],
    /// Second look and where it shows.
    mix: Option<(Box<Artwork>, Vec<f32>)>,
}

impl Artwork {
    pub fn new(a: &Analysis, s: &Settings, cache: &mut Cache) -> Artwork {
        let mut art = Artwork::single(a, s, cache);
        if let Some(look) = s.mix.look.and_then(|k| crate::looks::find(k).ok()) {
            if s.mix.amount > 0.001 {
                let other = look.settings(s);
                art.mix = Some((Box::new(Artwork::single(a, &other, cache)), mask(a, s)));
            }
        }
        art
    }

    fn single(a: &Analysis, s: &Settings, cache: &mut Cache) -> Artwork {
        let scene = cache.scene(a, s);
        let ink = (s.comp.ink > 0.001).then(|| {
            let flow = Flow::new(a, (2.5 * a.unit).max(1.5), 1.0, 0.0, s.seed);
            ink_field(a, &flow, s.comp.ink_width)
        });
        let flow = (s.texture.bristle > 0.001).then(|| Flow::new(a, 6.0 * a.unit, s.follow, s.angle.to_radians(), s.seed));
        let margin = match s.background {
            Background::Auto => [0.98, 0.965, 0.93, 1.0],
            _ => crate::styles::bg_color(a, s).map(|v| v as f32 / 255.0),
        };
        Artwork { scene, s: s.clone(), w: a.w, h: a.h, ink, flow, margin, mix: None }
    }

    /// Work size.
    pub fn size(&self) -> (usize, usize) {
        (self.w, self.h)
    }
    pub fn shape_count(&self) -> usize {
        self.scene.shape_count()
    }
    /// The bare drawing as SVG (texture, lighting, composition are pixels and can't be included).
    pub fn svg(&self, w: u32, h: u32) -> Option<String> {
        self.scene.svg(w, h)
    }

    pub fn render(&self, out_w: u32, out_h: u32) -> RgbaImage {
        let (out_w, out_h) = (out_w.max(1), out_h.max(1));
        let mut img = self.scene.render(out_w, out_h);
        self.draw_ink(&mut img);
        let c = &self.s.comp;
        if c.wobble > 0.001 || c.swirl.abs() > 0.001 || c.kaleido > 0 {
            img = distort(&img, c, self.s.seed as u32);
        }
        self.surface(&mut img);
        if c.glitch > 0.001 {
            img = glitch(&img, c.glitch_kind, c.glitch.min(1.0), self.s.seed as u32);
        }
        if let Some((other, mask)) = &self.mix {
            let top = other.render(out_w, out_h);
            blend(&mut img, &top, &self.s.mix, mask, self.w, self.h);
        }
        img
    }

    fn draw_ink(&self, img: &mut RgbaImage) {
        let Some(field) = &self.ink else { return };
        let amount = self.s.comp.ink.clamp(0.0, 1.0);
        let col = from_u8(self.s.comp.ink_color);
        // more ink = weaker edges get a line too
        let lo = 0.034 - 0.026 * amount;
        let (w, h) = (self.w, self.h);
        let k = w as f32 / img.width() as f32;
        let soft = 0.012 * k.clamp(0.3, 1.0);
        each_pixel(img, |x, y, p| {
            let e = sample(field, w, h, (x + 0.5) * k - 0.5, (y + 0.5) * k - 0.5);
            let t = smoothstep(lo, lo + soft, e) * (0.55 + 0.45 * amount);
            if t > 0.0 {
                let al = p[3];
                p[3] = t + al * (1.0 - t);
                for i in 0..3 {
                    p[i] = (col[i] * t + p[i] * al * (1.0 - t)) / p[3];
                }
            }
        });
    }

    /// Pigment, texture, lighting and margin in one pass.
    fn surface(&self, img: &mut RgbaImage) {
        let s = &self.s;
        let (tx, li) = (s.texture, s.light);
        let bumpy = tx.paper > 0.001 || tx.canvas > 0.001 || tx.bristle > 0.001 || tx.glass > 0.001 || tx.cracks > 0.001;
        let lit = li.relief > 0.001 || li.shadow > 0.001 || li.glow > 0.001 || li.vignette > 0.001;
        let pigment = s.wash > 0.001 || s.pooling > 0.001;
        if !bumpy && !lit && !pigment && tx.grain <= 0.001 && s.comp.margin <= 0.001 {
            return;
        }
        let (ow, oh) = (img.width() as usize, img.height() as usize);
        let scale = ow.max(oh) as f32 / 1000.0; // output px per unit
        let seed = s.seed as u32;

        // soft effects are computed on a small copy of the picture
        let small = Small::new(img, ow, oh);
        let (sw, sh, su, sk) = (small.w, small.h, small.unit, small.w as f32 / ow as f32);
        let lum = (li.relief > 0.001).then(|| blur(&small.lum, sw, sh, 0.7 * su));
        let glow: Option<Vec<[f32; 3]>> = (li.glow > 0.001).then(|| {
            let bright: Vec<[f32; 3]> = small
                .rgb
                .par_iter()
                .map(|c| {
                    let k = smoothstep(0.3, 0.95, c[0].max(c[1]).max(c[2]));
                    [c[0] * k, c[1] * k, c[2] * k]
                })
                .collect();
            let (a, b) = (blur_rgb(&bright, sw, sh, 4.0 * su), blur_rgb(&bright, sw, sh, 18.0 * su));
            a.par_iter().zip(&b).map(|(a, b)| [0, 1, 2].map(|k| a[k] * 0.6 + b[k] * 0.7)).collect()
        });
        let pool: Option<Vec<f32>> = (s.pooling > 0.001).then(|| {
            let l = blur(&small.lum, sw, sh, 0.8 * su);
            let wide = blur(&l, sw, sh, 4.0 * su);
            let (gx, gy) = sobel(&l, sw, sh);
            let g: Vec<f32> = gx.par_iter().zip(&gy).map(|(x, y)| (x * x + y * y).sqrt() * su).collect();
            let top = percentile(&g, 0.97).max(0.02);
            // the rim: on edges, more on their darker side
            (0..g.len()).into_par_iter().map(|i| (g[i] / top).min(1.0) * 0.6 + (wide[i] - l[i]).max(0.0) * 5.0).collect()
        });
        let light = li.light_angle.to_radians();
        let (lx, ly) = (light.cos(), -light.sin()); // towards the light, screen y down
        let shadow: Option<Vec<f32>> = (li.shadow > 0.001).then(|| {
            let l = blur(&small.lum, sw, sh, 0.8 * su);
            let d: Vec<f32> = (0..sw * sh)
                .into_par_iter()
                .map(|i| {
                    let (x, y) = ((i % sw) as f32, (i / sw) as f32);
                    // anything taller on the way to the light?
                    (1..=6)
                        .map(|k| k as f32 * 1.3 * su)
                        .map(|r| (sample(&l, sw, sh, x + lx * r, y + ly * r) - l[i] - 0.02).max(0.0) * 4.0)
                        .fold(0.0f32, f32::max)
                        .min(1.0)
                })
                .collect();
            blur(&d, sw, sh, 1.2 * su)
        });
        let at = |f: &[f32], x: f32, y: f32| sample(f, sw, sh, (x + 0.5) * sk - 0.5, (y + 0.5) * sk - 0.5);

        // height of the surface at every output pixel
        let height: Option<Vec<f32>> = (bumpy || li.relief > 0.001).then(|| {
            let mut hm = vec![0.0f32; ow * oh];
            hm.par_chunks_mut(ow).enumerate().for_each(|(y, row)| {
                for (x, o) in row.iter_mut().enumerate() {
                    let (fx, fy) = (x as f32, y as f32);
                    let (u, v) = (fx / scale, fy / scale);
                    let mut z = 0.0;
                    if tx.paper > 0.001 {
                        z += tx.paper * (fbm(u / 3.4, v / 3.4, 3, seed ^ 11) * 0.9 + vnoise(u / 11.0, v / 2.0, seed ^ 12) * 0.25);
                    }
                    if tx.canvas > 0.001 {
                        z += tx.canvas * weave(u / 4.2, v / 4.2, seed);
                    }
                    if tx.glass > 0.001 {
                        z += tx.glass * (fbm(u / 26.0, v / 26.0, 2, seed ^ 13) * 9.0 + vnoise(u / 7.0, v / 7.0, seed ^ 15));
                    }
                    if let Some(f) = &self.flow {
                        let k = self.w as f32 / ow as f32;
                        z += tx.bristle * 0.9 * streak(u, v, f.angle(fx * k, fy * k), 1.5, 13.0, seed ^ 14);
                    }
                    if tx.cracks > 0.001 {
                        z -= tx.cracks * 1.3 * crack(u, v, seed);
                    }
                    if let Some(l) = &lum {
                        z += li.relief * 9.0 * at(l, fx, fy);
                    }
                    *o = z;
                }
            });
            hm
        });

        let margin = s.comp.margin.max(0.0);
        let bare = self.margin;
        each_pixel(img, |x, y, p| {
            let (u, v) = (x / scale, y / scale);
            let mut c = [p[0], p[1], p[2]];
            if pigment {
                // more pigment darkens and enriches, less lets the paper through
                let mut d = 0.0;
                if s.wash > 0.001 {
                    let flowy = fbm(u / 90.0 + fbm(u / 40.0, v / 40.0, 2, seed ^ 21) * 1.5, v / 90.0, 4, seed ^ 22) - 0.5;
                    let grainy = fbm(u / 5.0, v / 5.0, 2, seed ^ 23) - 0.5;
                    d += s.wash * (flowy * 2.6 + grainy * 0.5);
                    let thin = s.wash * 0.22;
                    c = c.map(|v| 1.0 - (1.0 - v) * (1.0 - thin));
                }
                if let Some(f) = &pool {
                    d += s.pooling * at(f, x, y) * 1.5;
                }
                c = c.map(|v| (v - (v - v * v) * d).clamp(0.0, 1.0));
            }
            if tx.cracks > 0.001 {
                let k = crack(u, v, seed) * tx.cracks * 0.7;
                c = c.map(|v| v * (1.0 - k));
            }
            if let Some(f) = &shadow {
                let k = 1.0 - li.shadow * 0.75 * at(f, x, y).min(1.0);
                c = c.map(|v| v * k);
            }
            if let Some(hm) = &height {
                let (xi, yi) = (x as usize, y as usize);
                let z = |x: usize, y: usize| hm[y.min(oh - 1) * ow + x.min(ow - 1)];
                let gx = (z(xi + 1, yi) - z(xi.saturating_sub(1), yi)) * 0.5 * scale;
                let gy = (z(xi, yi + 1) - z(xi, yi.saturating_sub(1))) * 0.5 * scale;
                // slopes facing the light get brighter
                let n = (1.0 + gx * gx + gy * gy).sqrt();
                let facing = -(gx * lx + gy * ly) / n;
                let k = 1.0 + facing * 0.42;
                c = c.map(|v| (v * k + (facing * 0.05).max(0.0)).clamp(0.0, 1.0));
                if li.gloss > 0.001 {
                    let hi = li.gloss * smoothstep(0.35, 0.95, facing) * 0.6;
                    c = c.map(|v| v + (1.0 - v) * hi);
                }
            }
            if let Some(f) = &glow {
                let g = sample_rgb(f, sw, sh, (x + 0.5) * sk - 0.5, (y + 0.5) * sk - 0.5);
                for i in 0..3 {
                    let a = (g[i] * li.glow * 1.3).min(1.0);
                    c[i] = 1.0 - (1.0 - c[i]) * (1.0 - a);
                }
                p[3] = p[3].max((g[0].max(g[1]).max(g[2]) * li.glow).min(1.0));
            }
            if li.vignette > 0.001 {
                let (dx, dy) = (x / ow as f32 - 0.5, y / oh as f32 - 0.5);
                let k = 1.0 - li.vignette * smoothstep(0.35, 0.8, (dx * dx + dy * dy).sqrt()) * 0.9;
                c = c.map(|v| v * k);
            }
            if tx.grain > 0.001 {
                let n = vnoise(u / 0.9, v / 0.9, seed ^ 31) + hash2((u * 1.2) as i32, (v * 1.2) as i32, seed ^ 32) - 1.0;
                let mid = 0.4 + 0.6 * (1.0 - (c[1] * 2.0 - 1.0).abs());
                c = c.map(|v| (v + n * tx.grain * 0.28 * mid).clamp(0.0, 1.0));
            }
            if margin > 0.001 {
                let near = u.min(v).min((ow as f32 / scale) - u).min((oh as f32 / scale) - v);
                let rough = (fbm(u / 38.0, v / 38.0, 3, seed ^ 41) - 0.5) * margin * 1.4 + (fbm(u / 4.0, v / 4.0, 2, seed ^ 42) - 0.5) * 6.0;
                let t = 1.0 - smoothstep(margin - 1.5, margin + 1.5, near + rough);
                if t > 0.0 {
                    let tex = 1.0 + (fbm(u / 3.4, v / 3.4, 3, seed ^ 11) - 0.5) * 0.16 * tx.paper.min(1.0);
                    for i in 0..3 {
                        c[i] += (bare[i] * tex - c[i]) * t;
                    }
                    p[3] += (bare[3] - p[3]) * t;
                }
            }
            p[..3].copy_from_slice(&c);
        });
    }
}

// ------------------------------------------------------------------ helpers

/// Run `f(x, y, colour 0..1)` on every pixel, in parallel.
fn each_pixel(img: &mut RgbaImage, f: impl Fn(f32, f32, &mut [f32; 4]) + Sync) {
    let row = img.width() as usize * 4;
    img.as_mut().par_chunks_mut(row).enumerate().for_each(|(y, out)| {
        for (x, o) in out.chunks_exact_mut(4).enumerate() {
            let mut p = [o[0], o[1], o[2], o[3]].map(|v| v as f32 / 255.0);
            f(x as f32, y as f32, &mut p);
            for i in 0..4 {
                o[i] = (p[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    });
}

/// The rendered picture averaged down to about 1200 px.
struct Small {
    w: usize,
    h: usize,
    unit: f32,
    rgb: Vec<[f32; 3]>,
    lum: Vec<f32>,
}

impl Small {
    fn new(img: &RgbaImage, ow: usize, oh: usize) -> Small {
        let k = (ow.max(oh) as f32 / 1200.0).max(1.0);
        let (w, h) = (((ow as f32 / k).round() as usize).max(1), ((oh as f32 / k).round() as usize).max(1));
        let px = img.as_raw();
        let mut rgb = vec![[0.0f32; 3]; w * h];
        rgb.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let y0 = y * oh / h;
            let y1 = ((y + 1) * oh / h).max(y0 + 1);
            for (x, o) in row.iter_mut().enumerate() {
                let x0 = x * ow / w;
                let x1 = ((x + 1) * ow / w).max(x0 + 1);
                let (mut c, mut n) = ([0.0f32; 3], 0.0);
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        let i = (yy * ow + xx) * 4;
                        let a = px[i + 3] as f32 / 255.0;
                        for k in 0..3 {
                            c[k] += px[i + k] as f32 / 255.0 * a;
                        }
                        n += 1.0;
                    }
                }
                *o = c.map(|v| v / n);
            }
        });
        let lum = rgb.par_iter().map(luma).collect();
        Small { w, h, unit: w.max(h) as f32 / 1000.0, rgb, lum }
    }
}

fn luma(c: &[f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// Over-under cloth pattern, one thread per unit.
fn weave(u: f32, v: f32, seed: u32) -> f32 {
    let (u, v) = (
        u + (vnoise(v / 9.0, u / 40.0, seed ^ 51) - 0.5) * 0.5,
        v + (vnoise(u / 9.0, v / 40.0, seed ^ 52) - 0.5) * 0.5,
    );
    let (iu, iv) = (u.floor(), v.floor());
    let over = (iu as i32 + iv as i32) & 1 == 0;
    let a = ((u - iu) * std::f32::consts::PI).sin().max(0.0);
    let b = ((v - iv) * std::f32::consts::PI).sin().max(0.0);
    let h = if over { a.sqrt() * (0.6 + 0.4 * b) } else { b.sqrt() * (0.6 + 0.4 * a) };
    h * (0.8 + 0.4 * hash2(iu as i32, iv as i32, seed ^ 53))
}

/// 1 on a crack, 0 elsewhere. Cracks only show up in some areas.
fn crack(u: f32, v: f32, seed: u32) -> f32 {
    let (wx, wy) = (vnoise(u / 9.0, v / 9.0, seed ^ 61) * 0.35, vnoise(u / 9.0, v / 9.0, seed ^ 62) * 0.35);
    let d = crackle(u / 34.0 + wx, v / 34.0 + wy, seed ^ 63);
    let area = smoothstep(0.35, 0.6, fbm(u / 160.0, v / 160.0, 2, seed ^ 64));
    (1.0 - smoothstep(0.008, 0.035, d)) * area
}

/// Bilinear read; outside the picture the border colour continues.
fn read(px: &[u8], w: usize, h: usize, x: f32, y: f32) -> [f32; 4] {
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (u, v) = (x - x0 as f32, y - y0 as f32);
    let g = |x: usize, y: usize, k: usize| px[(y * w + x) * 4 + k] as f32;
    [0, 1, 2, 3].map(|k| ((g(x0, y0, k) * (1.0 - u) + g(x1, y0, k) * u) * (1.0 - v) + (g(x0, y1, k) * (1.0 - u) + g(x1, y1, k) * u) * v) / 255.0)
}

// ------------------------------------------------------------------ distortion

fn distort(src: &RgbaImage, c: &Composition, seed: u32) -> RgbaImage {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let scale = w.max(h) as f32 / 1000.0;
    let px = src.as_raw();
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let reach = w.min(h) as f32 / 2.0;
    let mut out = RgbaImage::new(w as u32, h as u32);
    each_pixel(&mut out, |x, y, p| {
        let (mut dx, mut dy) = (x - cx, y - cy);
        if c.kaleido > 0 {
            let n = c.kaleido.clamp(2, 32) as f32;
            let r = (dx * dx + dy * dy).sqrt();
            let seg = std::f32::consts::TAU / n;
            let t = dy.atan2(dx).rem_euclid(seg);
            let t = t.min(seg - t) - std::f32::consts::FRAC_PI_2;
            // bounce back at the rim so the pattern fills the corners
            let r = r % (2.0 * reach);
            let r = if r > reach { 2.0 * reach - r } else { r };
            dx = r * t.cos();
            dy = r * t.sin();
        }
        if c.swirl.abs() > 0.001 {
            let r = (dx * dx + dy * dy).sqrt() / (reach * 1.3);
            let t = c.swirl * 4.0 * (1.0 - r).max(0.0).powi(2);
            let (s, k) = t.sin_cos();
            (dx, dy) = (dx * k - dy * s, dx * s + dy * k);
        }
        let (mut sx, mut sy) = (cx + dx, cy + dy);
        if c.wobble > 0.001 {
            let (u, v) = (x / scale, y / scale);
            let n = |f: f32, sd: u32| fbm(u / f, v / f, 2, seed ^ sd) - 0.5;
            sx += c.wobble * scale * (n(45.0, 71) * 16.0 + n(9.0, 72) * 6.0);
            sy += c.wobble * scale * (n(45.0, 73) * 16.0 + n(9.0, 74) * 6.0);
        }
        *p = read(px, w, h, sx, sy);
    });
    out
}

// ------------------------------------------------------------------ glitches

fn glitch(src: &RgbaImage, kind: GlitchKind, g: f32, seed: u32) -> RgbaImage {
    let (w, h) = (src.width() as usize, src.height() as usize);
    let scale = w.max(h) as f32 / 1000.0;
    let (uw, uh) = (w as f32 / scale, h as f32 / scale);
    let px = src.as_raw();
    let mut out = RgbaImage::new(w as u32, h as u32);
    // read at unit coordinates
    let get = |u: f32, v: f32| read(px, w, h, u * scale, v * scale);
    // red and blue slide apart
    let split = |u: f32, v: f32, d: f32| {
        let m = get(u, v);
        [get(u - d, v)[0], m[1], get(u + d, v)[2], m[3]]
    };
    each_pixel(&mut out, |x, y, p| {
        let (u, v) = (x / scale, y / scale);
        *p = match kind {
            GlitchKind::Tv => {
                // bulging tube
                let (nx, ny) = (u / uw * 2.0 - 1.0, v / uh * 2.0 - 1.0);
                let b = 0.09 * g;
                let (bx, by) = (nx * (1.0 + b * ny * ny), ny * (1.0 + b * nx * nx));
                let (su, sv) = ((bx + 1.0) * 0.5 * uw, (by + 1.0) * 0.5 * uh);
                let pull = (vnoise(sv / 60.0, 1.0, seed) - 0.5) * 7.0 * g + (hash2((sv / 3.0) as i32, 2, seed) - 0.5) * 2.2 * g;
                let mut c = split(su + pull, sv, 2.6 * g);
                let ghost = get(su - 22.0, sv);
                let line = 0.5 + 0.5 * (sv / 4.0 * std::f32::consts::TAU).cos();
                let roll = 1.0 + 0.22 * g * (1.0 - smoothstep(0.0, 0.16, (sv / uh - 0.68).abs()));
                let snow = hash2((u * 0.9) as i32, (v * 0.9) as i32, seed ^ 3) - 0.5;
                let sub = ((u / 1.4) as i32).rem_euclid(3) as usize;
                for k in 0..3 {
                    let v = c[k] * (1.0 - 0.14 * g) + ghost[k] * 0.14 * g;
                    let phos = if k == sub { 1.0 + 0.35 * g } else { 1.0 - 0.17 * g };
                    c[k] = v * (1.0 - 0.42 * g * line) * phos * roll * (1.0 + 0.3 * g) + snow * 0.16 * g;
                }
                // rounded dark rim
                let rim = (1.0 - smoothstep(0.975, 1.0, bx.abs())) * (1.0 - smoothstep(0.97, 1.0, by.abs()));
                let rim = 1.0 - g * (1.0 - rim);
                [c[0] * rim, c[1] * rim, c[2] * rim, c[3].max(1.0 - rim)]
            }
            GlitchKind::Vhs => {
                let line = (v / 2.2).floor();
                let shake = (hash2(line as i32, 5, seed) - 0.5) * 3.0 * g + (vnoise(v / 22.0, 3.0, seed) - 0.5) * 9.0 * g;
                // tracking error near the bottom, smaller ones elsewhere
                let band = (1.0 - smoothstep(0.0, 0.035, (v / uh - 0.9).abs())).max(smoothstep(0.8, 0.9, vnoise(v / 17.0, 9.0, seed)) * 0.5);
                let su = u + shake + band * (hash2(line as i32, 6, seed) * 60.0 + 12.0) * g;
                let m = get(su, v);
                // colour is recorded blurrier than brightness, and late
                let mut soft = [0.0f32; 3];
                for j in 0..6 {
                    let c = get(su - (3.0 + j as f32 * 3.2) * g, v);
                    for k in 0..3 {
                        soft[k] += c[k] / 6.0;
                    }
                }
                let (ym, ys) = (luma(&[m[0], m[1], m[2]]), luma(&soft));
                let scan = 1.0 - 0.13 * g * line.rem_euclid(2.0);
                let hiss = hash2((u * 0.35) as i32, line as i32, seed ^ 8);
                let spark = if hiss > 1.0 - 0.45 * band * g { 0.7 } else { (hiss - 0.5) * 0.09 * g };
                let tint = [0.03, 0.0, 0.045];
                let mut c = [0.0; 4];
                for k in 0..3 {
                    let vhs = ym + (soft[k] - ys) * 1.15;
                    c[k] = (m[k] + (vhs - m[k]) * g) * scan * (1.0 - 0.06 * g) + tint[k] * g + spark;
                }
                c[3] = m[3];
                c
            }
            GlitchKind::Digital => {
                // horizontal slices of uneven height jump sideways
                let (mut su, mut sv, mut d) = (u, v, 2.0 * g);
                for (k, tall) in [70.0f32, 26.0, 8.0].into_iter().enumerate() {
                    let row = ((v + hash2(k as i32, 0, seed) * tall) / tall) as i32;
                    if hash2(row, k as i32, seed ^ 81) < 0.24 * g {
                        let j = hash2(row, k as i32, seed ^ 82) - 0.5;
                        su += j * 190.0 * g;
                        d += j.abs() * 24.0 * g;
                    }
                }
                // damaged blocks
                let (bx, by) = ((u / 52.0) as i32, (v / 20.0) as i32);
                let hit = hash2(bx, by, seed ^ 83);
                if hit < 0.05 * g {
                    su += (hash2(bx, by, seed ^ 84) - 0.5) * 260.0;
                    sv += (hash2(bx, by, seed ^ 85) - 0.5) * 60.0;
                } else if hit < 0.1 * g {
                    su = (su / 7.0).floor() * 7.0;
                    sv = (sv / 7.0).floor() * 7.0;
                }
                let mut c = split(su.rem_euclid(uw), sv, d);
                if hit > 1.0 - 0.035 * g {
                    c = [c[2], c[0], 1.0 - c[1] * 0.5, c[3]];
                }
                let scan = 1.0 - 0.1 * g * ((v / 2.0) as i32 & 1) as f32;
                [c[0] * scan, c[1] * scan, c[2] * scan, c[3]]
            }
            GlitchKind::Radio => {
                // a carrier wave bends the lines; its strength comes and goes down the picture
                let burst = smoothstep(0.42, 0.75, fbm(v / 95.0, 4.0, 2, seed ^ 91));
                let wave = (v * 0.19).sin() * 9.0 + (v * 0.047 + 1.0).sin() * 24.0;
                let tear = (hash2((v / 1.6) as i32, 7, seed) - 0.5) * 42.0 * burst * burst;
                let su = u + (wave * (0.25 + burst) + tear) * g;
                let mut c = split(su, v, (1.5 + 9.0 * burst) * g);
                let echo = get(su + 34.0 * g, v);
                let hum = 0.5 + 0.5 * (v * 0.42 + u * 0.06 + (v * 0.03).sin() * 3.0).sin();
                let snow = hash2((u * 0.8) as i32, (v * 0.8) as i32, seed ^ 93);
                let k = g * (0.06 + 0.5 * burst);
                let y = luma(&[c[0], c[1], c[2]]);
                for i in 0..3 {
                    let v = c[i] * (1.0 - 0.14 * g) + echo[i] * 0.14 * g;
                    let v = v + (y - v) * burst * 0.5 * g;
                    c[i] = v * (1.0 - 0.3 * g * hum * (0.4 + burst)) * (1.0 - k) + snow * k;
                }
                c
            }
        };
    });
    out
}

// ------------------------------------------------------------------ mixing two looks

/// Where the second look shows, at work size.
fn mask(a: &Analysis, s: &Settings) -> Vec<f32> {
    let (w, h) = (a.w, a.h);
    let soft = |v: Vec<f32>, sigma: f32| blur(&v, w, h, sigma * a.unit);
    let light = || {
        let l: Vec<f32> = a.lab.iter().map(|p| p[0]).collect();
        let lo = percentile(&l, 0.3);
        let hi = percentile(&l, 0.7).max(lo + 4.0);
        soft(l.iter().map(|v| smoothstep(lo, hi, *v)).collect(), 5.0)
    };
    let busy = |sigma: f32, lo: f32, hi: f32| -> Vec<f32> { soft(a.importance(s), sigma).iter().map(|v| smoothstep(lo, hi, *v)).collect() };
    // the subject needs a plain backdrop; without one, detailed areas are the best guess
    let subject = || {
        if a.bg_confidence > 0.3 && !a.bg_mask.is_empty() {
            soft(a.bg_mask.iter().map(|b| if *b { 0.0 } else { 1.0 }).collect(), 1.5)
        } else {
            busy(25.0, 0.3, 0.6)
        }
    };
    let flip = |v: Vec<f32>| -> Vec<f32> { v.into_iter().map(|x| 1.0 - x).collect() };
    let place = |f: &dyn Fn(f32, f32) -> f32| -> Vec<f32> { (0..w * h).map(|i| f((i % w) as f32, (i / w) as f32)).collect() };
    match s.mix.mask {
        MixMask::All => vec![1.0; w * h],
        MixMask::Highlights => light(),
        MixMask::Shadows => flip(light()),
        MixMask::Details => busy(5.0, 0.3, 0.75),
        MixMask::Flat => flip(busy(5.0, 0.3, 0.75)),
        MixMask::Subject => subject(),
        MixMask::Backdrop => flip(subject()),
        MixMask::Right => place(&|x, _| smoothstep(0.35, 0.65, x / w as f32)),
        MixMask::Bottom => place(&|_, y| smoothstep(0.35, 0.65, y / h as f32)),
        MixMask::Patches => place(&|x, y| {
            let (u, v) = (x / a.unit, y / a.unit);
            smoothstep(0.47, 0.53, fbm(u / 150.0, v / 150.0, 3, s.seed as u32 ^ 99))
        }),
    }
}

fn blend(base: &mut RgbaImage, top: &RgbaImage, m: &Mix, mask: &[f32], mw: usize, mh: usize) {
    let (w, scale) = (base.width() as usize, mw as f32 / base.width() as f32);
    let tp = top.as_raw();
    let amount = m.amount.clamp(0.0, 1.0);
    each_pixel(base, |x, y, p| {
        let i = (y as usize * w + x as usize) * 4;
        let t = [tp[i], tp[i + 1], tp[i + 2], tp[i + 3]].map(|v| v as f32 / 255.0);
        let k = amount * sample(mask, mw, mh, (x + 0.5) * scale - 0.5, (y + 0.5) * scale - 0.5);
        if m.blend == Blend::Normal {
            // see-through parts: weigh colours by their own alpha
            let al = p[3] * (1.0 - k) + t[3] * k;
            if al > 0.0 {
                for i in 0..3 {
                    p[i] = (p[i] * p[3] * (1.0 - k) + t[i] * t[3] * k) / al;
                }
            }
            p[3] = al;
            return;
        }
        let shift = luma(&[p[0], p[1], p[2]]) - luma(&[t[0], t[1], t[2]]);
        for i in 0..3 {
            let (b, t0) = (p[i], t[i]);
            let r = match m.blend {
                Blend::Normal => t0,
                Blend::Multiply => b * t0,
                Blend::Screen => 1.0 - (1.0 - b) * (1.0 - t0),
                Blend::Overlay if b < 0.5 => 2.0 * b * t0,
                Blend::Overlay => 1.0 - 2.0 * (1.0 - b) * (1.0 - t0),
                Blend::Color => (t0 + shift).clamp(0.0, 1.0),
                Blend::Detail => (b - shift).clamp(0.0, 1.0),
            };
            p[i] += (r - b) * k * t[3];
        }
    });
}
