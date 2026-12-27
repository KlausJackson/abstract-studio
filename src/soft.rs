//! Draws egui with the CPU, straight into the window's pixels. No OpenGL context means no driver memory and
//! no GPU use. Only the parts of the window that changed since the last frame are drawn again.

use egui::epaint::{ClippedShape, Mesh, Primitive, Vertex};
use egui::{ColorImage, ImageData, Rect, TextureId, TexturesDelta};
use std::collections::HashMap;
use std::sync::Arc;

/// Pixel rectangle: left, top, right, bottom (right and bottom are outside).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Area {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl Area {
    fn new(r: Rect, ppp: f32) -> Area {
        // huge or infinite clip rectangles must not overflow
        let f = |v: f32| (v * ppp).round().clamp(-1e6, 1e6) as i32;
        Area { l: f(r.min.x), t: f(r.min.y), r: f(r.max.x), b: f(r.max.y) }
    }
    fn and(self, o: Area) -> Area {
        Area { l: self.l.max(o.l), t: self.t.max(o.t), r: self.r.min(o.r), b: self.b.min(o.b) }
    }
    fn or(self, o: Area) -> Area {
        Area { l: self.l.min(o.l), t: self.t.min(o.t), r: self.r.max(o.r), b: self.b.max(o.b) }
    }
    fn is_empty(self) -> bool {
        self.r <= self.l || self.b <= self.t
    }
    fn size(self) -> i64 {
        (self.r - self.l) as i64 * (self.b - self.t) as i64
    }
}

// ------------------------------------------------------------------ colours: 0xAABBGGRR, premultiplied

/// Mix two colours, `f` 0..=256.
#[inline(always)]
fn lerp(a: u32, b: u32, f: u32) -> u32 {
    let g = 256 - f;
    let rb = ((a & 0x00ff_00ff) * g + (b & 0x00ff_00ff) * f) >> 8 & 0x00ff_00ff;
    let ga = ((a >> 8 & 0x00ff_00ff) * g + (b >> 8 & 0x00ff_00ff) * f) & 0xff00_ff00;
    rb | ga
}

#[inline(always)]
fn mul(a: u32, b: u32) -> u32 {
    let m = |s: u32| (((a >> s & 255) * (b >> s & 255) + 127) / 255) << s;
    m(0) | m(8) | m(16) | m(24)
}

/// Colour times 0..=255.
#[inline(always)]
fn fade(c: u32, k: u32) -> u32 {
    lerp(0, c, k + (k >> 7))
}

/// Window pixels are 0xAARRGGBB, premultiplied.
#[inline(always)]
fn swap(c: u32) -> u32 {
    (c & 0xff00_ff00) | (c >> 16 & 0xff) | (c & 0xff) << 16
}

#[inline(always)]
fn over(dst: &mut u32, src: u32) {
    let a = src >> 24;
    if a == 255 {
        *dst = swap(src);
    } else if src != 0 {
        let k = 256 - (a + (a >> 7));
        let s = swap(src);
        let cut = |v: u32| (v | ((v >> 8 & 0x0001_0001) * 255)) & 0x00ff_00ff; // stop at 255
        let rb = cut(((*dst & 0x00ff_00ff) * k >> 8 & 0x00ff_00ff) + (s & 0x00ff_00ff));
        // alpha is rounded up: what is drawn on something solid stays solid
        let ag = cut((((*dst >> 8 & 0x00ff_00ff) * k + 0x00ff_0000) >> 8 & 0x00ff_00ff) + (s >> 8 & 0x00ff_00ff));
        *dst = rb | ag << 8;
    }
}

// ------------------------------------------------------------------ textures

enum Pixels {
    Color(Arc<ColorImage>),
    /// The letters: only coverage.
    Alpha(Vec<u8>),
}

struct Texture {
    w: usize,
    h: usize,
    px: Pixels,
}

impl Texture {
    #[inline(always)]
    fn at(&self, x: usize, y: usize) -> u32 {
        match &self.px {
            Pixels::Color(c) => u32::from_le_bytes(c.pixels[y * self.w + x].to_array()),
            Pixels::Alpha(a) => a[y * self.w + x] as u32 * 0x0101_0101,
        }
    }
    /// Smoothed pixel at a position in 1/256 pixels.
    #[inline(always)]
    fn smooth(&self, x: i32, y: i32) -> u32 {
        let x = x.clamp(0, (self.w as i32 - 1) << 8);
        let y = y.clamp(0, (self.h as i32 - 1) << 8);
        let (x0, y0, fx, fy) = ((x >> 8) as usize, (y >> 8) as usize, (x & 255) as u32, (y & 255) as u32);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        if fx | fy == 0 {
            return self.at(x0, y0);
        }
        let top = lerp(self.at(x0, y0), self.at(x1, y0), fx);
        lerp(top, lerp(self.at(x0, y1), self.at(x1, y1), fx), fy)
    }
}

// ------------------------------------------------------------------ painter

/// The window's pixels.
pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    pub w: usize,
    pub h: usize,
    /// What is there before anything is drawn: SOLID, or 0 for a see-through window.
    pub empty: u32,
}

pub const SOLID: u32 = 0xff00_0000;

#[derive(Default)]
pub struct Painter {
    textures: HashMap<TextureId, Texture>,
    shown: Vec<ClippedShape>,
    ppp: f32,
    stale: bool,
}

impl Painter {
    /// Take over new pictures. Call for every frame, also when nothing is drawn.
    pub fn set_textures(&mut self, delta: &TexturesDelta) {
        for (id, d) in &delta.set {
            let [w, h] = d.image.size();
            let letters = |f: &egui::FontImage| f.srgba_pixels(None).map(|c| c.a()).collect::<Vec<u8>>();
            let Some([x, y]) = d.pos else {
                let px = match &d.image {
                    ImageData::Color(c) => Pixels::Color(c.clone()),
                    ImageData::Font(f) => Pixels::Alpha(letters(f)),
                };
                // the same picture may look different now
                self.stale |= self.textures.insert(*id, Texture { w, h, px }).is_some();
                continue;
            };
            let Some(t) = self.textures.get_mut(id) else { continue };
            let row = |k: usize| (y + k) * t.w + x;
            match (&mut t.px, &d.image) {
                // letters are only ever added, so what is on screen stays right
                (Pixels::Alpha(a), ImageData::Font(f)) => {
                    let new = letters(f);
                    (0..h).for_each(|k| a[row(k)..row(k) + w].copy_from_slice(&new[k * w..][..w]));
                }
                (Pixels::Color(a), ImageData::Color(c)) => {
                    let a = Arc::make_mut(a);
                    (0..h).for_each(|k| a.pixels[row(k)..row(k) + w].copy_from_slice(&c.pixels[k * w..][..w]));
                    self.stale = true;
                }
                _ => {}
            }
        }
    }

    pub fn free_textures(&mut self, delta: &TexturesDelta) {
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    /// Bring the canvas up to date and return what changed. `full`: its old contents can't be used.
    pub fn paint(&mut self, ctx: &egui::Context, shapes: Vec<ClippedShape>, ppp: f32, full: bool, to: &mut Canvas<'_>) -> Vec<Area> {
        let all = Area { l: 0, t: 0, r: to.w as i32, b: to.h as i32 };
        let areas = if full || self.stale || ppp != self.ppp {
            vec![all]
        } else {
            let mut d = Damage { list: Vec::new(), all, ppp };
            compare(&self.shown, &shapes, &mut |s| d.add(s));
            d.list
        };
        (self.ppp, self.stale) = (ppp, false);
        if areas.is_empty() {
            self.shown = shapes;
            return areas;
        }
        let needed = shapes.iter().filter(|s| areas.iter().any(|a| !bounds(s, ppp).and(*a).is_empty())).cloned().collect();
        self.shown = shapes;
        let parts = ctx.tessellate(needed, ppp);
        for a in &areas {
            for y in a.t..a.b {
                to.px[y as usize * to.w..][a.l as usize..a.r as usize].fill(to.empty);
            }
            for p in &parts {
                let clip = Area::new(p.clip_rect, ppp).and(*a);
                if let (Primitive::Mesh(m), false) = (&p.primitive, clip.is_empty()) {
                    if let Some(t) = self.textures.get(&m.texture_id) {
                        draw_mesh(m, t, ppp, clip, to);
                    }
                }
            }
        }
        areas
    }
}

/// Pixels a shape can touch.
fn bounds(s: &ClippedShape, ppp: f32) -> Area {
    let r = s.shape.visual_bounding_rect();
    if !r.is_positive() && !(r.width() >= 0.0 && r.height() >= 0.0) {
        return Area { l: 0, t: 0, r: 0, b: 0 };
    }
    Area::new(r.expand(2.0), ppp).and(Area::new(s.clip_rect, ppp))
}

struct Damage {
    list: Vec<Area>,
    all: Area,
    ppp: f32,
}

impl Damage {
    fn add(&mut self, s: &ClippedShape) {
        let mut a = bounds(s, self.ppp).and(self.all);
        if a.is_empty() {
            return;
        }
        // join areas that overlap or nearly fill their common rectangle, so nothing is drawn twice
        while let Some(i) = self.list.iter().position(|b| {
            let u = a.or(*b);
            !a.and(*b).is_empty() || u.size() <= (a.size() + b.size()) * 5 / 4 || self.list.len() > 12
        }) {
            a = a.or(self.list.swap_remove(i));
        }
        self.list.push(a);
    }
}

/// Report every shape that is not in both lists in the same order.
fn compare(old: &[ClippedShape], new: &[ClippedShape], changed: &mut impl FnMut(&ClippedShape)) {
    let (mut i, mut j) = (0, 0);
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            i += 1;
            j += 1;
            continue;
        }
        let same = |i: usize, j: usize| i < old.len() && j < new.len() && old[i] == new[j];
        let skip = (1..64).find_map(|d| {
            [(d, d), (0, d), (d, 0)].into_iter().find(|&(a, b)| same(i + a, j + b))
        });
        let (a, b) = skip.unwrap_or((old.len() - i, new.len() - j));
        old[i..i + a].iter().for_each(&mut *changed);
        new[j..j + b].iter().for_each(&mut *changed);
        i += a;
        j += b;
    }
    old[i..].iter().for_each(&mut *changed);
    new[j..].iter().for_each(&mut *changed);
}

// ------------------------------------------------------------------ drawing

/// First pixel whose centre is at or after `v`.
#[inline(always)]
fn edge(v: f32) -> i32 {
    (v - 0.5).ceil() as i32
}

fn draw_mesh(m: &Mesh, t: &Texture, ppp: f32, clip: Area, to: &mut Canvas<'_>) {
    let v = |i: u32| m.vertices[i as usize];
    let ix = &m.indices;
    let mut i = 0;
    while i + 2 < ix.len() {
        // letters and pictures: two triangles that form an upright rectangle
        if i + 5 < ix.len() && ix[i + 3] == ix[i + 2] && ix[i + 4] == ix[i + 1] {
            let (a, b, c, d) = (v(ix[i]), v(ix[i + 1]), v(ix[i + 2]), v(ix[i + 5]));
            let upright = a.pos.y == b.pos.y && c.pos.y == d.pos.y && a.pos.x == c.pos.x && b.pos.x == d.pos.x;
            let straight = a.uv.y == b.uv.y && c.uv.y == d.uv.y && a.uv.x == c.uv.x && b.uv.x == d.uv.x;
            if upright && straight && a.color == b.color && a.color == c.color && a.color == d.color {
                draw_rect(a, d, t, ppp, clip, to);
                i += 6;
                continue;
            }
        }
        draw_triangle([v(ix[i]), v(ix[i + 1]), v(ix[i + 2])], t, ppp, clip, to);
        i += 3;
    }
}

fn draw_rect(mut a: Vertex, mut d: Vertex, t: &Texture, ppp: f32, clip: Area, to: &mut Canvas<'_>) {
    // egui may start at any corner
    if a.pos.x > d.pos.x {
        std::mem::swap(&mut a.pos.x, &mut d.pos.x);
        std::mem::swap(&mut a.uv.x, &mut d.uv.x);
    }
    if a.pos.y > d.pos.y {
        std::mem::swap(&mut a.pos.y, &mut d.pos.y);
        std::mem::swap(&mut a.uv.y, &mut d.uv.y);
    }
    let (x0, y0, x1, y1) = (a.pos.x * ppp, a.pos.y * ppp, d.pos.x * ppp, d.pos.y * ppp);
    if !(x1 > x0 && y1 > y0) {
        return;
    }
    let area = Area { l: edge(x0), t: edge(y0), r: edge(x1), b: edge(y1) }.and(clip);
    if area.is_empty() {
        return;
    }
    let color = u32::from_le_bytes(a.color.to_array());
    let (tw, th) = (t.w as f32, t.h as f32);
    // texture position (1/256 px) of a window pixel
    let place = |p: i32, p0: f32, p1: f32, u0: f32, u1: f32| {
        ((u0 + (p as f32 + 0.5 - p0) / (p1 - p0) * (u1 - u0) - 0.5) * 256.0).round() as i32
    };
    if a.uv == d.uv {
        let c = mul(color, t.smooth((a.uv.x * tw * 256.0) as i32 - 128, (a.uv.y * th * 256.0) as i32 - 128));
        for y in area.t..area.b {
            fill(&mut to.px[y as usize * to.w..][area.l as usize..area.r as usize], c);
        }
        return;
    }
    let cols: Vec<i32> = (area.l..area.r).map(|x| place(x, x0, x1, a.uv.x * tw, d.uv.x * tw)).collect();
    for y in area.t..area.b {
        let ty = place(y, y0, y1, a.uv.y * th, d.uv.y * th);
        let row = &mut to.px[y as usize * to.w..][area.l as usize..area.r as usize];
        match &t.px {
            Pixels::Alpha(_) => {
                for (o, &tx) in row.iter_mut().zip(&cols) {
                    over(o, fade(color, t.smooth(tx, ty) & 255));
                }
            }
            Pixels::Color(_) if color == u32::MAX => {
                for (o, &tx) in row.iter_mut().zip(&cols) {
                    over(o, t.smooth(tx, ty));
                }
            }
            Pixels::Color(_) => {
                for (o, &tx) in row.iter_mut().zip(&cols) {
                    over(o, mul(color, t.smooth(tx, ty)));
                }
            }
        }
    }
}

fn fill(row: &mut [u32], c: u32) {
    if c >> 24 == 255 {
        row.fill(swap(c));
    } else if c != 0 {
        row.iter_mut().for_each(|o| over(o, c));
    }
}

fn draw_triangle(mut v: [Vertex; 3], t: &Texture, ppp: f32, clip: Area, to: &mut Canvas<'_>) {
    v.sort_by(|a, b| a.pos.y.total_cmp(&b.pos.y));
    let p = v.map(|v| [v.pos.x * ppp, v.pos.y * ppp]);
    let (top, bottom) = (edge(p[0][1]).max(clip.t), edge(p[2][1]).min(clip.b));
    let det = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
    if top >= bottom || det.abs() < 1e-6 || !det.is_finite() {
        return;
    }
    // Where a side crosses a pixel row. Neighbouring triangles compute it the same way, so they meet exactly.
    let cross = |a: [f32; 2], b: [f32; 2], y: f32| a[0] + (b[0] - a[0]) * ((y - a[1]) / (b[1] - a[1]));

    let flat = v[0].color == v[1].color && v[0].color == v[2].color;
    let plain = v[0].uv == v[1].uv && v[0].uv == v[2].uv;
    let (tw, th) = (t.w as f32 * 256.0, t.h as f32 * 256.0);
    let one = |v: &Vertex| t.smooth((v.uv.x * tw) as i32 - 128, (v.uv.y * th) as i32 - 128);
    let texel = if plain { one(&v[0]) } else { 0 };
    // values that change over the triangle: r g b a, u v
    let val = v.map(|v| {
        let c = v.color.to_array().map(|c| c as f32);
        [c[0], c[1], c[2], c[3], v.uv.x * tw - 128.0, v.uv.y * th - 128.0]
    });
    let (mut dx, mut dy) = ([0.0f32; 6], [0.0f32; 6]);
    for k in 0..6 {
        let (a, b) = (val[1][k] - val[0][k], val[2][k] - val[0][k]);
        dx[k] = (a * (p[2][1] - p[0][1]) - b * (p[1][1] - p[0][1])) / det;
        dy[k] = (b * (p[1][0] - p[0][0]) - a * (p[2][0] - p[0][0])) / det;
    }
    let solid = u32::from_le_bytes(v[0].color.to_array());

    for y in top..bottom {
        let yc = y as f32 + 0.5;
        let a = cross(p[0], p[2], yc);
        let b = if yc < p[1][1] { cross(p[0], p[1], yc) } else { cross(p[1], p[2], yc) };
        let (l, r) = (edge(a.min(b)).max(clip.l), edge(a.max(b)).min(clip.r));
        if l >= r {
            continue;
        }
        let row = &mut to.px[y as usize * to.w..][l as usize..r as usize];
        if flat && plain {
            fill(row, mul(solid, texel));
            continue;
        }
        let (ox, oy) = (l as f32 + 0.5 - p[0][0], yc - p[0][1]);
        let mut q: [f32; 6] = std::array::from_fn(|k| val[0][k] + dx[k] * ox + dy[k] * oy);
        for o in row {
            let c = if flat { solid } else { u32::from_le_bytes([0, 1, 2, 3].map(|k| (q[k] + 0.5) as u8)) };
            let s = if plain { texel } else { t.smooth(q[4] as i32, q[5] as i32) };
            over(o, if s == u32::MAX { c } else { mul(c, s) });
            (0..6).for_each(|k| q[k] += dx[k]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Color32, Pos2};

    fn scene(ctx: &egui::Context, hover: Option<Pos2>, extra: bool, time: f64) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 200.0))),
            time: Some(time),
            events: hover.map(egui::Event::PointerMoved).into_iter().collect(),
            ..Default::default()
        };
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.heading("Abstract Studio");
                for i in 0..4 {
                    let _ = ui.button(format!("Button {i}"));
                }
                if extra {
                    ui.painter().circle_filled(pos2(220.0, 120.0), 30.0, Color32::from_rgba_unmultiplied(255, 0, 0, 120));
                }
                ui.label("The end");
            });
        })
    }

    /// Drawing only the changes must give the same picture as drawing everything.
    #[test]
    fn partial_repaint_equals_full_repaint() {
        let ctx = egui::Context::default();
        let (mut part, mut full) = (Painter::default(), Painter::default());
        let (w, h) = (300usize, 200usize);
        let (mut a, mut b) = (vec![7u32; w * h], vec![7u32; w * h]);
        let steps = [(None, false), (Some(pos2(30.0, 50.0)), false), (Some(pos2(30.0, 80.0)), true), (Some(pos2(200.0, 10.0)), true), (None, false)];
        let mut small = 0;
        for (n, (hover, extra)) in steps.into_iter().cycle().take(20).enumerate() {
            let out = scene(&ctx, hover, extra, n as f64);
            part.set_textures(&out.textures_delta);
            full.set_textures(&out.textures_delta);
            let d = part.paint(&ctx, out.shapes.clone(), 1.0, n == 0, &mut Canvas { px: &mut a, w, h, empty: SOLID });
            full.paint(&ctx, out.shapes, 1.0, true, &mut Canvas { px: &mut b, w, h, empty: SOLID });
            assert!(a == b, "step {n} differs");
            small += d.iter().map(|a| a.size()).sum::<i64>();
        }
        assert!(small < 10 * (w * h) as i64, "too much was redrawn: {small}");
        assert!(a.iter().any(|&p| p & 255 > 100), "no text");
        assert!(a.iter().all(|&p| p >> 24 == 255), "a solid window has a see-through pixel");
    }

    #[test]
    fn plain_rectangles_are_filled() {
        let ctx = egui::Context::default();
        let mut p = Painter::default();
        for (round, c) in [(0.0, 27), (6.0, 27), (0.0, 250)] {
            let mut px = vec![0u32; 100 * 100];
            let r = Rect::from_min_size(pos2(10.0, 10.0), vec2(80.0, 60.0));
            let out = ctx.run(Default::default(), |ctx| {
                ctx.debug_painter().rect_filled(r, round, Color32::from_gray(c));
            });
            p.set_textures(&out.textures_delta);
            p.paint(&ctx, out.shapes, 1.0, true, &mut Canvas { px: &mut px, w: 100, h: 100, empty: 0 });
            let want = SOLID | c as u32 * 0x0001_0101;
            let inside = px.iter().filter(|&&v| v == want).count();
            assert!((4600..=4800).contains(&inside), "corner {round}, grey {c}: {inside} pixels");
        }
    }

    #[test]
    fn colours_mix_exactly() {
        let mut d = 0xff102030;
        over(&mut d, 0);
        assert_eq!(d, 0xff102030);
        over(&mut d, 0xff_30_20_10); // opaque b g r
        assert_eq!(d, 0xff102030);
        assert_eq!(mul(0xff804020, u32::MAX), 0xff804020);
        assert_eq!(fade(0xff804020, 255), 0xff804020);
        assert_eq!(lerp(0x11223344, 0x55667788, 0), 0x11223344);
        over(&mut d, 0x00ffffff); // light only: stops at white
        assert_eq!(d, 0xffffffff);
        for a in 0..=255u32 {
            let mut solid = SOLID;
            over(&mut solid, a * 0x0101_0101);
            assert_eq!(solid >> 24, 255, "alpha {a}");
            let mut glass = 0;
            over(&mut glass, a * 0x0101_0101);
            assert_eq!(glass, a * 0x0101_0101);
        }
    }
}
