//! Every knob the app exposes. The GUI edits one of these; the CLI parses `key=value` into one.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    /// Classic faceted triangles (your old algo1.py look, improved).
    LowPoly,
    /// Triangles whose edges are bent into smooth curves - feather / wing look.
    CurvedShards,
    /// Free-form shapes that follow the colour regions, with smooth curved borders.
    Organic,
    /// Voronoi cells - like cracked glass or crystals.
    Crystals,
    /// Only the triangle edges (your old test1 / test3 look).
    Wireframe,
    /// Glowing outlines of the shapes (your old test4 look, improved).
    LineArt,
    /// The photo itself, smoothed into paint-like patches. Base for watercolour, anime, glitches.
    Photo,
    /// Tapered brush strokes along the picture's flow, big ones first, small ones on details.
    Strokes,
    /// Short straight stitches with a highlight.
    Threads,
    /// Scattered round dots: stippling, pointillism, particles.
    Dots,
    /// Regular screen of dots / lines whose size follows brightness.
    Halftone,
    /// Tiles with grout: flowing mosaic, pixels, bricks, hexagons.
    Tiles,
    /// Grainy tone laid down in one direction: pencil, charcoal, chalk.
    Sketch,
    /// Clean pen lines, more layers in darker areas.
    CrossHatch,
    /// Long evenly spaced lines that follow the picture.
    FlowLines,
    /// Horizontal lines pushed up by brightness, like a 3D scan.
    Ridges,
}

impl Style {
    pub const ALL: [Style; 16] = [
        Style::LowPoly,
        Style::CurvedShards,
        Style::Organic,
        Style::Crystals,
        Style::Wireframe,
        Style::LineArt,
        Style::Photo,
        Style::Strokes,
        Style::Threads,
        Style::Dots,
        Style::Halftone,
        Style::Tiles,
        Style::Sketch,
        Style::CrossHatch,
        Style::FlowLines,
        Style::Ridges,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Style::LowPoly => "Low poly",
            Style::CurvedShards => "Curved shards",
            Style::Organic => "Organic shapes",
            Style::Crystals => "Crystals",
            Style::Wireframe => "Wireframe",
            Style::LineArt => "Line art",
            Style::Photo => "Smooth photo",
            Style::Strokes => "Brush strokes",
            Style::Threads => "Threads",
            Style::Dots => "Dots",
            Style::Halftone => "Halftone",
            Style::Tiles => "Tiles",
            Style::Sketch => "Sketch",
            Style::CrossHatch => "Cross hatching",
            Style::FlowLines => "Flow lines",
            Style::Ridges => "Ridge lines",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Style::LowPoly => "lowpoly",
            Style::CurvedShards => "curved",
            Style::Organic => "organic",
            Style::Crystals => "crystals",
            Style::Wireframe => "wireframe",
            Style::LineArt => "lineart",
            Style::Photo => "photo",
            Style::Strokes => "strokes",
            Style::Threads => "threads",
            Style::Dots => "dots",
            Style::Halftone => "halftone",
            Style::Tiles => "tiles",
            Style::Sketch => "sketch",
            Style::CrossHatch => "crosshatch",
            Style::FlowLines => "flowlines",
            Style::Ridges => "ridges",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Style::LowPoly => "Faceted triangles. Small near details, large in flat areas.",
            Style::CurvedShards => "Triangles with bent, curved edges: feathers, wings, petals.",
            Style::Organic => "Shapes that follow the colour regions, with smooth curvy borders.",
            Style::Crystals => "Voronoi cells, like crystals or cracked glass.",
            Style::Wireframe => "Only the edges of the triangle mesh.",
            Style::LineArt => "Outlines of the shapes, coloured by the image.",
            Style::Photo => "The photo smoothed into soft patches. Base for watercolour, anime and glitches.",
            Style::Strokes => "Brush strokes along the picture's flow, finer on details.",
            Style::Threads => "Short stitches with a highlight, like embroidery.",
            Style::Dots => "Scattered dots: stippling, pointillism, particles.",
            Style::Halftone => "A regular print screen: dot or line size follows brightness.",
            Style::Tiles => "Tiles with grout: mosaic, pixels, bricks, hexagons.",
            Style::Sketch => "Grainy pencil, charcoal or chalk tone.",
            Style::CrossHatch => "Pen lines, crossing more in dark areas.",
            Style::FlowLines => "Long, evenly spaced lines that follow the picture.",
            Style::Ridges => "Horizontal lines lifted by brightness, like a 3D scan.",
        }
    }
    /// Styles built from a point cloud (they use the point method settings).
    pub fn uses_points(self) -> bool {
        matches!(self, Style::LowPoly | Style::CurvedShards | Style::Crystals | Style::Wireframe)
    }
    /// Styles built from a colour segmentation.
    pub fn uses_regions(self) -> bool {
        matches!(self, Style::Organic | Style::LineArt)
    }
    /// Closed shapes with a fill colour (they use shape colour, facet shading and outline).
    pub fn is_filled(self) -> bool {
        matches!(self, Style::LowPoly | Style::CurvedShards | Style::Organic | Style::Crystals | Style::Tiles)
    }
    /// Marks on paper: ink colour from the image or a single colour; the background is the paper.
    /// Dark paper automatically flips it: marks go where the photo is bright.
    pub fn uses_ink(self) -> bool {
        matches!(
            self,
            Style::Wireframe
                | Style::LineArt
                | Style::Dots
                | Style::Halftone
                | Style::Sketch
                | Style::CrossHatch
                | Style::FlowLines
                | Style::Ridges
        )
    }
    /// Can be written as SVG.
    pub fn is_vector(self) -> bool {
        matches!(
            self,
            Style::LowPoly
                | Style::CurvedShards
                | Style::Wireframe
                | Style::Strokes
                | Style::Threads
                | Style::Dots
                | Style::FlowLines
                | Style::Ridges
        )
    }
}

/// A small enum with a command-line key and a label for every option.
macro_rules! choice {
    ($(#[$m:meta])* $name:ident { $($var:ident $key:literal $label:literal,)+ }) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum $name { $($var,)+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$var,)+];
            pub fn key(self) -> &'static str { match self { $($name::$var => $key,)+ } }
            pub fn name(self) -> &'static str { match self { $($name::$var => $label,)+ } }
            fn parse(v: &str) -> Result<$name, String> {
                Self::ALL.iter().copied().find(|o| o.key() == v).ok_or_else(|| {
                    format!("'{v}' should be one of: {}", Self::ALL.iter().map(|o| o.key()).collect::<Vec<_>>().join(", "))
                })
            }
        }
    };
}

choice!(
    /// Halftone cell shape.
    Screen { Dot "dot" "Dots", Line "line" "Lines", Square "square" "Squares", Cmyk "cmyk" "CMYK print", }
);
choice!(
    /// How tiles are laid out.
    TileShape { Flow "flow" "Mosaic (follows shapes)", Grid "grid" "Square pixels", Brick "brick" "Bricks", Hex "hex" "Hexagons", }
);
choice!(
    GlitchKind { Tv "tv" "Old TV (CRT)", Vhs "vhs" "VHS tape", Digital "digital" "Broken data", Radio "radio" "Radio interference", }
);
choice!(
    /// How the second look is laid over the first.
    Blend {
        Normal "normal" "Normal", Multiply "multiply" "Multiply (darken)", Screen "screen" "Screen (lighten)",
        Overlay "overlay" "Overlay", Color "color" "Only its colours", Detail "detail" "Only its light & dark",
    }
);
choice!(
    /// Where the second look shows.
    MixMask {
        All "all" "Everywhere", Shadows "shadows" "Dark areas", Highlights "highlights" "Bright areas",
        Details "details" "Detailed areas", Flat "flat" "Flat areas", Subject "subject" "Subject", Backdrop "backdrop" "Backdrop",
        Right "right" "Fade left to right", Bottom "bottom" "Fade top to bottom", Patches "patches" "Random patches",
    }
);

/// Texture component: what the surface is made of. All 0..1.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Texture {
    pub paper: f32,
    pub canvas: f32,
    /// Bristle marks along the stroke direction.
    pub bristle: f32,
    /// Wavy glass.
    pub glass: f32,
    /// Fine cracks, old varnish.
    pub cracks: f32,
    /// Film grain.
    pub grain: f32,
}

/// Lighting component. Amounts are 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lighting {
    /// Raised paint / carved surface.
    pub relief: f32,
    /// Shiny spots on raised parts.
    pub gloss: f32,
    /// Lighter shapes cast a shadow on darker ones.
    pub shadow: f32,
    pub glow: f32,
    pub vignette: f32,
    /// Degrees the light comes from (0 = right, 90 = top).
    pub light_angle: f32,
}

impl Default for Lighting {
    fn default() -> Self {
        Lighting { relief: 0.0, gloss: 0.0, shadow: 0.0, glow: 0.0, vignette: 0.0, light_angle: 130.0 }
    }
}

/// Composition component: outlines, distortion, frame and signal damage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Composition {
    /// 0..1, drawn contour lines on top.
    pub ink: f32,
    /// px per 1000 px
    pub ink_width: f32,
    pub ink_color: [u8; 3],
    /// 0..1, hand-made wobble.
    pub wobble: f32,
    /// -1..1
    pub swirl: f32,
    /// Mirror segments, 0 = off.
    pub kaleido: u32,
    /// Unpainted rough margin, px per 1000 px.
    pub margin: f32,
    /// 0..1
    pub glitch: f32,
    pub glitch_kind: GlitchKind,
}

impl Default for Composition {
    fn default() -> Self {
        Composition {
            ink: 0.0,
            ink_width: 1.4,
            ink_color: [20, 18, 24],
            wobble: 0.0,
            swirl: 0.0,
            kaleido: 0,
            margin: 0.0,
            glitch: 0.0,
            glitch_kind: GlitchKind::Tv,
        }
    }
}

/// A second complete look laid over the first one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    /// Key of the other look (see looks.rs); None = off.
    pub look: Option<&'static str>,
    pub amount: f32,
    pub blend: Blend,
    pub mask: MixMask,
}

impl Default for Mix {
    fn default() -> Self {
        Mix { look: None, amount: 0.5, blend: Blend::Normal, mask: MixMask::All }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PointMethod {
    /// New: detail-aware spacing. Small shapes on details/features, big in flat areas, capped both ways.
    Smart,
    /// Old: 80 % on Canny edges + 20 % random.
    Hybrid,
    /// Old: random Canny edge pixels.
    Edge,
    /// Old: Shi-Tomasi corners.
    Corner,
    /// Old: uniformly random.
    Random,
    /// Old (test3): points along the subject's outline only.
    Silhouette,
}

impl PointMethod {
    pub const ALL: [PointMethod; 6] = [
        PointMethod::Smart,
        PointMethod::Hybrid,
        PointMethod::Edge,
        PointMethod::Corner,
        PointMethod::Random,
        PointMethod::Silhouette,
    ];
    pub fn name(self) -> &'static str {
        match self {
            PointMethod::Smart => "Smart (detail aware)",
            PointMethod::Hybrid => "Hybrid (old)",
            PointMethod::Edge => "Edge (old)",
            PointMethod::Corner => "Corner (old)",
            PointMethod::Random => "Random (old)",
            PointMethod::Silhouette => "Silhouette (old test3)",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            PointMethod::Smart => "smart",
            PointMethod::Hybrid => "hybrid",
            PointMethod::Edge => "edge",
            PointMethod::Corner => "corner",
            PointMethod::Random => "random",
            PointMethod::Silhouette => "silhouette",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorSample {
    /// Colour that covers most of the shape (keeps small features crisp).
    Dominant,
    /// Mean of every pixel in the shape.
    Average,
    /// Pixel at the centre (the old script's way; noisy).
    Center,
}

impl ColorSample {
    pub const ALL: [ColorSample; 3] = [ColorSample::Dominant, ColorSample::Average, ColorSample::Center];
    pub fn name(self) -> &'static str {
        match self {
            ColorSample::Dominant => "Dominant",
            ColorSample::Average => "Average",
            ColorSample::Center => "Center pixel",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            ColorSample::Dominant => "dominant",
            ColorSample::Average => "average",
            ColorSample::Center => "center",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaletteMode {
    /// The image's own colours.
    Original,
    /// The image's own colours, reduced to its N main colours.
    ImageColors,
    /// Every shape snaps to the closest palette colour.
    Nearest,
    /// Image brightness mapped through the palette (dark colour -> light colour).
    Gradient,
    /// Image's colour groups swapped for palette colours (artsy recolour).
    Remix,
}

impl PaletteMode {
    pub const ALL: [PaletteMode; 5] = [
        PaletteMode::Original,
        PaletteMode::ImageColors,
        PaletteMode::Nearest,
        PaletteMode::Gradient,
        PaletteMode::Remix,
    ];
    pub fn name(self) -> &'static str {
        match self {
            PaletteMode::Original => "Original colours",
            PaletteMode::ImageColors => "Image's main colours",
            PaletteMode::Nearest => "Palette: nearest",
            PaletteMode::Gradient => "Palette: gradient map",
            PaletteMode::Remix => "Palette: remix",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            PaletteMode::Original => "original",
            PaletteMode::ImageColors => "image",
            PaletteMode::Nearest => "nearest",
            PaletteMode::Gradient => "gradient",
            PaletteMode::Remix => "remix",
        }
    }
    pub fn uses_palette(self) -> bool {
        matches!(self, PaletteMode::Nearest | PaletteMode::Gradient | PaletteMode::Remix)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Background {
    /// Detected background colour of the photo (black for your dragons).
    Auto,
    Black,
    White,
    Custom,
    Transparent,
}

impl Background {
    pub const ALL: [Background; 5] = [
        Background::Auto,
        Background::Black,
        Background::White,
        Background::Custom,
        Background::Transparent,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Background::Auto => "Auto (from photo)",
            Background::Black => "Black",
            Background::White => "White",
            Background::Custom => "Custom",
            Background::Transparent => "Transparent",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Background::Auto => "auto",
            Background::Black => "black",
            Background::White => "white",
            Background::Custom => "custom",
            Background::Transparent => "transparent",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineColor {
    /// Colour from the image / palette.
    Image,
    /// One colour (the outline colour).
    Single,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub style: Style,
    pub seed: u64,
    /// Long side (px) the analysis runs at. Bigger = slower but finer.
    pub work_size: u32,

    // ---- shape size / detail
    pub method: PointMethod,
    /// Points for the old methods (same meaning as `--points` in algo1.py).
    pub points: u32,
    /// Smallest shape, in px per 1000 px of image long side.
    pub min_size: f32,
    /// Largest shape, in px per 1000 px of image long side.
    pub max_size: f32,
    /// 0..1, how much details pull shapes towards `min_size`.
    pub detail: f32,
    /// 0..1, extra density on eyes / small high-contrast features.
    pub feature_boost: f32,
    /// 0..1, how strongly shape corners lock onto image edges.
    pub edge_snap: f32,
    /// Old methods: also fill empty areas so no shape grows past `max_size`.
    pub cap_big: bool,

    // ---- look
    pub color_sample: ColorSample,
    /// 0..1, faux-3D light/dark per facet.
    pub shading: f32,
    /// 0..1, how much curved-shard edges bend.
    pub curve: f32,
    /// Curved shards: neighbouring edges bend the same way (flowing) instead of randomly.
    pub curve_flow: bool,
    /// 0..1, Organic: how round / smooth the borders get.
    pub smooth: f32,
    /// px per 1000 px; 0 = none. Outlines between shapes (stained-glass look).
    pub outline: f32,
    pub outline_color: [u8; 3],
    /// Wireframe / line art: line thickness (px per 1000 px).
    pub line_width: f32,
    pub line_color: LineColor,

    // ---- marks (strokes, dots, screens, tiles); sizes in px per 1000 px
    /// Smooth photo: 0..1, how strongly texture melts into patches.
    pub abstraction: f32,
    /// Brush / thread width.
    pub stroke_width: f32,
    pub stroke_length: f32,
    /// 0..1, colour difference from stroke to stroke.
    pub jitter: f32,
    /// 1 = strokes follow the picture, 0 = they all run at `angle`.
    pub follow: f32,
    /// degrees
    pub angle: f32,
    /// Size of dots, tiles and screen cells; distance between lines.
    pub cell: f32,
    /// Dots: 0 = even cover, 1 = brightness decides where dots go.
    pub tone: f32,
    pub screen: Screen,
    pub tile_shape: TileShape,
    /// Sketch: 0 = sharp pencil, 1 = soft charcoal.
    pub softness: f32,

    // ---- colour
    /// Brightness steps, 0 = smooth.
    pub posterize: u32,
    /// multiplier
    pub contrast: f32,
    /// 0..1, watery uneven pigment.
    pub wash: f32,
    /// 0..1, pigment collecting at the edges of a wash.
    pub pooling: f32,
    pub palette_mode: PaletteMode,
    pub palette: Vec<[u8; 3]>,
    /// For ImageColors mode.
    pub image_colors: u32,
    /// 0..1, Nearest/Remix: keep some of the original light/dark variation.
    pub variation: f32,
    /// degrees
    pub hue_shift: f32,
    /// multiplier
    pub saturation: f32,

    // ---- background
    pub background: Background,
    pub bg_custom: [u8; 3],
    /// Paint shapes that are close to the photo's background as plain background.
    pub clean_bg: bool,
    /// Lab distance counted as "background".
    pub bg_tolerance: f32,

    // ---- finish: applied to the drawn picture
    pub texture: Texture,
    pub light: Lighting,
    pub comp: Composition,
    pub mix: Mix,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            style: Style::LowPoly,
            seed: 7,
            work_size: 1200,
            method: PointMethod::Smart,
            points: 1500,
            min_size: 10.0,
            max_size: 80.0,
            detail: 0.6,
            feature_boost: 0.6,
            edge_snap: 0.6,
            cap_big: true,
            color_sample: ColorSample::Dominant,
            shading: 0.25,
            curve: 0.5,
            curve_flow: true,
            smooth: 0.5,
            outline: 0.0,
            outline_color: [15, 15, 20],
            line_width: 1.5,
            line_color: LineColor::Image,
            abstraction: 0.4,
            stroke_width: 14.0,
            stroke_length: 60.0,
            jitter: 0.3,
            follow: 1.0,
            angle: 45.0,
            cell: 9.0,
            tone: 1.0,
            screen: Screen::Dot,
            tile_shape: TileShape::Flow,
            softness: 0.3,
            posterize: 0,
            contrast: 1.0,
            wash: 0.0,
            pooling: 0.0,
            palette_mode: PaletteMode::Original,
            palette: crate::palette::PRESETS[0].1.iter().map(|h| crate::util::parse_hex(h).unwrap()).collect(),
            image_colors: 8,
            variation: 0.35,
            hue_shift: 0.0,
            saturation: 1.0,
            background: Background::Auto,
            bg_custom: [20, 20, 28],
            clean_bg: true,
            bg_tolerance: 10.0,
            texture: Texture::default(),
            light: Lighting::default(),
            comp: Composition::default(),
            mix: Mix::default(),
        }
    }
}

impl Settings {
    /// The part that decides the drawing itself. When only the finish changed, the drawing is reused.
    pub fn drawing_key(&self) -> Settings {
        let mut k = self.clone();
        k.wash = 0.0;
        k.pooling = 0.0;
        k.texture = Texture::default();
        // embroidery shades its threads by the light direction
        k.light = Lighting { light_angle: self.light.light_angle, ..Lighting::default() };
        k.comp = Composition::default();
        k.mix = Mix::default();
        k
    }

    /// False when the drawing is shown as is (so an SVG looks the same as the PNG).
    pub fn has_finish(&self) -> bool {
        &self.drawing_key() != self
    }

    /// Plain number settings of the modular parts, by command-line key.
    fn number(&mut self, key: &str) -> Option<&mut f32> {
        Some(match key {
            "abstraction" => &mut self.abstraction,
            "stroke_width" => &mut self.stroke_width,
            "stroke_length" => &mut self.stroke_length,
            "jitter" => &mut self.jitter,
            "follow" => &mut self.follow,
            "angle" => &mut self.angle,
            "cell" => &mut self.cell,
            "tone" => &mut self.tone,
            "softness" => &mut self.softness,
            "contrast" => &mut self.contrast,
            "wash" => &mut self.wash,
            "pooling" => &mut self.pooling,
            "paper" => &mut self.texture.paper,
            "canvas" => &mut self.texture.canvas,
            "bristle" => &mut self.texture.bristle,
            "glass" => &mut self.texture.glass,
            "cracks" => &mut self.texture.cracks,
            "grain" => &mut self.texture.grain,
            "relief" => &mut self.light.relief,
            "gloss" => &mut self.light.gloss,
            "shadow" => &mut self.light.shadow,
            "glow" => &mut self.light.glow,
            "vignette" => &mut self.light.vignette,
            "light_angle" => &mut self.light.light_angle,
            "ink" => &mut self.comp.ink,
            "ink_width" => &mut self.comp.ink_width,
            "wobble" => &mut self.comp.wobble,
            "swirl" => &mut self.comp.swirl,
            "margin" => &mut self.comp.margin,
            "glitch" => &mut self.comp.glitch,
            "mix_amount" => &mut self.mix.amount,
            _ => return None,
        })
    }

    /// Apply one `key=value` pair (CLI). Returns an error message on bad input.
    pub fn set(&mut self, key: &str, val: &str) -> Result<(), String> {
        let f = || val.parse::<f32>().map_err(|_| format!("{key}: '{val}' is not a number"));
        let b = || match val {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" => Ok(false),
            _ => Err(format!("{key}: '{val}' should be true/false")),
        };
        if let Some(n) = self.number(key) {
            let v = f()?;
            if !v.is_finite() {
                return Err(format!("{key}: '{val}' is not a number"));
            }
            *n = v;
            return Ok(());
        }
        if let Some(part) = key.strip_suffix("_from") {
            let part = Part::parse(part)?;
            let look = crate::looks::find(val)?.settings(self);
            part.copy(&look, self);
            return Ok(());
        }
        match key {
            "look" => *self = crate::looks::find(val)?.settings(self),
            "mix" => self.mix.look = if val == "none" { None } else { Some(crate::looks::find(val)?.key) },
            "mix_blend" => self.mix.blend = Blend::parse(val)?,
            "mix_mask" => self.mix.mask = MixMask::parse(val)?,
            "screen" => self.screen = Screen::parse(val)?,
            "tile_shape" => self.tile_shape = TileShape::parse(val)?,
            "glitch_kind" => self.comp.glitch_kind = GlitchKind::parse(val)?,
            "ink_color" => self.comp.ink_color = crate::util::parse_hex(val).ok_or("bad ink_color")?,
            "posterize" => self.posterize = f()? as u32,
            "kaleido" => self.comp.kaleido = f()? as u32,
            "style" => {
                self.style = *Style::ALL.iter().find(|s| s.key() == val).ok_or(format!("unknown style '{val}'"))?
            }
            "method" => {
                self.method = *PointMethod::ALL
                    .iter()
                    .find(|s| s.key() == val)
                    .ok_or(format!("unknown method '{val}'"))?
            }
            "sample" => {
                self.color_sample = *ColorSample::ALL
                    .iter()
                    .find(|s| s.key() == val)
                    .ok_or(format!("unknown sample '{val}'"))?
            }
            "palette_mode" | "colors" => {
                self.palette_mode = *PaletteMode::ALL
                    .iter()
                    .find(|s| s.key() == val)
                    .ok_or(format!("unknown palette mode '{val}'"))?
            }
            "background" | "bg" => {
                if let Some(c) = crate::util::parse_hex(val) {
                    self.background = Background::Custom;
                    self.bg_custom = c;
                } else {
                    self.background = *Background::ALL
                        .iter()
                        .find(|s| s.key() == val)
                        .ok_or(format!("unknown background '{val}'"))?
                }
            }
            "palette" => {
                if let Some((_, p)) = crate::palette::PRESETS.iter().find(|(n, _)| n.eq_ignore_ascii_case(val)) {
                    self.palette = p.iter().map(|h| crate::util::parse_hex(h).unwrap()).collect();
                } else {
                    self.palette = crate::palette::parse_palette(val)?;
                }
                if self.palette_mode == PaletteMode::Original {
                    self.palette_mode = PaletteMode::Remix;
                }
            }
            "seed" => self.seed = val.parse().map_err(|_| "seed must be a whole number".to_string())?,
            "work_size" => self.work_size = f()? as u32,
            "points" => self.points = f()? as u32,
            "min_size" => self.min_size = f()?,
            "max_size" => self.max_size = f()?,
            "detail" => self.detail = f()?,
            "feature_boost" => self.feature_boost = f()?,
            "edge_snap" => self.edge_snap = f()?,
            "cap_big" => self.cap_big = b()?,
            "shading" => self.shading = f()?,
            "curve" => self.curve = f()?,
            "curve_flow" => self.curve_flow = b()?,
            "smooth" => self.smooth = f()?,
            "outline" => self.outline = f()?,
            "outline_color" => self.outline_color = crate::util::parse_hex(val).ok_or("bad outline_color")?,
            "line_width" => self.line_width = f()?,
            "line_color" => {
                if let Some(c) = crate::util::parse_hex(val) {
                    self.line_color = LineColor::Single;
                    self.outline_color = c;
                } else {
                    self.line_color = LineColor::Image;
                }
            }
            "image_colors" => self.image_colors = f()? as u32,
            "variation" => self.variation = f()?,
            "hue_shift" => self.hue_shift = f()?,
            "saturation" => self.saturation = f()?,
            "clean_bg" => self.clean_bg = b()?,
            "bg_tolerance" => self.bg_tolerance = f()?,
            _ => return Err(format!("unknown setting '{key}'")),
        }
        Ok(())
    }
}

choice!(
    /// The five components a look is made of. Each can be borrowed from another look.
    Part {
        Geometry "geometry" "Geometry", Color "color" "Colour", Texture "texture" "Texture",
        Lighting "lighting" "Lighting", Composition "composition" "Composition",
    }
);

impl Part {
    /// Copy only this component from one look into another.
    pub fn copy(self, from: &Settings, to: &mut Settings) {
        match self {
            Part::Texture => to.texture = from.texture,
            Part::Lighting => to.light = from.light,
            Part::Composition => to.comp = from.comp,
            Part::Color => copy_color(from, to),
            Part::Geometry => {
                // everything that isn't one of the other parts
                let keep = to.clone();
                *to = Settings { texture: keep.texture, light: keep.light, comp: keep.comp, mix: keep.mix, ..from.clone() };
                copy_color(&keep, to);
            }
        }
    }
}

fn copy_color(from: &Settings, to: &mut Settings) {
    to.palette_mode = from.palette_mode;
    to.palette = from.palette.clone();
    to.image_colors = from.image_colors;
    to.variation = from.variation;
    to.hue_shift = from.hue_shift;
    to.saturation = from.saturation;
    to.posterize = from.posterize;
    to.contrast = from.contrast;
    to.wash = from.wash;
    to.pooling = from.pooling;
}
