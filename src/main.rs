//! Abstract Studio - turn photos into abstract art.
//!
//!   abstract-studio [PHOTO]                           open the app
//!   abstract-studio render IN OUT [key=value ...]     render from the command line
//!   abstract-studio looks IN FOLDER [key=value ...]   render every look, to compare them
//!   abstract-studio help                              list every setting

// No console window when you double-click the app; the CLI re-attaches to the terminal.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod analysis;
mod fields;
mod finish;
mod gui;
mod looks;
mod marks;
mod palette;
mod points;
mod scene;
mod settings;
mod soft;
mod styles;
mod theme;
mod tone;
mod util;
mod window;
mod backdrop;

use settings::*;
use std::path::Path;
use std::time::Instant;

pub fn load_image(path: &Path) -> Result<image::RgbaImage, String> {
    image::open(path).map(|i| i.to_rgba8()).map_err(|e| format!("can't open {}: {e}", path.display()))
}

/// Output size for a requested long side (None = original size).
pub fn output_size(orig: (u32, u32), long: Option<u32>) -> (u32, u32) {
    match long {
        None => orig,
        Some(l) => {
            let s = l as f32 / orig.0.max(orig.1) as f32;
            (((orig.0 as f32 * s).round() as u32).max(1), ((orig.1 as f32 * s).round() as u32).max(1))
        }
    }
}

pub fn save_output(art: &finish::Artwork, out: &Path, size: (u32, u32)) -> Result<(), String> {
    let is_svg = out.extension().map(|e| e.eq_ignore_ascii_case("svg")).unwrap_or(false);
    if let Some(dir) = out.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
    }
    if is_svg {
        let svg = art.svg(size.0, size.1).ok_or("this geometry is made of pixels and can't be saved as SVG")?;
        std::fs::write(out, svg).map_err(|e| e.to_string())
    } else {
        let img = art.render(size.0, size.1);
        let is_jpg = out
            .extension()
            .map(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
            .unwrap_or(false);
        if is_jpg {
            image::DynamicImage::ImageRgba8(img).to_rgb8().save(out).map_err(|e| e.to_string())
        } else {
            img.save(out).map_err(|e| e.to_string())
        }
    }
}

fn help() {
    println!(
        "Abstract Studio\n\n\
         abstract-studio [PHOTO]                      open the app\n\
         abstract-studio render IN OUT [key=value...] render one image (OUT: .png .jpg or .svg)\n\n\
         abstract-studio looks IN FOLDER [key=value...] render every look into a folder\n\n\
         looks and mixing:\n  \
         look         start from a ready-made look: {}\n  \
         geometry_from | color_from | texture_from | lighting_from | composition_from   borrow one part of another look\n  \
         mix          lay a second look on top   mix_amount 0..1\n  \
         mix_blend    {}\n  \
         mix_mask     {}\n\n\
         geometry:\n  \
         style        {}\n  \
         stroke_width   stroke_length   jitter 0..1   follow 0..1   angle degrees\n  \
         cell         size of dots, tiles, screens; gap between lines   tone 0..1 (dots)\n  \
         screen       {}   tile_shape {}\n  \
         abstraction 0..1 (photo)   softness 0..1 (sketch)\n  \
         method       smart | hybrid | edge | corner | random | silhouette\n  \
         points       number of points for the old methods (default 1500)\n  \
         min_size     smallest shape, px per 1000 px (default 10)\n  \
         max_size     largest shape, px per 1000 px (default 110)\n  \
         detail       0..1   feature_boost 0..1   edge_snap 0..1   cap_big true/false\n  \
         sample       dominant | average | center\n  \
         shading 0..1   curve 0..1.5   curve_flow true/false   smooth 0..1\n  \
         outline      width (0 = none)   outline_color #hex\n  \
         line_width   width   line_color image | #hex\n  \
         \n\
         colour:\n  \
         posterize    brightness steps, 0 = off   contrast   wash 0..1   pooling 0..1\n  \
         colors       original | image | nearest | gradient | remix\n  \
         palette      preset name ({}) or hex list like \"#112233,#ffcc00\"\n  \
         image_colors 2..32   variation 0..1   hue_shift degrees   saturation 0..3\n  \
         bg           auto | black | white | transparent | #hex\n  \
         clean_bg     true/false   bg_tolerance (default 14)\n  \
         \n\
         texture:      paper canvas bristle glass cracks grain (0..1)\n\
         lighting:     relief gloss shadow glow vignette (0..1)   light_angle degrees\n\
         composition:  ink 0..1   ink_width   ink_color #hex   wobble 0..1   swirl -1..1   kaleido segments\n  \
         margin width   glitch 0..1   glitch_kind {}\n\n  \
         seed         whole number   work_size  analysis size (default 1200)\n  \
         size         output long side in px (default: original size)",
        looks::LOOKS.iter().map(|l| l.key).collect::<Vec<_>>().join(" "),
        Blend::ALL.iter().map(|b| b.key()).collect::<Vec<_>>().join(" | "),
        MixMask::ALL.iter().map(|b| b.key()).collect::<Vec<_>>().join(" | "),
        Style::ALL.iter().map(|b| b.key()).collect::<Vec<_>>().join(" | "),
        Screen::ALL.iter().map(|b| b.key()).collect::<Vec<_>>().join(" | "),
        TileShape::ALL.iter().map(|b| b.key()).collect::<Vec<_>>().join(" | "),
        palette::PRESETS.iter().map(|p| p.0).collect::<Vec<_>>().join(", "),
        GlitchKind::ALL.iter().map(|b| b.key()).collect::<Vec<_>>().join(" | "),
    );
}

/// Settings and output size from `key=value` arguments. A look is applied first, wherever it stands.
fn parse_args(args: &[String]) -> Result<(Settings, Option<u32>), String> {
    let mut s = Settings::default();
    let mut size = None;
    let mut pairs = Vec::new();
    for kv in args {
        pairs.push(kv.split_once('=').ok_or(format!("'{kv}' should look like key=value"))?);
    }
    pairs.sort_by_key(|p| p.0 != "look");
    for (k, v) in pairs {
        if k == "size" {
            size = Some(v.parse::<u32>().map_err(|_| "size must be a number")?);
        } else {
            s.set(k, v)?;
        }
    }
    Ok((s, size))
}

fn cli_render(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: abstract-studio render IN OUT [key=value ...]".into());
    }
    let input = Path::new(&args[0]);
    let output = Path::new(&args[1]);
    let (s, size) = parse_args(&args[2..])?;
    let t = Instant::now();
    let img = load_image(input)?;
    let mut a = analysis::Analysis::new(&img, s.work_size);
    a.update_mask(&s);
    let art = finish::Artwork::new(&a, &s, &mut finish::Cache::default());
    let out = output_size(img.dimensions(), size);
    save_output(&art, output, out)?;
    println!(
        "{} -> {} ({} shapes, {}x{}, {:.2}s)",
        input.display(),
        output.display(),
        art.shape_count(),
        out.0,
        out.1,
        t.elapsed().as_secs_f32()
    );
    if s.has_finish() && output.extension().map(|e| e.eq_ignore_ascii_case("svg")).unwrap_or(false) {
        println!("note: SVG holds the drawing only; texture, lighting, composition and mixing need .png or .jpg");
    }
    Ok(())
}

/// Every look on one photo, one file each.
fn cli_looks(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: abstract-studio looks IN FOLDER [key=value ...]".into());
    }
    let (base, size) = parse_args(&args[2..])?;
    let img = load_image(Path::new(&args[0]))?;
    let mut a = analysis::Analysis::new(&img, base.work_size);
    a.update_mask(&base);
    let out = output_size(img.dimensions(), size);
    for l in looks::LOOKS {
        let t = Instant::now();
        // the given settings win over the look's own
        let mut s = l.settings(&base);
        for kv in &args[2..] {
            if let Some((k, v)) = kv.split_once('=').filter(|p| p.0 != "size" && p.0 != "look") {
                s.set(k, v)?;
            }
        }
        let art = finish::Artwork::new(&a, &s, &mut finish::Cache::default());
        save_output(&art, &Path::new(&args[1]).join(format!("{}.png", l.key)), out)?;
        println!("{:<14} {:.2}s", l.key, t.elapsed().as_secs_f32());
    }
    Ok(())
}

#[cfg(windows)]
fn attach_console() {
    extern "system" {
        fn AttachConsole(pid: u32) -> i32;
    }
    unsafe {
        AttachConsole(u32::MAX); // ATTACH_PARENT_PROCESS
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if !args.is_empty() {
        attach_console();
    }
    // more threads than this only spend more CPU time for the same picture
    let n = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let _ = rayon::ThreadPoolBuilder::new().num_threads(n).build_global();
    let res = match args.first().map(|s| s.as_str()) {
        None => gui::run(None),
        Some("render") => cli_render(&args[1..]),
        Some("looks") => cli_looks(&args[1..]),
        Some("help") | Some("--help") | Some("-h") => {
            help();
            Ok(())
        }
        // a photo: "Open with", or a file dropped on the program's icon
        Some(p) if Path::new(p).is_file() => gui::run(Some(p.into())),
        Some(other) => Err(format!("unknown command '{other}' (try: help)")),
    };
    if let Err(e) = res {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
