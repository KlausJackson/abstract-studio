//! Looks at the photo once: colours, edges, small features (eyes!), background.
//! Everything here is at the "work size" so it stays fast.

use crate::settings::Settings;
use crate::util::*;
use image::RgbaImage;
use rayon::prelude::*;

pub struct Analysis {
    pub w: usize,
    pub h: usize,
    /// Long side of the original image (px).
    pub orig_long: usize,
    /// Long side / 1000: converts "px per 1000 px" settings into work pixels.
    pub unit: f32,
    /// sRGB 0..1
    pub rgb: Vec<[f32; 3]>,
    pub lab: Vec<[f32; 3]>,
    /// Gray 0..255 (for the old OpenCV-style detectors).
    pub gray: Vec<f32>,
    /// Lightness 0..1, lightly blurred (height map for faux-3D shading).
    pub height: Vec<f32>,
    /// Colour-edge strength 0..1.
    pub edge: Vec<f32>,
    /// Gradient direction (of blurred lightness).
    pub gx: Vec<f32>,
    pub gy: Vec<f32>,
    /// Small blob / feature strength 0..1 (eyes, nostrils, spots).
    pub feature: Vec<f32>,
    /// Detected background colour.
    pub bg_rgb: [f32; 3],
    pub bg_lab: [f32; 3],
    /// How sure we are the photo has a plain background (0..1).
    pub bg_confidence: f32,
    /// Lab distance of every pixel to the background colour.
    pub bg_dist: Vec<f32>,
    /// Background pixels: close to the background colour AND connected to the image border
    /// (so a leopard's black spots or a dark shadow inside the subject stay subject).
    pub bg_mask: Vec<bool>,
    mask_key: Option<(u32, bool)>,
}

impl Analysis {
    pub fn new(src: &RgbaImage, work_size: u32) -> Analysis {
        let (w, h) = src.dimensions();
        Analysis::of_small(Analysis::shrink(src, work_size), w.max(h).max(1))
    }

    /// The photo at work size: all the analysis needs.
    pub fn shrink(src: &RgbaImage, work_size: u32) -> RgbaImage {
        let (ow, oh) = src.dimensions();
        let long = ow.max(oh).max(1);
        // tiny photos are enlarged first, or every edge would show their pixels
        let ws = work_size.clamp(200, 8000).min(long.max(1000));
        let scale = ws as f32 / long as f32;
        let w = ((ow as f32 * scale).round() as u32).max(1);
        let h = ((oh as f32 * scale).round() as u32).max(1);
        if (w, h) == (ow, oh) {
            src.clone()
        } else {
            let filter = if ws > long { image::imageops::FilterType::CatmullRom } else { image::imageops::FilterType::Triangle };
            image::imageops::resize(src, w, h, filter)
        }
    }

    /// `long`: long side of the original photo.
    pub fn of_small(small: RgbaImage, long: u32) -> Analysis {
        let (w, h) = (small.width() as usize, small.height() as usize);

        // composite transparency over black
        let rgb: Vec<[f32; 3]> = small
            .pixels()
            .map(|p| {
                let a = p[3] as f32 / 255.0;
                [p[0] as f32 / 255.0 * a, p[1] as f32 / 255.0 * a, p[2] as f32 / 255.0 * a]
            })
            .collect();
        let lab: Vec<[f32; 3]> = rgb.par_iter().map(|&c| rgb_to_lab(c)).collect();
        let gray: Vec<f32> = rgb
            .iter()
            .map(|c| (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]) * 255.0)
            .collect();
        let unit = w.max(h) as f32 / 1000.0;

        // --- colour edges: Sobel on each lightly-blurred Lab channel
        let sig = (1.0 * unit).max(0.8);
        let mut mag = vec![0.0f32; w * h];
        let mut lum_blur = Vec::new();
        for ch in 0..3 {
            let c: Vec<f32> = lab.iter().map(|p| p[ch]).collect();
            let b = blur(&c, w, h, sig);
            let (gx, gy) = sobel(&b, w, h);
            let wgt = if ch == 0 { 1.0 } else { 0.8 };
            mag.par_iter_mut().enumerate().for_each(|(i, m)| *m += wgt * (gx[i] * gx[i] + gy[i] * gy[i]));
            if ch == 0 {
                lum_blur = b;
            }
        }
        mag.par_iter_mut().for_each(|m| *m = m.sqrt());
        let p = percentile(&mag, 0.985).max(1e-3);
        let edge: Vec<f32> = mag.par_iter().map(|m| (m / p).min(1.0)).collect();

        let lum_soft = blur(&lum_blur, w, h, 2.0 * unit);
        let (gx, gy) = sobel(&lum_soft, w, h);
        let height: Vec<f32> = lum_blur.iter().map(|l| l / 100.0).collect();

        // --- features: difference of Gaussians at two scales (finds eyes, spots, nostrils)
        let l: Vec<f32> = lab.iter().map(|p| p[0]).collect();
        let mut feat = vec![0.0f32; w * h];
        for (s1, s2) in [(1.2f32, 3.5f32), (3.0, 8.0)] {
            let a = blur(&l, w, h, s1 * unit);
            let b = blur(&l, w, h, s2 * unit);
            feat.par_iter_mut().enumerate().for_each(|(i, f)| *f = f.max((a[i] - b[i]).abs()));
        }
        let p = percentile(&feat, 0.99).max(1e-3);
        let feature: Vec<f32> = feat.par_iter().map(|f| (f / p).min(1.0)).collect();

        // --- background: median colour of the border
        let mut border = Vec::new();
        for x in 0..w {
            border.push(lab[x]);
            border.push(lab[(h - 1) * w + x]);
        }
        for y in 0..h {
            border.push(lab[y * w]);
            border.push(lab[y * w + w - 1]);
        }
        let med = |ch: usize| {
            let mut v: Vec<f32> = border.iter().map(|p| p[ch]).collect();
            let k = v.len() / 2;
            v.select_nth_unstable_by(k, |a, b| a.partial_cmp(b).unwrap());
            v[k]
        };
        let bg_lab = [med(0), med(1), med(2)];
        let close = border.iter().filter(|p| lab_dist2(**p, bg_lab) < 14.0 * 14.0).count();
        let bg_confidence = smoothstep(0.45, 0.8, close as f32 / border.len() as f32);
        let bg_rgb = lab_to_rgb(bg_lab);
        let d: Vec<f32> = lab.par_iter().map(|p| lab_dist2(*p, bg_lab).sqrt()).collect();
        let bg_dist = blur(&d, w, h, 0.8 * unit);

        Analysis {
            w,
            h,
            orig_long: long as usize,
            unit,
            rgb,
            lab,
            gray,
            height,
            edge,
            gx,
            gy,
            feature,
            bg_rgb,
            bg_lab,
            bg_confidence,
            bg_dist,
            bg_mask: Vec::new(),
            mask_key: None,
        }
    }

    /// Recompute the background mask for these settings (cheap; cached by tolerance).
    pub fn update_mask(&mut self, s: &Settings) {
        let key = (s.bg_tolerance.to_bits(), s.clean_bg);
        if self.mask_key == Some(key) {
            return;
        }
        self.mask_key = Some(key);
        let (w, h) = (self.w, self.h);
        let mut m = vec![false; w * h];
        let tol = s.bg_tolerance;
        let mut stack: Vec<usize> = Vec::new();
        let push = |i: usize, m: &mut Vec<bool>, st: &mut Vec<usize>| {
            if !m[i] && self.bg_dist[i] < tol {
                m[i] = true;
                st.push(i);
            }
        };
        for x in 0..w {
            push(x, &mut m, &mut stack);
            push((h - 1) * w + x, &mut m, &mut stack);
        }
        for y in 0..h {
            push(y * w, &mut m, &mut stack);
            push(y * w + w - 1, &mut m, &mut stack);
        }
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            if x > 0 {
                push(i - 1, &mut m, &mut stack);
            }
            if x + 1 < w {
                push(i + 1, &mut m, &mut stack);
            }
            if y > 0 {
                push(i - w, &mut m, &mut stack);
            }
            if y + 1 < h {
                push(i + w, &mut m, &mut stack);
            }
        }
        self.bg_mask = m;
    }

    pub fn clean_bg_active(&self, s: &Settings) -> bool {
        s.clean_bg && self.bg_confidence > 0.3
    }

    /// Is this pixel plain background? (Only when cleaning is on and the photo has one.)
    pub fn is_bg_px(&self, s: &Settings, i: usize) -> bool {
        self.clean_bg_active(s) && self.bg_mask.get(i).copied().unwrap_or(false)
    }

    /// Detail map 0..1: where shapes should be small.
    pub fn importance(&self, s: &Settings) -> Vec<f32> {
        let (w, h) = (self.w, self.h);
        let edge_s = blur(&self.edge, w, h, 2.5 * self.unit);
        let feat_s = blur(&self.feature, w, h, 2.0 * self.unit);
        let boost = s.feature_boost.clamp(0.0, 1.0) * 1.6;
        let raw: Vec<f32> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let f = feat_s[i].max(0.0);
                let v = edge_s[i].max(0.0) + boost * f * f.sqrt();
                if self.is_bg_px(s, i) {
                    v * 0.15
                } else {
                    v
                }
            })
            .collect();
        // spread a bit so density changes smoothly
        let sm = blur(&raw, w, h, (s.min_size * 0.6 * self.unit).max(1.5));
        // Normalise against the subject only, and compress the range so shadowed parts
        // (weaker edges) still count as detailed.
        let subj: Vec<f32> = (0..w * h).filter(|&i| !self.is_bg_px(s, i)).map(|i| sm[i]).collect();
        let p = percentile(if subj.len() > 100 { &subj } else { &sm }, 0.8).max(1e-4);
        let gamma = 1.1 - 0.8 * s.detail.clamp(0.0, 1.0); // more detail -> more area counts as detailed
        sm.par_iter().map(|v| (v / p).clamp(0.0, 1.0).powf(gamma)).collect()
    }

    pub fn idx(&self, x: f32, y: f32) -> usize {
        let xi = (x as isize).clamp(0, self.w as isize - 1) as usize;
        let yi = (y as isize).clamp(0, self.h as isize - 1) as usize;
        yi * self.w + xi
    }
}
