//! Ready-made looks. A look is only a set of choices for the five components
//! (geometry, colour, texture, lighting, composition), so any two can be combined.

use crate::settings::*;
use crate::util::parse_hex;

pub struct Look {
    pub key: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    set: fn(&mut Settings),
}

impl Look {
    /// This look, keeping the user's seed, working size, palette colours and backdrop detection.
    pub fn settings(&self, cur: &Settings) -> Settings {
        let mut s = Settings {
            seed: cur.seed,
            work_size: cur.work_size,
            palette: cur.palette.clone(),
            clean_bg: cur.clean_bg,
            bg_tolerance: cur.bg_tolerance,
            ..Settings::default()
        };
        (self.set)(&mut s);
        s
    }
}

pub fn find(key: &str) -> Result<&'static Look, String> {
    LOOKS.iter().find(|l| l.key == key).ok_or_else(|| {
        format!("unknown look '{key}' (try: {})", LOOKS.iter().map(|l| l.key).collect::<Vec<_>>().join(", "))
    })
}

fn paper(s: &mut Settings, hex: &str) {
    s.background = Background::Custom;
    s.bg_custom = parse_hex(hex).unwrap();
}

fn ink(s: &mut Settings, hex: &str) {
    s.line_color = LineColor::Single;
    s.outline_color = parse_hex(hex).unwrap();
}

fn neon(s: &mut Settings) {
    let p = crate::palette::PRESETS.iter().find(|p| p.0 == "Neon").unwrap();
    s.palette = p.1.iter().map(|h| parse_hex(h).unwrap()).collect();
    s.palette_mode = PaletteMode::Remix;
}

macro_rules! look {
    ($group:literal, $key:literal, $name:literal, |$s:ident| $body:block) => {
        Look { group: $group, key: $key, name: $name, set: |$s: &mut Settings| $body }
    };
}

pub static LOOKS: &[Look] = &[
    // ---------------------------------------------------------------- paint
    look!("Paint", "watercolor", "Watercolour", |s| {
        s.style = Style::Photo;
        s.abstraction = 0.7;
        s.saturation = 1.25;
        s.wash = 0.7;
        s.pooling = 0.75;
        s.texture.paper = 0.55;
        s.comp.wobble = 0.45;
        s.comp.margin = 26.0;
    }),
    look!("Paint", "inkwash", "Ink & watercolour", |s| {
        s.style = Style::Photo;
        s.abstraction = 0.75;
        s.saturation = 1.2;
        s.wash = 0.9;
        s.pooling = 0.5;
        s.texture.paper = 0.45;
        s.comp.wobble = 0.3;
        s.comp.margin = 26.0;
        s.comp.ink = 0.75;
        s.comp.ink_width = 1.1;
        s.comp.ink_color = [38, 32, 40];
    }),
    look!("Paint", "gouache", "Gouache", |s| {
        s.style = Style::Strokes;
        s.stroke_width = 22.0;
        s.stroke_length = 60.0;
        s.detail = 0.65;
        s.jitter = 0.15;
        s.palette_mode = PaletteMode::ImageColors;
        s.image_colors = 14;
        s.saturation = 1.15;
        s.texture.paper = 0.35;
        s.wash = 0.15;
    }),
    look!("Paint", "oil", "Oil painting", |s| {
        s.style = Style::Strokes;
        s.stroke_width = 16.0;
        s.stroke_length = 90.0;
        s.detail = 0.8;
        s.jitter = 0.28;
        s.saturation = 1.2;
        s.contrast = 1.08;
        s.texture.bristle = 0.55;
        s.texture.canvas = 0.12;
        s.light.relief = 0.35;
        s.light.gloss = 0.35;
    }),
    look!("Paint", "knife", "Palette knife", |s| {
        s.style = Style::Strokes;
        s.stroke_width = 34.0;
        s.stroke_length = 70.0;
        s.detail = 0.55;
        s.jitter = 0.4;
        s.saturation = 1.3;
        s.texture.bristle = 0.3;
        s.light.relief = 0.7;
        s.light.gloss = 0.5;
        s.light.shadow = 0.35;
    }),
    look!("Paint", "impressionism", "Impressionism", |s| {
        s.style = Style::Strokes;
        s.stroke_width = 11.0;
        s.stroke_length = 30.0;
        s.detail = 0.45;
        s.jitter = 0.95;
        s.saturation = 1.3;
        s.texture.bristle = 0.4;
        s.texture.canvas = 0.25;
        s.light.relief = 0.3;
        s.light.glow = 0.12;
    }),
    look!("Paint", "pointillism", "Pointillism", |s| {
        s.style = Style::Dots;
        s.cell = 7.0;
        s.tone = 0.0;
        s.jitter = 0.9;
        s.saturation = 1.35;
        s.texture.canvas = 0.2;
    }),
    look!("Paint", "fresco", "Old fresco", |s| {
        s.style = Style::Photo;
        s.abstraction = 0.55;
        s.saturation = 0.75;
        s.contrast = 0.9;
        s.wash = 0.5;
        s.texture.cracks = 0.8;
        s.texture.paper = 0.7;
        s.light.vignette = 0.3;
    }),
    // ---------------------------------------------------------------- drawing
    look!("Drawing", "pencil", "Pencil", |s| {
        s.style = Style::Sketch;
        s.stroke_width = 11.0;
        s.softness = 0.15;
        s.follow = 0.35;
        paper(s, "#f7f5f0");
        ink(s, "#34343a");
        s.texture.paper = 0.18;
        s.comp.ink = 0.6;
        s.comp.ink_width = 0.9;
        s.comp.ink_color = [62, 62, 68];
        s.comp.wobble = 0.1;
    }),
    look!("Drawing", "colorpencil", "Coloured pencil", |s| {
        s.style = Style::Sketch;
        s.stroke_width = 14.0;
        s.softness = 0.25;
        s.follow = 0.5;
        s.line_color = LineColor::Image;
        s.saturation = 1.5;
        paper(s, "#fbf9f4");
        s.texture.paper = 0.25;
        s.comp.ink = 0.4;
        s.comp.ink_width = 0.9;
        s.comp.ink_color = [70, 60, 70];
    }),
    look!("Drawing", "charcoal", "Charcoal", |s| {
        s.style = Style::Sketch;
        s.stroke_width = 26.0;
        s.stroke_length = 50.0;
        s.softness = 0.85;
        s.follow = 0.7;
        s.contrast = 1.25;
        paper(s, "#ece6da");
        ink(s, "#17151a");
        s.texture.paper = 0.4;
        s.comp.ink = 0.55;
        s.comp.ink_width = 2.4;
        s.comp.ink_color = [24, 22, 26];
        s.comp.wobble = 0.2;
        s.comp.margin = 14.0;
    }),
    look!("Drawing", "chalk", "Chalkboard", |s| {
        s.style = Style::Sketch;
        s.stroke_width = 20.0;
        s.softness = 0.6;
        s.follow = 0.4;
        paper(s, "#22332c");
        s.line_color = LineColor::Image;
        s.saturation = 0.8;
        s.texture.paper = 0.25;
        s.wash = 0.25;
    }),
    look!("Drawing", "hatching", "Pen hatching", |s| {
        s.style = Style::CrossHatch;
        s.cell = 5.5;
        s.line_width = 1.1;
        paper(s, "#faf6ec");
        ink(s, "#1a1a24");
        s.texture.paper = 0.15;
        s.comp.ink = 0.6;
        s.comp.ink_width = 1.0;
    }),
    look!("Drawing", "engraving", "Engraving", |s| {
        s.style = Style::FlowLines;
        s.cell = 4.6;
        s.line_width = 2.0;
        s.stroke_length = 90.0;
        s.contrast = 1.15;
        paper(s, "#f4ecd8");
        ink(s, "#2a2018");
        s.texture.paper = 0.25;
    }),
    look!("Drawing", "stippling", "Ink stippling", |s| {
        s.style = Style::Dots;
        s.cell = 3.4;
        s.detail = 0.4;
        paper(s, "#f8f5ee");
        ink(s, "#15151c");
        s.texture.paper = 0.12;
    }),
    // ---------------------------------------------------------------- comic
    look!("Comic", "cartoon", "Cartoon", |s| {
        s.style = Style::Photo;
        s.abstraction = 0.85;
        s.posterize = 5;
        s.saturation = 1.5;
        s.comp.ink = 0.85;
        s.comp.ink_width = 2.2;
        s.comp.ink_color = [16, 12, 20];
    }),
    look!("Comic", "anime", "Anime", |s| {
        s.style = Style::Photo;
        s.abstraction = 0.6;
        s.posterize = 9;
        s.saturation = 1.35;
        s.contrast = 0.95;
        s.comp.ink = 0.55;
        s.comp.ink_width = 1.0;
        s.comp.ink_color = [48, 32, 58];
        s.light.glow = 0.3;
    }),
    look!("Comic", "comic", "Comic print", |s| {
        s.style = Style::Halftone;
        s.screen = Screen::Cmyk;
        s.cell = 6.0;
        s.saturation = 1.4;
        s.contrast = 1.1;
        s.comp.ink = 0.8;
        s.comp.ink_width = 1.8;
        s.texture.paper = 0.15;
    }),
    look!("Comic", "manga", "Manga", |s| {
        s.style = Style::Halftone;
        s.cell = 4.2;
        s.posterize = 4;
        s.contrast = 1.2;
        paper(s, "#ffffff");
        ink(s, "#101014");
        s.comp.ink = 0.8;
        s.comp.ink_width = 1.4;
        s.comp.ink_color = [10, 10, 14];
    }),
    look!("Comic", "popart", "Pop art", |s| {
        s.style = Style::Organic;
        neon(s);
        s.variation = 0.0;
        s.outline = 3.0;
        s.outline_color = [0, 0, 0];
    }),
    look!("Comic", "papercut", "Paper cut-out", |s| {
        s.style = Style::Organic;
        s.min_size = 14.0;
        s.max_size = 260.0;
        s.detail = 0.35;
        s.smooth = 0.7;
        s.shading = 0.0;
        s.palette_mode = PaletteMode::ImageColors;
        s.image_colors = 7;
        s.saturation = 1.2;
        s.texture.paper = 0.4;
        s.light.shadow = 0.9;
    }),
    // ---------------------------------------------------------------- craft
    look!("Craft", "mosaic", "Mosaic", |s| {
        s.style = Style::Tiles;
        s.cell = 13.0;
        s.shading = 0.35;
        s.saturation = 1.2;
        s.outline = 1.8;
        s.outline_color = [58, 54, 50];
        s.light.relief = 0.35;
        s.light.gloss = 0.3;
        s.texture.grain = 0.15;
    }),
    look!("Craft", "stainedglass", "Stained glass", |s| {
        s.style = Style::Organic;
        s.min_size = 16.0;
        s.max_size = 110.0;
        s.smooth = 0.4;
        s.shading = 0.6;
        s.outline = 4.0;
        s.outline_color = [12, 12, 16];
        s.saturation = 1.6;
        s.contrast = 1.1;
        s.texture.glass = 0.35;
        s.light.relief = 0.15;
        s.light.glow = 0.35;
        s.light.vignette = 0.25;
    }),
    look!("Craft", "embroidery", "Embroidery", |s| {
        s.style = Style::Threads;
        s.stroke_width = 3.6;
        s.stroke_length = 26.0;
        s.jitter = 0.3;
        s.palette_mode = PaletteMode::ImageColors;
        s.image_colors = 18;
        s.saturation = 1.2;
        s.texture.canvas = 0.3;
    }),
    look!("Craft", "origami", "Origami", |s| {
        s.style = Style::LowPoly;
        s.min_size = 18.0;
        s.max_size = 110.0;
        s.shading = 0.7;
        s.texture.paper = 0.35;
        s.light.shadow = 0.4;
    }),
    look!("Craft", "hexagons", "Hexagon tiles", |s| {
        s.style = Style::Tiles;
        s.tile_shape = TileShape::Hex;
        s.cell = 17.0;
        s.outline = 1.4;
        s.outline_color = [24, 24, 30];
        s.light.relief = 0.25;
    }),
    look!("Craft", "bricks", "Toy bricks", |s| {
        s.style = Style::Tiles;
        s.tile_shape = TileShape::Brick;
        s.cell = 24.0;
        s.palette_mode = PaletteMode::ImageColors;
        s.image_colors = 16;
        s.saturation = 1.35;
        s.outline = 1.0;
        s.outline_color = [20, 20, 24];
        s.light.relief = 0.5;
        s.light.gloss = 0.4;
    }),
    look!("Craft", "pixels", "Pixel art", |s| {
        s.style = Style::Tiles;
        s.tile_shape = TileShape::Grid;
        s.cell = 8.0;
        s.shading = 0.0;
        s.palette_mode = PaletteMode::ImageColors;
        s.image_colors = 16;
        s.saturation = 1.25;
    }),
    // ---------------------------------------------------------------- digital
    look!("Digital", "neonstipple", "Neon stippling", |s| {
        s.style = Style::Dots;
        s.cell = 4.2;
        neon(s);
        s.variation = 0.3;
        s.jitter = 0.3;
        paper(s, "#07050f");
        s.light.glow = 0.7;
    }),
    look!("Digital", "neonlines", "Neon lines", |s| {
        s.style = Style::LineArt;
        s.line_width = 1.8;
        s.saturation = 1.6;
        s.background = Background::Black;
        s.light.glow = 0.7;
    }),
    look!("Digital", "wireframe", "Wireframe", |s| {
        s.style = Style::Wireframe;
        s.line_width = 1.0;
        s.saturation = 1.4;
        paper(s, "#080a12");
        s.light.glow = 0.4;
    }),
    look!("Digital", "blueprint", "Blueprint", |s| {
        s.style = Style::Wireframe;
        s.max_size = 60.0;
        s.line_width = 0.7;
        paper(s, "#123a73");
        ink(s, "#7fa8d8");
        s.comp.ink = 0.7;
        s.comp.ink_width = 1.2;
        s.comp.ink_color = [235, 243, 255];
        s.texture.paper = 0.25;
    }),
    look!("Digital", "flowlines", "Flow lines", |s| {
        s.style = Style::FlowLines;
        s.cell = 6.5;
        s.line_width = 2.4;
        s.saturation = 1.5;
        paper(s, "#0b0c14");
        s.light.glow = 0.3;
    }),
    look!("Digital", "ridges", "Ridge lines", |s| {
        s.style = Style::Ridges;
        s.cell = 8.0;
        s.line_width = 1.3;
        s.background = Background::Black;
        ink(s, "#f4f4f4");
        s.light.glow = 0.15;
    }),
    look!("Digital", "halftone", "Halftone", |s| {
        s.style = Style::Halftone;
        s.cell = 9.0;
        paper(s, "#f6efe2");
        ink(s, "#1b2a49");
    }),
    look!("Digital", "tv", "TV glitch", |s| {
        s.style = Style::Photo;
        s.abstraction = 0.0;
        s.saturation = 1.15;
        s.comp.glitch = 0.7;
        s.comp.glitch_kind = GlitchKind::Tv;
        s.light.glow = 0.2;
        s.light.vignette = 0.3;
    }),
    look!("Digital", "vhs", "VHS glitch", |s| {
        s.style = Style::Photo;
        s.abstraction = 0.0;
        s.comp.glitch = 0.75;
        s.comp.glitch_kind = GlitchKind::Vhs;
        s.texture.grain = 0.2;
    }),
    look!("Digital", "datamosh", "Data glitch", |s| {
        s.style = Style::Photo;
        s.abstraction = 0.0;
        s.saturation = 1.2;
        s.comp.glitch = 0.7;
        s.comp.glitch_kind = GlitchKind::Digital;
    }),
    look!("Digital", "radio", "Radio glitch", |s| {
        s.style = Style::Photo;
        s.abstraction = 0.0;
        s.comp.glitch = 0.7;
        s.comp.glitch_kind = GlitchKind::Radio;
    }),
    look!("Digital", "kaleidoscope", "Kaleidoscope", |s| {
        s.style = Style::CurvedShards;
        s.shading = 0.4;
        s.saturation = 1.4;
        s.comp.kaleido = 8;
        s.light.glow = 0.2;
    }),
    // ---------------------------------------------------------------- shapes
    look!("Shapes", "lowpoly", "Smart low poly", |_s| {}),
    look!("Shapes", "feathers", "Feathers", |s| {
        s.style = Style::CurvedShards;
        s.curve = 0.6;
        s.shading = 0.3;
    }),
    look!("Shapes", "painted", "Painted shapes", |s| {
        s.style = Style::Organic;
        s.smooth = 0.6;
    }),
    look!("Shapes", "crystal", "Crystal", |s| {
        s.style = Style::Crystals;
        s.outline = 0.8;
        s.outline_color = [10, 10, 14];
    }),
    // ---------------------------------------------------------------- old scripts
    look!("Old", "old_algo1", "Hybrid (algo1)", |s| {
        s.method = PointMethod::Hybrid;
        s.points = 1500;
        s.color_sample = ColorSample::Center;
        s.shading = 0.0;
        s.cap_big = true;
    }),
    look!("Old", "old_test1", "Wireframe (test1)", |s| {
        s.style = Style::Wireframe;
        s.method = PointMethod::Corner;
        s.points = 500;
        s.cap_big = false;
        ink(s, "#ffffff");
        s.line_width = 1.0;
        s.background = Background::Black;
    }),
    look!("Old", "old_test3", "Contour mesh (test3)", |s| {
        s.style = Style::Wireframe;
        s.method = PointMethod::Silhouette;
        s.points = 600;
        s.cap_big = false;
        ink(s, "#ffffff");
        s.line_width = 1.2;
        s.background = Background::Black;
    }),
    look!("Old", "old_test4", "Outline (test4)", |s| {
        s.style = Style::LineArt;
        ink(s, "#ff0000");
        s.line_width = 2.0;
        s.detail = 0.0;
        s.min_size = 25.0;
        s.max_size = 400.0;
        s.background = Background::Black;
    }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::Analysis;
    use crate::finish::{Artwork, Cache};

    /// Sky, ground and a shaded ball: edges, flat areas and gradients.
    fn picture() -> image::RgbaImage {
        image::RgbaImage::from_fn(300, 200, |x, y| {
            let (dx, dy) = (x as f32 - 150.0, y as f32 - 95.0);
            let r = (dx * dx + dy * dy).sqrt();
            let c = if r < 60.0 {
                [240.0 - r * 2.0, 90.0 + (dx + 60.0) / 2.0, 40.0]
            } else if y > 140 {
                [60.0, 120.0 - y as f32 / 4.0, 50.0]
            } else {
                [90.0, 140.0, 180.0 + y as f32 / 3.0]
            };
            image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255])
        })
    }

    fn draw(s: &Settings) -> image::RgbaImage {
        draw_photo(&picture(), s)
    }

    fn draw_photo(photo: &image::RgbaImage, s: &Settings) -> image::RgbaImage {
        let mut a = Analysis::new(photo, s.work_size);
        a.update_mask(s);
        Artwork::new(&a, s, &mut Cache::default()).render(300, 200)
    }

    fn look(key: &str) -> Settings {
        find(key).unwrap().settings(&Settings::default())
    }

    #[test]
    fn every_look_draws_something_and_repeats() {
        for l in LOOKS {
            let s = look(l.key);
            let a = draw(&s);
            assert_eq!(a.dimensions(), (300, 200));
            assert!(a == draw(&s), "{} is not repeatable", l.key);
            let first = a.get_pixel(150, 95);
            assert!(a.pixels().any(|p| p != first), "{} is blank", l.key);
        }
    }

    #[test]
    fn keys_are_unique() {
        for (i, l) in LOOKS.iter().enumerate() {
            assert!(LOOKS[..i].iter().all(|o| o.key != l.key && o.name != l.name), "{}", l.key);
        }
    }

    #[test]
    fn five_parts_add_up_to_the_whole_look() {
        let (base, other) = (look("oil"), look("stainedglass"));
        let mut all = base.clone();
        for p in Part::ALL {
            p.copy(&other, &mut all);
        }
        assert!(all == other);
        // one part alone leaves the rest untouched
        let mut one = base.clone();
        Part::Texture.copy(&other, &mut one);
        assert_eq!(one.texture, other.texture);
        assert_eq!(one.light, base.light);
        assert_eq!(one.style, base.style);
    }

    #[test]
    fn mixing_follows_the_mask() {
        let mut s = look("oil");
        let plain = draw(&s);
        for (k, v) in [("mix", "halftone"), ("mix_amount", "1"), ("mix_mask", "right")] {
            s.set(k, v).unwrap();
        }
        let mixed = draw(&s);
        assert_eq!(plain.get_pixel(20, 60), mixed.get_pixel(20, 60));
        assert!((220..300).any(|x| plain.get_pixel(x, 60) != mixed.get_pixel(x, 60)));
    }

    #[test]
    fn transparent_background_survives_the_finish() {
        // the ball on a plain backdrop
        let photo = image::RgbaImage::from_fn(300, 200, |x, y| {
            let r = (x as f32 - 150.0).hypot(y as f32 - 95.0);
            if r < 60.0 { image::Rgba([240 - (r * 2.0) as u8, 90, 40, 255]) } else { image::Rgba([225, 228, 230, 255]) }
        });
        for key in ["pencil", "stippling", "comic", "neonlines", "oil", "embroidery", "mosaic", "cartoon"] {
            let mut s = look(key);
            s.set("bg", "transparent").unwrap();
            s.set("glow", "0").unwrap();
            let img = draw_photo(&photo, &s);
            assert!(img.pixels().any(|p| p[3] == 0), "{key} lost its transparency");
            assert!(img.pixels().any(|p| p[3] > 100), "{key} drew nothing");
        }
    }

    #[test]
    fn finish_only_changes_reuse_the_drawing() {
        let mut s = look("oil");
        let key = s.drawing_key();
        s.set("relief", "0.9").unwrap();
        s.set("glitch", "0.5").unwrap();
        assert!(key == s.drawing_key());
        s.set("stroke_width", "30").unwrap();
        assert!(key != s.drawing_key());
    }
}
