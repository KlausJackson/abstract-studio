//! Colour palettes: presets, parsing pasted palettes, and recolouring shapes.

use crate::analysis::Analysis;
use crate::settings::{PaletteMode, Settings};
use crate::util::*;

pub const MIN_COLORS: usize = 2;
pub const MAX_COLORS: usize = 16;

pub const PRESETS: &[(&str, &[&str])] = &[
    ("Sunset", &["#1a1033", "#4a1942", "#893168", "#e1497b", "#ff8a5b", "#ffd166"]),
    ("Ocean", &["#03045e", "#0077b6", "#00b4d8", "#90e0ef", "#caf0f8"]),
    ("Neon", &["#0d0221", "#7b2ff7", "#ff00a0", "#00f0ff", "#f5ff00"]),
    ("Forest", &["#1b2d1f", "#2d6a4f", "#52b788", "#b7e4c7", "#f4d58d"]),
    ("Fire", &["#1a0000", "#6a040f", "#d00000", "#f48c06", "#ffba08", "#fff3b0"]),
    ("Pastel", &["#ffadad", "#ffd6a5", "#fdffb6", "#caffbf", "#9bf6ff", "#a0c4ff", "#bdb2ff"]),
    ("Vaporwave", &["#2b1055", "#7a1fa2", "#ff71ce", "#01cdfe", "#05ffa1", "#fffb96"]),
    ("Earth", &["#2f1b0c", "#6f4518", "#a67c52", "#4a6b3a", "#d9b38c", "#f2e2c4"]),
    ("Ice", &["#0b132b", "#1c2541", "#3a506b", "#5bc0be", "#e0fbfc", "#ffffff"]),
    ("Gold & Ink", &["#0b0b0f", "#2b2b38", "#b08d57", "#e6c068", "#fff4d6"]),
    ("Retro", &["#264653", "#2a9d8f", "#e9c46a", "#f4a261", "#e76f51"]),
    ("Mono", &["#111111", "#555555", "#aaaaaa", "#f2f2f2"]),
];

/// Parse pasted colours: `#ff0000, 00ff00 #00f` (spaces, commas, semicolons or new lines).
pub fn parse_palette(text: &str) -> Result<Vec<[u8; 3]>, String> {
    let mut out = Vec::new();
    for tok in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|t| !t.is_empty()) {
        match parse_hex(tok) {
            Some(c) => out.push(c),
            None => return Err(format!("'{tok}' is not a hex colour (like #ff8800)")),
        }
    }
    if out.len() < MIN_COLORS {
        return Err(format!("need at least {MIN_COLORS} colours"));
    }
    if out.len() > MAX_COLORS {
        return Err(format!("at most {MAX_COLORS} colours"));
    }
    Ok(out)
}

/// k-means in Lab (k-means++ start). Returns centres sorted dark -> light.
pub fn kmeans(samples: &[[f32; 3]], k: usize, seed: u64) -> Vec<[f32; 3]> {
    let k = k.clamp(1, samples.len().max(1));
    if samples.is_empty() {
        return vec![[50.0, 0.0, 0.0]; k];
    }
    let mut rng = Rng::new(seed ^ 0xC0FFEE);
    let mut centers = vec![samples[rng.range(samples.len())]];
    let mut d2: Vec<f32> = samples.iter().map(|s| lab_dist2(*s, centers[0])).collect();
    while centers.len() < k {
        let total: f32 = d2.iter().sum();
        let mut t = rng.f32() * total;
        let mut pick = samples.len() - 1;
        for (i, d) in d2.iter().enumerate() {
            t -= d;
            if t <= 0.0 {
                pick = i;
                break;
            }
        }
        centers.push(samples[pick]);
        for (i, s) in samples.iter().enumerate() {
            d2[i] = d2[i].min(lab_dist2(*s, samples[pick]));
        }
    }
    for _ in 0..16 {
        let mut sum = vec![[0.0f64; 4]; k];
        for s in samples {
            let c = nearest(&centers, *s);
            sum[c][0] += s[0] as f64;
            sum[c][1] += s[1] as f64;
            sum[c][2] += s[2] as f64;
            sum[c][3] += 1.0;
        }
        for (c, sm) in centers.iter_mut().zip(&sum) {
            if sm[3] > 0.0 {
                *c = [(sm[0] / sm[3]) as f32, (sm[1] / sm[3]) as f32, (sm[2] / sm[3]) as f32];
            }
        }
    }
    centers.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());
    centers
}

pub fn nearest(list: &[[f32; 3]], c: [f32; 3]) -> usize {
    let mut best = 0;
    let mut bd = f32::MAX;
    for (i, p) in list.iter().enumerate() {
        let d = lab_dist2(*p, c);
        if d < bd {
            bd = d;
            best = i;
        }
    }
    best
}

pub struct Mapper {
    mode: PaletteMode,
    pal: Vec<[f32; 3]>,      // palette in Lab, sorted dark -> light
    clusters: Vec<[f32; 3]>, // image colour groups in Lab, sorted dark -> light
    lrange: (f32, f32),
    variation: f32,
    hue: f32,
    sat: f32,
    posterize: f32,
    contrast: f32,
}

impl Mapper {
    pub fn new(a: &Analysis, s: &Settings) -> Mapper {
        let mut pal: Vec<[f32; 3]> = s.palette.iter().map(|c| rgb_to_lab(from_u8(*c))).collect();
        if pal.len() < 2 {
            pal = vec![[5.0, 0.0, 0.0], [95.0, 0.0, 0.0]];
        }
        pal.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap());

        // subject pixels (skip plain background so it doesn't eat a palette slot)
        let step = ((a.w * a.h) / 40_000).max(1);
        let mut samples: Vec<[f32; 3]> = (0..a.w * a.h)
            .step_by(step)
            .filter(|&i| !a.is_bg_px(s, i))
            .map(|i| a.lab[i])
            .collect();
        if samples.len() < 50 {
            samples = (0..a.w * a.h).step_by(step).map(|i| a.lab[i]).collect();
        }
        let clusters = match s.palette_mode {
            PaletteMode::ImageColors => kmeans(&samples, s.image_colors.clamp(2, 32) as usize, s.seed),
            PaletteMode::Remix => kmeans(&samples, pal.len(), s.seed),
            _ => Vec::new(),
        };
        let mut ls: Vec<f32> = samples.iter().map(|p| p[0]).collect();
        let lrange = (percentile(&ls, 0.02), percentile(&ls, 0.98).max(percentile(&ls, 0.02) + 1.0));
        ls.clear();
        Mapper {
            mode: s.palette_mode,
            pal,
            clusters,
            lrange,
            variation: s.variation.clamp(0.0, 1.0),
            hue: s.hue_shift.to_radians(),
            sat: s.saturation.max(0.0),
            posterize: s.posterize as f32,
            contrast: s.contrast.max(0.0),
        }
    }

    /// sRGB in -> sRGB out.
    pub fn map(&self, rgb: [f32; 3]) -> [f32; 3] {
        let mut c = rgb_to_lab(rgb);
        if (self.contrast - 1.0).abs() > 1e-4 {
            let mid = (self.lrange.0 + self.lrange.1) * 0.5;
            c[0] = (mid + (c[0] - mid) * self.contrast).clamp(0.0, 100.0);
        }
        if self.posterize >= 2.0 {
            // brightness steps with a short soft ramp, like cel shading
            let t = c[0] / 100.0 * self.posterize;
            c[0] = (t.floor() + smoothstep(0.42, 0.58, t.fract())) / self.posterize * 100.0;
        }
        let mut out = match self.mode {
            PaletteMode::Original => c,
            PaletteMode::ImageColors => self.clusters[nearest(&self.clusters, c)],
            PaletteMode::Nearest => {
                let p = self.pal[nearest(&self.pal, c)];
                [p[0] + (c[0] - p[0]) * self.variation * 0.6, p[1], p[2]]
            }
            PaletteMode::Gradient => {
                let t = ((c[0] - self.lrange.0) / (self.lrange.1 - self.lrange.0)).clamp(0.0, 1.0);
                let f = t * (self.pal.len() - 1) as f32;
                let i = (f.floor() as usize).min(self.pal.len() - 2);
                let u = f - i as f32;
                let (a, b) = (self.pal[i], self.pal[i + 1]);
                [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u]
            }
            PaletteMode::Remix => {
                let k = nearest(&self.clusters, c);
                let center = self.clusters[k];
                let p = self.pal[k.min(self.pal.len() - 1)];
                let v = self.variation;
                [p[0] + (c[0] - center[0]) * v, p[1] + (c[1] - center[1]) * v, p[2] + (c[2] - center[2]) * v]
            }
        };
        if self.hue.abs() > 1e-4 || (self.sat - 1.0).abs() > 1e-4 {
            let ch = (out[1] * out[1] + out[2] * out[2]).sqrt() * self.sat;
            let h = out[2].atan2(out[1]) + self.hue;
            out[1] = ch * h.cos();
            out[2] = ch * h.sin();
        }
        lab_to_rgb(out)
    }
}
