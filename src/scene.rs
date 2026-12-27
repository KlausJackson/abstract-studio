//! A finished design, independent of output size, and how to draw it (PNG) or write it (SVG).
//!
//! Shapes are computed once at work size; rendering then scales them to any output size,
//! so the export looks exactly like the preview, only sharper.

use image::RgbaImage;
use rayon::prelude::*;
use std::fmt::Write as _;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub type Rgba = [u8; 4];

#[derive(Clone)]
pub enum Geom {
    Poly(Vec<[f32; 2]>),
    /// Triangle with quadratic-curve sides: side i goes v[i] -> v[i+1] with control c[i].
    Curved { v: [[f32; 2]; 3], c: [[f32; 2]; 3] },
    Line([f32; 2], [f32; 2]),
    /// Open line through these points.
    Path(Vec<[f32; 2]>),
    Circle([f32; 2], f32),
}

impl Geom {
    /// Lowest and highest y.
    fn y_range(&self) -> (f32, f32) {
        let span = |p: &[[f32; 2]]| p.iter().fold((f32::MAX, f32::MIN), |a, q| (a.0.min(q[1]), a.1.max(q[1])));
        match self {
            Geom::Poly(p) | Geom::Path(p) => span(p),
            Geom::Curved { v, c } => {
                let (a, b) = (span(v), span(c));
                (a.0.min(b.0), a.1.max(b.1))
            }
            Geom::Line(a, b) => span(&[*a, *b]),
            Geom::Circle(c, r) => (c[1] - r, c[1] + r),
        }
    }
}

#[derive(Clone)]
pub struct Shape {
    pub geom: Geom,
    pub fill: Option<Rgba>,
    /// colour, width in work pixels
    pub stroke: Option<(Rgba, f32)>,
}

pub struct VectorScene {
    pub w: usize,
    pub h: usize,
    pub bg: Rgba,
    pub shapes: Vec<Shape>,
    /// Shapes overlap and are painted strictly in order (brush strokes), instead of fitting
    /// together edge to edge with all outlines on top (triangles).
    pub layered: bool,
}

pub struct RegionScene {
    pub w: usize,
    pub h: usize,
    pub labels: Vec<u32>,
    pub colors: Vec<Rgba>,
    pub is_bg: Vec<bool>,
    pub bg: Rgba,
    /// Extra border smoothing radius when rendering, in work px.
    pub smooth: f32,
    /// Outline between regions: colour, width in work px.
    pub outline: Option<(Rgba, f32)>,
    /// Line art: draw only the borders, width in work px, optional single colour.
    pub lines: Option<(f32, Option<Rgba>)>,
}

/// Colour (0..1, straight alpha) at a work-px position; the last argument is the size of one
/// output pixel in work px, so edges can be anti-aliased at any size.
pub type PixelFn = Box<dyn Fn(f32, f32, f32) -> [f32; 4] + Send + Sync>;

pub struct ShaderScene {
    pub w: usize,
    pub h: usize,
    pub f: PixelFn,
}

pub enum Scene {
    Vector(VectorScene),
    Regions(RegionScene),
    /// A picture at work size, enlarged smoothly.
    Raster(RgbaImage),
    /// Computed per output pixel.
    Shader(ShaderScene),
}

impl Scene {
    pub fn shape_count(&self) -> usize {
        match self {
            Scene::Vector(v) => v.shapes.len(),
            Scene::Regions(r) => r.colors.len(),
            Scene::Raster(_) | Scene::Shader(_) => 0,
        }
    }
    pub fn render(&self, out_w: u32, out_h: u32) -> RgbaImage {
        match self {
            Scene::Vector(v) => render_vector(v, out_w, out_h),
            Scene::Regions(r) => render_regions(r, out_w, out_h),
            Scene::Raster(i) if i.dimensions() == (out_w, out_h) => i.clone(),
            Scene::Raster(i) => image::imageops::resize(i, out_w.max(1), out_h.max(1), image::imageops::FilterType::CatmullRom),
            Scene::Shader(p) => render_shader(p, out_w, out_h),
        }
    }
    pub fn svg(&self, out_w: u32, out_h: u32) -> Option<String> {
        match self {
            Scene::Vector(v) => Some(svg_vector(v, out_w, out_h)),
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ vector

fn path_of(g: &Geom) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    match g {
        Geom::Poly(p) => {
            pb.move_to(p[0][0], p[0][1]);
            for q in &p[1..] {
                pb.line_to(q[0], q[1]);
            }
            pb.close();
        }
        Geom::Curved { v, c } => {
            pb.move_to(v[0][0], v[0][1]);
            for i in 0..3 {
                let n = v[(i + 1) % 3];
                pb.quad_to(c[i][0], c[i][1], n[0], n[1]);
            }
            pb.close();
        }
        Geom::Line(a, b) => {
            pb.move_to(a[0], a[1]);
            pb.line_to(b[0], b[1]);
        }
        Geom::Path(p) => {
            pb.move_to(p[0][0], p[0][1]);
            for q in &p[1..] {
                pb.line_to(q[0], q[1]);
            }
        }
        Geom::Circle(c, r) => pb.push_circle(c[0], c[1], *r),
    }
    pb.finish()
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p.anti_alias = true;
    p
}

fn render_vector(v: &VectorScene, out_w: u32, out_h: u32) -> RgbaImage {
    let (out_w, out_h) = (out_w.max(1), out_h.max(1));
    let sx = out_w as f32 / v.w as f32;
    let sy = out_h as f32 / v.h as f32;
    // Draw horizontal bands in parallel; every band only sees the shapes that touch it.
    let band = (out_h / (rayon::current_num_threads() as u32 * 2)).max(48);
    let n = out_h.div_ceil(band) as usize;
    let mut bins: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (i, s) in v.shapes.iter().enumerate() {
        let (lo, hi) = s.geom.y_range();
        let pad = s.stroke.map(|k| k.1 * sy).unwrap_or(0.0) + 3.0;
        let first = ((lo * sy - pad) / band as f32).floor().max(0.0) as usize;
        let last = ((hi * sy + pad) / band as f32).floor();
        if last < 0.0 || first >= n {
            continue;
        }
        for b in &mut bins[first..=(last as usize).min(n - 1)] {
            b.push(i as u32);
        }
    }
    let mut img = RgbaImage::new(out_w, out_h);
    let row = out_w as usize * 4;
    img.as_mut().par_chunks_mut(row * band as usize).zip(bins.par_iter()).enumerate().for_each(|(k, (out, ids))| {
        let mut pm = Pixmap::new(out_w, (out.len() / row) as u32).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(v.bg[0], v.bg[1], v.bg[2], v.bg[3]));
        let tr = Transform::from_scale(sx, sy).post_translate(0.0, -((k as u32 * band) as f32));
        draw_shapes(&mut pm, v, ids, tr, sx);
        // tiny-skia stores premultiplied alpha
        for (o, p) in out.chunks_exact_mut(4).zip(pm.pixels()) {
            let c = p.demultiply();
            o.copy_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
    });
    img
}

fn draw_shapes(pm: &mut Pixmap, v: &VectorScene, ids: &[u32], tr: Transform, sx: f32) {
    // a hair-thin stroke in the fill colour hides anti-aliasing seams between neighbours
    let seam = Stroke { width: 0.9 / sx, line_join: LineJoin::Round, ..Default::default() };
    let fill = |pm: &mut Pixmap, s: &Shape| {
        if let (Some(f), Some(path)) = (s.fill, path_of(&s.geom)) {
            pm.fill_path(&path, &paint(f), FillRule::Winding, tr, None);
            if f[3] == 255 && !v.layered {
                pm.stroke_path(&path, &paint(f), &seam, tr, None);
            }
        }
    };
    let stroke = |pm: &mut Pixmap, s: &Shape| {
        if let (Some((c, wdt)), Some(path)) = (s.stroke, path_of(&s.geom)) {
            let st = Stroke {
                width: wdt.max(0.6 / sx),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            pm.stroke_path(&path, &paint(c), &st, tr, None);
        }
    };
    let shapes = || ids.iter().map(|&i| &v.shapes[i as usize]);
    if v.layered {
        for s in shapes() {
            fill(pm, s);
            stroke(pm, s);
        }
    } else {
        shapes().for_each(|s| fill(pm, s));
        shapes().for_each(|s| stroke(pm, s));
    }
}

fn render_shader(p: &ShaderScene, out_w: u32, out_h: u32) -> RgbaImage {
    let mut img = RgbaImage::new(out_w.max(1), out_h.max(1));
    let k = p.w as f32 / img.width() as f32;
    let ky = p.h as f32 / img.height() as f32;
    let row = img.width() as usize * 4;
    img.as_mut().par_chunks_mut(row).enumerate().for_each(|(y, out)| {
        for (x, o) in out.chunks_exact_mut(4).enumerate() {
            let c = (p.f)((x as f32 + 0.5) * k, (y as f32 + 0.5) * ky, k);
            for i in 0..4 {
                o[i] = (c[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    });
    img
}

fn svg_color(c: Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn svg_vector(v: &VectorScene, out_w: u32, out_h: u32) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{out_w}" height="{out_h}" viewBox="0 0 {} {}">"#,
        v.w, v.h
    );
    if v.bg[3] > 0 {
        let _ = writeln!(s, r#"<rect width="100%" height="100%" fill="{}"/>"#, svg_color(v.bg));
    }
    let d = |g: &Geom| -> String {
        match g {
            Geom::Poly(p) => {
                let mut o = format!("M{:.1} {:.1}", p[0][0], p[0][1]);
                for q in &p[1..] {
                    let _ = write!(o, "L{:.1} {:.1}", q[0], q[1]);
                }
                o + "Z"
            }
            Geom::Curved { v, c } => {
                let mut o = format!("M{:.1} {:.1}", v[0][0], v[0][1]);
                for i in 0..3 {
                    let n = v[(i + 1) % 3];
                    let _ = write!(o, "Q{:.1} {:.1} {:.1} {:.1}", c[i][0], c[i][1], n[0], n[1]);
                }
                o + "Z"
            }
            Geom::Line(a, b) => format!("M{:.1} {:.1}L{:.1} {:.1}", a[0], a[1], b[0], b[1]),
            Geom::Path(p) => {
                let mut o = format!("M{:.1} {:.1}", p[0][0], p[0][1]);
                for q in &p[1..] {
                    let _ = write!(o, "L{:.1} {:.1}", q[0], q[1]);
                }
                o
            }
            Geom::Circle(c, r) => {
                format!("M{:.1} {:.1}a{r:.2} {r:.2} 0 1 0 {:.2} 0a{r:.2} {r:.2} 0 1 0 {:.2} 0Z", c[0] - r, c[1], 2.0 * r, -2.0 * r)
            }
        }
    };
    if v.layered {
        for sh in &v.shapes {
            let fill = sh.fill.map(svg_color).unwrap_or_else(|| "none".into());
            let _ = write!(s, r#"<path d="{}" fill="{fill}""#, d(&sh.geom));
            if let Some((c, w)) = sh.stroke {
                let _ = write!(s, r#" stroke="{}" stroke-width="{w:.2}" stroke-linecap="round" stroke-linejoin="round""#, svg_color(c));
                if c[3] < 255 {
                    let _ = write!(s, r#" stroke-opacity="{:.2}""#, c[3] as f32 / 255.0);
                }
            }
            s.push_str("/>\n");
        }
        s.push_str("</svg>\n");
        return s;
    }
    for sh in &v.shapes {
        if let Some(f) = sh.fill {
            let c = svg_color(f);
            let _ = writeln!(s, r#"<path d="{}" fill="{c}" stroke="{c}" stroke-width="0.5"/>"#, d(&sh.geom));
        }
    }
    for sh in &v.shapes {
        if let Some((c, w)) = sh.stroke {
            let _ = writeln!(
                s,
                r#"<path d="{}" fill="none" stroke="{}" stroke-width="{w:.2}" stroke-linecap="round" stroke-linejoin="round"/>"#,
                d(&sh.geom),
                svg_color(c)
            );
        }
    }
    s.push_str("</svg>\n");
    s
}

// ------------------------------------------------------------------ regions

/// Offsets inside a disk of radius r (always includes the centre).
pub fn disk_offsets(r: f32, max_count: usize) -> Vec<(isize, isize, f32)> {
    let ri = r.ceil() as isize;
    let mut all = Vec::new();
    for dy in -ri..=ri {
        for dx in -ri..=ri {
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            if d <= r + 0.01 {
                all.push((dx, dy, d));
            }
        }
    }
    if all.len() > max_count {
        // thin out evenly but keep the centre
        let step = all.len() as f32 / max_count as f32;
        let mut out: Vec<_> = (0..max_count).map(|i| all[(i as f32 * step) as usize]).collect();
        if !out.iter().any(|o| o.0 == 0 && o.1 == 0) {
            out.push((0, 0, 0.0));
        }
        out
    } else {
        all
    }
}

/// Majority vote in a disk: rounds off corners and turns jagged borders into smooth curves.
pub fn smooth_labels(labels: &[u32], w: usize, h: usize, radius: f32, passes: usize) -> Vec<u32> {
    if radius < 0.8 {
        return labels.to_vec();
    }
    let offs = disk_offsets(radius, 150);
    let mut cur = labels.to_vec();
    for _ in 0..passes {
        let src = cur.clone();
        cur.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let mut cand: Vec<(u32, f32)> = Vec::with_capacity(offs.len());
            for x in 0..w {
                cand.clear();
                for &(dx, dy, d) in &offs {
                    let xx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                    let yy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                    let l = src[yy * w + xx];
                    let wt = 1.0 - 0.5 * d / (radius + 1.0);
                    match cand.iter_mut().find(|c| c.0 == l) {
                        Some(c) => c.1 += wt,
                        None => cand.push((l, wt)),
                    }
                }
                if cand.len() > 1 {
                    row[x] = cand.iter().max_by(|a, b| a.1.partial_cmp(&b.1).unwrap()).unwrap().0;
                }
            }
        });
    }
    cur
}

fn render_regions(r: &RegionScene, out_w: u32, out_h: u32) -> RgbaImage {
    let (ow, oh) = (out_w.max(1) as usize, out_h.max(1) as usize);
    let sx = ow as f32 / r.w as f32;
    // nearest upscale of the label map
    let mut lab = vec![0u32; ow * oh];
    lab.par_chunks_mut(ow).enumerate().for_each(|(y, row)| {
        let sy = ((y as f32 + 0.5) * r.h as f32 / oh as f32) as usize;
        let sy = sy.min(r.h - 1);
        for (x, v) in row.iter_mut().enumerate() {
            let sxx = (((x as f32 + 0.5) / sx) as usize).min(r.w - 1);
            *v = r.labels[sy * r.w + sxx];
        }
    });
    // remove upscale staircase + requested smoothing
    let rad = (r.smooth * sx).max(if sx > 1.2 { sx * 0.8 } else { 0.0 });
    if rad >= 0.8 {
        lab = smooth_labels(&lab, ow, oh, rad, 1);
    }
    // borders treat all background regions as one
    let key = |l: u32| if r.is_bg[l as usize] { u32::MAX } else { l };

    let mut px: Vec<Rgba> = vec![r.bg; ow * oh];
    let border_w = |w: f32| (w * sx * 0.5).max(1.0);

    if let Some((lw, single)) = r.lines {
        let half = border_w(lw);
        let offs = disk_offsets(half, 60);
        px.par_chunks_mut(ow).enumerate().for_each(|(y, row)| {
            for x in 0..ow {
                let me = lab[y * ow + x];
                let km = key(me);
                for &(dx, dy, _) in &offs {
                    let xx = (x as isize + dx).clamp(0, ow as isize - 1) as usize;
                    let yy = (y as isize + dy).clamp(0, oh as isize - 1) as usize;
                    let other = lab[yy * ow + xx];
                    if key(other) != km {
                        row[x] = match single {
                            Some(c) => c,
                            None => {
                                if r.is_bg[me as usize] {
                                    r.colors[other as usize]
                                } else {
                                    r.colors[me as usize]
                                }
                            }
                        };
                        break;
                    }
                }
            }
        });
        return to_image(&px, ow, oh, true);
    }

    px.par_iter_mut().zip(lab.par_iter()).for_each(|(p, &l)| *p = r.colors[l as usize]);
    // soft anti-aliased borders: blend border pixels with their neighbours
    let mut out = px.clone();
    out.par_chunks_mut(ow).enumerate().for_each(|(y, row)| {
        for x in 0..ow {
            let i = y * ow + x;
            let l = lab[i];
            let xm = x.saturating_sub(1);
            let xp = (x + 1).min(ow - 1);
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(oh - 1);
            if lab[y * ow + xm] == l && lab[y * ow + xp] == l && lab[ym * ow + x] == l && lab[yp * ow + x] == l {
                continue;
            }
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for yy in ym..=yp {
                for xx in xm..=xp {
                    let wgt = if xx == x && yy == y { 4 } else { 1 };
                    let c = px[yy * ow + xx];
                    for k in 0..4 {
                        acc[k] += c[k] as u32 * wgt;
                    }
                    n += wgt;
                }
            }
            row[x] = [(acc[0] / n) as u8, (acc[1] / n) as u8, (acc[2] / n) as u8, (acc[3] / n) as u8];
        }
    });
    if let Some((c, lw)) = r.outline {
        let half = border_w(lw);
        let offs = disk_offsets(half, 220);
        let mut hit = vec![0u8; ow * oh];
        hit.par_chunks_mut(ow).enumerate().for_each(|(y, row)| {
            for x in 0..ow {
                let km = key(lab[y * ow + x]);
                row[x] = offs.iter().any(|&(dx, dy, _)| {
                    let xx = (x as isize + dx).clamp(0, ow as isize - 1) as usize;
                    let yy = (y as isize + dy).clamp(0, oh as isize - 1) as usize;
                    key(lab[yy * ow + xx]) != km
                }) as u8;
            }
        });
        // soft line edges: coverage = share of line pixels around each pixel
        out.par_chunks_mut(ow).enumerate().for_each(|(y, row)| {
            for x in 0..ow {
                let mut n = 0u32;
                for yy in [y.saturating_sub(1), y, (y + 1).min(oh - 1)] {
                    for xx in [x.saturating_sub(1), x, (x + 1).min(ow - 1)] {
                        n += hit[yy * ow + xx] as u32;
                    }
                }
                if n > 0 {
                    for k in 0..4 {
                        row[x][k] = ((row[x][k] as u32 * (9 - n) + c[k] as u32 * n) / 9) as u8;
                    }
                }
            }
        });
    }
    to_image(&out, ow, oh, false)
}

fn to_image(px: &[Rgba], w: usize, h: usize, soften: bool) -> RgbaImage {
    let mut img = RgbaImage::new(w as u32, h as u32);
    for (o, p) in img.pixels_mut().zip(px) {
        *o = image::Rgba(*p);
    }
    if soften {
        // light blur so the line art reads like ink, not pixels
        img = image::imageops::blur(&img, 0.6);
    }
    img
}
