//! The desktop app: controls on the left, live preview on the right.
//! All heavy work runs on a worker thread so the window never freezes.

use crate::analysis::Analysis;
use crate::window::Shade;
use crate::theme::{self, card, combo, field, field_color, row, segment, Theme};
use crate::palette::{self, PRESETS};
use crate::finish::{Artwork, Cache};
use crate::looks::{self, LOOKS};
use crate::settings::*;
use crate::util::{from_u8, lab_to_rgb, parse_hex, rgb_to_lab, to_hex, to_u8};
use image::RgbaImage;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ------------------------------------------------------------------ worker

enum Job {
    Load(PathBuf),
    Render(Settings, u64),
    Export { settings: Settings, path: PathBuf, long_side: Option<u32>, svg: bool },
    ExtractPalette(Settings, usize),
}

enum Reply {
    Loaded { name: String, size: (u32, u32), original: RgbaImage },
    Preview { gen: u64, img: RgbaImage, shapes: usize, secs: f32 },
    Exported(Result<PathBuf, String>),
    Palette(Vec<[u8; 3]>),
    Thumb { gen: u64, key: &'static str, img: RgbaImage },
    Error(String),
}

/// After this long without work the worker keeps only the small photo.
const REST: Duration = Duration::from_secs(10);

struct Photo {
    path: PathBuf,
    size: (u32, u32),
    /// The file's pixels. Read again when needed after a rest.
    full: Option<RgbaImage>,
    /// Work size and the photo at that size.
    small: Option<(u32, RgbaImage)>,
}

impl Photo {
    fn at(&mut self, work_size: u32) -> Result<RgbaImage, String> {
        if let Some((_, img)) = self.small.as_ref().filter(|s| s.0 == work_size) {
            return Ok(img.clone());
        }
        if self.full.is_none() {
            self.full = Some(crate::load_image(&self.path)?);
        }
        let img = Analysis::shrink(self.full.as_ref().unwrap(), work_size);
        self.small = Some((work_size, img.clone()));
        Ok(img)
    }
}

struct Worker {
    photo: Option<Photo>,
    analysis: Option<(u32, Analysis)>,
    last: Option<(Settings, Artwork)>,
    cache: Cache,
}

impl Worker {
    fn analysis(&mut self, s: &Settings) -> Result<&mut Analysis, String> {
        let photo = self.photo.as_mut().ok_or("no photo loaded")?;
        if self.analysis.as_ref().map(|a| a.0) != Some(s.work_size) {
            self.analysis = None; // free the old one first
            let long = photo.size.0.max(photo.size.1);
            self.analysis = Some((s.work_size, Analysis::of_small(photo.at(s.work_size)?, long)));
        }
        let a = &mut self.analysis.as_mut().unwrap().1;
        a.update_mask(s);
        Ok(a)
    }

    /// Give back everything that can be computed again in a moment.
    fn rest(&mut self) {
        self.analysis = None;
        self.last = None;
        self.cache.clear();
        if let Some(p) = self.photo.as_mut().filter(|p| p.small.is_some()) {
            p.full = None;
        }
        crate::util::trim_heap();
    }

    fn scene(&mut self, s: &Settings) -> Result<&Artwork, String> {
        if self.last.as_ref().map(|l| &l.0 != s).unwrap_or(true) {
            let mut cache = std::mem::take(&mut self.cache);
            let art = self.analysis(s).map(|a| Artwork::new(a, s, &mut cache));
            self.cache = cache;
            self.last = Some((s.clone(), art?));
        }
        Ok(&self.last.as_ref().unwrap().1)
    }

    fn run(&mut self, job: Job, tx: &Sender<Reply>) {
        match job {
            Job::Load(p) => match crate::load_image(&p) {
                Ok(img) => {
                    let size = img.dimensions();
                    let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    let mut photo = Photo { path: p, size, full: Some(img), small: None };
                    // shown for comparing, and ready for the first drawing
                    let original = photo.at(Settings::default().work_size).unwrap_or_default();
                    self.photo = Some(photo);
                    self.analysis = None;
                    self.last = None;
                    self.cache.clear();
                    let _ = tx.send(Reply::Loaded { name, size, original });
                }
                Err(e) => {
                    let _ = tx.send(Reply::Error(e));
                }
            },
            Job::Render(s, gen) => {
                let t = Instant::now();
                let _ = tx.send(match self.scene(&s) {
                    Ok(scene) => {
                        let (w, h) = scene.size();
                        let shapes = scene.shape_count();
                        let img = scene.render(w as u32, h as u32);
                        Reply::Preview { gen, img, shapes, secs: t.elapsed().as_secs_f32() }
                    }
                    Err(e) => Reply::Error(e),
                });
            }
            Job::Export { settings, path, long_side, svg } => {
                let orig = match &self.photo {
                    Some(p) => p.size,
                    None => return,
                };
                let size = crate::output_size(orig, long_side);
                let res = match self.scene(&settings) {
                    Ok(scene) => {
                        let mut r = crate::save_output(scene, &path, size).map(|_| path.clone());
                        if r.is_ok() && svg && scene.svg(1, 1).is_some() {
                            r = crate::save_output(scene, &path.with_extension("svg"), size).map(|_| path.clone());
                        }
                        r
                    }
                    Err(e) => Err(e),
                };
                let _ = tx.send(Reply::Exported(res));
            }
            Job::ExtractPalette(s, k) => {
                if let Ok(a) = self.analysis(&s) {
                    let step = ((a.w * a.h) / 40_000).max(1);
                    let samples: Vec<[f32; 3]> = (0..a.w * a.h)
                        .step_by(step)
                        .filter(|&i| !a.is_bg_px(&s, i))
                        .map(|i| a.lab[i])
                        .collect();
                    let c = palette::kmeans(&samples, k, s.seed);
                    let _ = tx.send(Reply::Palette(c.iter().map(|l| to_u8(lab_to_rgb(*l))).collect()));
                }
            }
        }
    }
}

fn spawn_worker(ctx: egui::Context) -> (Sender<Job>, Sender<Reply>, Receiver<Reply>) {
    let (jtx, jrx) = channel::<Job>();
    let (rtx, rrx) = channel::<Reply>();
    let replies = rtx.clone();
    std::thread::spawn(move || {
        let mut w = Worker { photo: None, analysis: None, last: None, cache: Cache::default() };
        loop {
            let first = match jrx.recv_timeout(REST) {
                Ok(j) => j,
                Err(RecvTimeoutError::Timeout) => {
                    w.rest();
                    match jrx.recv() {
                        Ok(j) => j,
                        Err(_) => return,
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // Drain the queue: only the newest preview matters while a slider is being dragged.
            let mut jobs = vec![first];
            while let Ok(j) = jrx.try_recv() {
                jobs.push(j);
            }
            let last_render = jobs.iter().rposition(|j| matches!(j, Job::Render(..)));
            let last_load = jobs.iter().rposition(|j| matches!(j, Job::Load(..)));
            for (i, job) in jobs.into_iter().enumerate() {
                let keep = match job {
                    Job::Render(..) => Some(i) == last_render,
                    Job::Load(..) => Some(i) == last_load,
                    _ => true,
                };
                if keep {
                    w.run(job, &rtx);
                    ctx.request_repaint();
                }
            }
        }
    });
    (jtx, replies, rrx)
}

/// Draws looks small, on the user's own photo, but only those that are asked for (= visible).
/// Stops when another photo is opened.
fn spawn_thumbs(ctx: egui::Context, photo: RgbaImage, gen: u64, live: Arc<AtomicU64>, tx: Sender<Reply>) -> Sender<Vec<&'static str>> {
    let (ask, asked) = channel::<Vec<&'static str>>();
    std::thread::spawn(move || {
        // two threads: many small pictures gain little from more, and the main picture goes first
        let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads(2).build() else { return };
        let base = Settings { work_size: 240, ..Settings::default() };
        let mut done = HashSet::new();
        let mut want = Vec::new();
        let mut analysis = None;
        while done.len() < LOOKS.len() && live.load(Ordering::Relaxed) == gen {
            while let Ok(w) = asked.try_recv() {
                want = w;
            }
            let Some(l) = LOOKS.iter().find(|l| want.contains(&l.key) && !done.contains(l.key)) else {
                match asked.recv() {
                    Ok(w) => want = w,
                    Err(_) => return,
                }
                continue;
            };
            let img = pool.install(|| {
                let a = analysis.get_or_insert_with(|| {
                    let mut a = Analysis::new(&photo, base.work_size);
                    a.update_mask(&base);
                    a
                });
                let img = Artwork::new(a, &l.settings(&base), &mut Cache::default()).render(a.w as u32, a.h as u32);
                thumbnail(img)
            });
            done.insert(l.key);
            if tx.send(Reply::Thumb { gen, key: l.key, img }).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    });
    ask
}

/// Cut to the shape of a card and shrink. Tall photos: the upper part, where faces are.
fn thumbnail(img: RgbaImage) -> RgbaImage {
    const W: u32 = 180;
    const H: u32 = 133;
    let (w, h) = img.dimensions();
    let k = (w as f32 / W as f32).min(h as f32 / H as f32);
    let (cw, ch) = (((W as f32 * k) as u32).clamp(1, w), ((H as f32 * k) as u32).clamp(1, h));
    let cut = image::imageops::crop_imm(&img, (w - cw) / 2, ((h - ch) as f32 * 0.3) as u32, cw, ch);
    image::imageops::resize(&*cut, W, H, image::imageops::FilterType::Triangle)
}

// ------------------------------------------------------------------ app

struct App {
    theme: Theme,
    jobs: Sender<Job>,
    replies: Receiver<Reply>,
    thumb_tx: Sender<Reply>,
    thumb_live: Arc<AtomicU64>,
    /// Tells the thumbnail thread which looks are on screen without a picture.
    thumb_ask: Option<Sender<Vec<&'static str>>>,
    wanted: RefCell<Vec<&'static str>>,
    asked: Vec<&'static str>,
    thumbs: HashMap<&'static str, egui::TextureHandle>,
    root: PathBuf,
    gallery: Vec<PathBuf>,
    current: Option<PathBuf>,
    name: String,
    orig_size: (u32, u32),
    original: Option<egui::TextureHandle>,
    preview: Option<egui::TextureHandle>,
    settings: Settings,
    sent: Option<Settings>,
    gen: u64,
    shown_gen: u64,
    busy: bool,
    status: String,
    palette_text: String,
    palette_error: Option<String>,
    export_long: u32,
    export_mode: usize, // 0 original, 1 custom
    export_svg: bool,
    extract_k: usize,
    look: &'static str,
    keep_colors: bool,
    tab: Tab,
    group: &'static str,
    open_parts: [bool; 6],
    export_open: bool,
    last_saved: Option<PathBuf>,
    failed: bool,
    // canvas
    zoom: f32,
    pan: egui::Vec2,
    compare: bool,
    split: f32,
    moving_split: bool,
    // undo
    undo: Vec<State>,
    redo: Vec<State>,
    settled: State,
}

type State = (Settings, &'static str);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Looks,
    Adjust,
    Mix,
}

/// The project folder: the nearest parent (of the cwd or the exe) that has an `images` folder,
/// or the program's own folder.
fn find_root() -> PathBuf {
    let mut starts = vec![std::env::current_dir().unwrap_or_default()];
    if let Ok(exe) = std::env::current_exe() {
        starts.push(exe);
    }
    for s in starts {
        for dir in s.ancestors() {
            if dir.join("images").is_dir() {
                return dir.to_path_buf();
            }
        }
    }
    // an installed copy has no images folder: keep its pictures next to the program
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    beside.filter(|d| d.join("outputs").is_dir()).unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

fn list_images(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.extension()
                        .map(|e| {
                            let e = e.to_string_lossy().to_lowercase();
                            ["png", "jpg", "jpeg", "webp", "bmp"].contains(&e.as_str())
                        })
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn swatch(ui: &mut egui::Ui, c: [u8; 3], size: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    ui.painter().rect_filled(rect, 3.0, egui::Color32::from_rgb(c[0], c[1], c[2]));
    resp
}

/// A small file that remembers something between runs: `last_photo.txt`, `theme.txt`.
fn memory_file(name: &str) -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("AbstractStudio").join(name))
}

fn remember(name: &str, value: &str) {
    if let Some(f) = memory_file(name) {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, value);
    }
}

fn saved_theme() -> Theme {
    let name = memory_file("theme.txt").and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    Theme::ALL.iter().copied().find(|t| t.name().eq_ignore_ascii_case(name.trim())).unwrap_or(Theme::System)
}

/// `name.png`, or `name_2.png`, `name_3.png`... when that exists, so nothing is overwritten.
fn unused(p: PathBuf) -> PathBuf {
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let ext = p.extension().unwrap_or_default().to_string_lossy().to_string();
    let mut out = p.clone();
    let mut n = 2;
    while out.exists() {
        out = p.with_file_name(format!("{stem}_{n}.{ext}"));
        n += 1;
    }
    out
}

fn show_in_folder(p: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
    }
    #[cfg(not(windows))]
    if let Some(d) = p.parent() {
        let _ = std::process::Command::new("xdg-open").arg(d).spawn();
    }
}

fn to_texture(ctx: &egui::Context, name: &str, img: &RgbaImage) -> egui::TextureHandle {
    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
    ctx.load_texture(name, ci, egui::TextureOptions::LINEAR)
}

fn amount(ui: &mut egui::Ui, v: &mut f32, name: &str, hint: &str) {
    field(ui, name, egui::Slider::new(v, 0.0..=1.0)).on_hover_text(hint);
}

impl App {
    fn new(ctx: &egui::Context, first: Option<PathBuf>) -> App {
        theme::apply(ctx);
        let (jobs, thumb_tx, replies) = spawn_worker(ctx.clone());
        let root = find_root();
        let gallery = list_images(&root.join("images"));
        let settings = Settings::default();
        let palette_text = settings.palette.iter().map(|c| to_hex(*c)).collect::<Vec<_>>().join(" ");
        let mut app = App {
            jobs,
            replies,
            thumb_tx,
            thumb_live: Arc::new(AtomicU64::new(0)),
            thumb_ask: None,
            wanted: RefCell::default(),
            asked: Vec::new(),
            thumbs: HashMap::new(),
            root,
            gallery,
            current: None,
            name: String::new(),
            orig_size: (0, 0),
            original: None,
            preview: None,
            settled: (settings.clone(), "lowpoly"),
            settings,
            sent: None,
            gen: 0,
            shown_gen: 0,
            busy: false,
            status: "Open a photo to start.".into(),
            palette_text,
            palette_error: None,
            export_long: 4000,
            export_mode: 0,
            export_svg: false,
            extract_k: 6,
            look: "lowpoly",
            keep_colors: false,
            tab: Tab::Looks,
            group: "All",
            open_parts: [true, false, false, false, false, false],
            export_open: false,
            last_saved: None,
            failed: false,
            zoom: 1.0,
            pan: egui::Vec2::ZERO,
            compare: false,
            split: 0.5,
            moving_split: false,
            undo: Vec::new(),
            redo: Vec::new(),
            theme: saved_theme(),
        };
        if let Some(first) = first.or_else(|| app.gallery.first().cloned()) {
            app.open(first);
        }
        app
    }

    fn open(&mut self, p: PathBuf) {
        // the arrows step through the folder this photo is in
        if let Some(dir) = p.parent() {
            self.gallery = list_images(dir);
        }
        self.current = Some(p.clone());
        self.preview = None;
        self.original = None;
        self.sent = None;
        self.failed = false;
        self.last_saved = None;
        (self.zoom, self.pan) = (1.0, egui::Vec2::ZERO);
        self.thumb_live.fetch_add(1, Ordering::Relaxed); // stops the old thumbnails
        self.status = format!("Loading {} ...", p.display());
        let _ = self.jobs.send(Job::Load(p));
    }

    fn set_palette(&mut self, p: Vec<[u8; 3]>) {
        self.palette_text = p.iter().map(|c| to_hex(*c)).collect::<Vec<_>>().join(" ");
        self.settings.palette = p;
        self.palette_error = None;
        if !self.settings.palette_mode.uses_palette() {
            self.settings.palette_mode = PaletteMode::Remix;
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(r) = self.replies.try_recv() {
            match r {
                Reply::Loaded { name, size, original } => {
                    self.name = name;
                    self.orig_size = size;
                    self.original = Some(to_texture(ctx, "original", &original));
                    self.status = format!("{} - {} x {} px", self.name, size.0, size.1);
                    self.sent = None; // force a render
                    self.thumbs.clear();
                    let gen = self.thumb_live.load(Ordering::Relaxed);
                    self.asked.clear();
                    self.thumb_ask =
                        Some(spawn_thumbs(ctx.clone(), original, gen, self.thumb_live.clone(), self.thumb_tx.clone()));
                    if let Some(p) = &self.current {
                        remember("last_photo.txt", &p.to_string_lossy());
                    }
                }
                Reply::Preview { gen, img, shapes, secs } => {
                    if gen >= self.shown_gen {
                        self.shown_gen = gen;
                        self.preview = Some(to_texture(ctx, "preview", &img));
                        let count = if shapes > 0 { format!("   {shapes} shapes") } else { String::new() };
                        let (w, h) = self.orig_size;
                        self.status = format!("{w} x {h} px{count}   drawn in {secs:.2} s");
                        self.failed = false;
                        self.last_saved = None;
                    }
                    if gen == self.gen {
                        self.busy = false;
                    }
                }
                Reply::Exported(Ok(p)) => {
                    self.status = format!("Saved {}", p.display());
                    self.last_saved = Some(p);
                    self.failed = false;
                }
                Reply::Exported(Err(e)) => {
                    self.status = format!("Couldn't save: {e}");
                    self.failed = true;
                }
                Reply::Thumb { gen, key, img } => {
                    if gen == self.thumb_live.load(Ordering::Relaxed) {
                        self.thumbs.insert(key, to_texture(ctx, key, &img));
                    }
                }
                Reply::Palette(p) => self.set_palette(p),
                Reply::Error(e) => {
                    self.status = e;
                    self.failed = true;
                    self.busy = false;
                }
            }
        }
        if self.original.is_some() && self.sent.as_ref() != Some(&self.settings) {
            self.gen += 1;
            self.busy = true;
            self.sent = Some(self.settings.clone());
            let _ = self.jobs.send(Job::Render(self.settings.clone(), self.gen));
        }
    }

    fn export(&mut self, path: PathBuf) {
        let long_side = if self.export_mode == 0 { None } else { Some(self.export_long.max(64)) };
        self.status = format!("Saving {} ...", path.display());
        let _ = self.jobs.send(Job::Export { settings: self.settings.clone(), path, long_side, svg: self.export_svg });
    }

    fn default_out_name(&self) -> String {
        // the look is part of the name so different looks don't overwrite each other
        let mix = self.settings.mix.look.map(|m| format!("+{m}")).unwrap_or_default();
        format!("{}_{}{}_{}.png", self.name, self.look, mix, self.settings.seed)
    }

    // ---------------------------------------------------------- panels

    fn pick_file(&mut self) {
        let dir = self.current.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).unwrap_or_else(|| self.root.join("images"));
        if let Some(p) = rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp"])
            .set_directory(dir)
            .pick_file()
        {
            self.open(p);
        }
    }

    /// Next (+1) or previous (-1) photo in the folder.
    fn step(&mut self, by: isize) {
        let n = self.gallery.len() as isize;
        if n > 0 {
            let i = self.gallery.iter().position(|p| Some(p) == self.current.as_ref()).unwrap_or(0) as isize;
            self.open(self.gallery[(i + by).rem_euclid(n) as usize].clone());
        }
    }

    fn quick_save(&mut self) {
        if self.original.is_some() {
            let p = unused(self.root.join("outputs").join("studio").join(self.default_out_name()));
            self.export(p);
        }
    }

    // ---- undo: a step is stored whenever the settings came to rest

    fn track(&mut self, ctx: &egui::Context) {
        let resting = !ctx.input(|i| i.pointer.any_down());
        if resting && (self.settings != self.settled.0 || self.look != self.settled.1) {
            let now = (self.settings.clone(), self.look);
            self.undo.push(std::mem::replace(&mut self.settled, now));
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
    }

    fn travel(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some(s) = from.pop() {
            to.push(std::mem::replace(&mut self.settled, s));
            (self.settings, self.look) = self.settled.clone();
            self.sync_palette_text();
        }
    }

    fn surprise(&mut self) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        let mut rng = crate::util::Rng::new(t);
        let pool: Vec<_> = LOOKS.iter().filter(|l| l.group != "Old" && l.key != self.look).collect();
        self.apply_look(pool[rng.range(pool.len())]);
        self.settings.seed = rng.range(100_000) as u64;
    }

    fn apply_look(&mut self, l: &'static looks::Look) {
        let old = self.settings.clone();
        self.settings = l.settings(&old);
        self.settings.mix = old.mix;
        if self.keep_colors {
            Part::Color.copy(&old, &mut self.settings);
        }
        self.look = l.key;
        self.sync_palette_text();
    }

    fn sync_palette_text(&mut self) {
        self.palette_text = self.settings.palette.iter().map(|c| to_hex(*c)).collect::<Vec<_>>().join(" ");
        self.palette_error = None;
    }

    fn looks_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            let mut names = vec!["All"];
            for l in LOOKS {
                if names.last() != Some(&l.group) {
                    names.push(l.group);
                }
            }
            for g in names {
                ui.selectable_value(&mut self.group, g, g);
            }
        });
        ui.checkbox(&mut self.keep_colors, "Keep my colours when switching looks");
        ui.add_space(2.0);
        let mut pick = None;
        egui::ScrollArea::vertical().id_salt(("looks", self.group)).auto_shrink([false, false]).show(ui, |ui| {
            pick = self.look_grid(ui, Some(self.look), self.group);
        });
        if let Some(l) = pick {
            self.apply_look(l);
        }
    }

    /// Thumbnails of the looks in a group ("All" = every group with a title).
    fn look_grid(&self, ui: &mut egui::Ui, current: Option<&str>, only: &str) -> Option<&'static looks::Look> {
        let mut pick = None;
        let gap = 8.0;
        let room = ui.available_width() - 4.0;
        let cols = ((room + gap) / 116.0).floor().max(2.0);
        let w = ((room + gap) / cols - gap).floor();
        let mut done: Vec<&str> = Vec::new();
        for l in LOOKS {
            let g = l.group;
            if done.contains(&g) || (only != "All" && only != g) {
                continue;
            }
            done.push(g);
            if only == "All" {
                ui.add_space(4.0);
                theme::caption(ui, if g == "Old" { "Old scripts" } else { g });
            }
            let items: Vec<_> = LOOKS.iter().filter(|l| l.group == g).collect();
            for line in items.chunks(cols as usize) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for l in line {
                        let pic = self.thumbs.get(l.key);
                        let r = card(ui, w, pic, l.name, current == Some(l.key));
                        if pic.is_none() && ui.is_rect_visible(r.rect) {
                            self.wanted.borrow_mut().push(l.key);
                        }
                        if r.clicked() {
                            pick = Some(*l);
                        }
                    }
                });
            }
        }
        ui.add_space(12.0);
        pick
    }

    fn mix_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().id_salt("mix").auto_shrink([false, false]).show(ui, |ui| {
            theme::caption(ui, "Borrow one part");
            ui.label(egui::RichText::new("Swap a single part of this picture for the same part of another look.").weak());
            for &part in Part::ALL {
                let mut pick = None;
                row(ui, part.name(), |ui| {
                    egui::ComboBox::from_id_salt(part.key())
                        .selected_text("Take from...")
                        .width(ui.available_width() - 6.0)
                        .height(460.0)
                        .show_ui(ui, |ui| {
                            for l in LOOKS {
                                if ui.selectable_label(false, format!("{}: {}", l.group, l.name)).clicked() {
                                    pick = Some(l);
                                }
                            }
                        });
                });
                if let Some(l) = pick {
                    let from = l.settings(&self.settings);
                    part.copy(&from, &mut self.settings);
                    self.sync_palette_text();
                }
            }
            ui.add_space(10.0);
            theme::caption(ui, "Lay a second look on top");
            let m = &mut self.settings.mix;
            match m.look.and_then(|k| looks::find(k).ok()) {
                Some(l) => {
                    row(ui, "Second look", |ui| {
                        ui.label(l.name);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_space(6.0);
                            if ui.button("Remove").clicked() {
                                m.look = None;
                            }
                        });
                    });
                    field(ui, "Amount", egui::Slider::new(&mut m.amount, 0.0..=1.0));
                    combo(ui, "Blend", &mut m.blend, Blend::ALL, Blend::name);
                    combo(ui, "Where", &mut m.mask, MixMask::ALL, MixMask::name);
                }
                None => {
                    ui.label(egui::RichText::new("Pick one below to blend it with the current look.").weak());
                }
            }
            if let Some(l) = self.look_grid(ui, self.settings.mix.look, "All") {
                self.settings.mix.look = Some(l.key);
            }
        });
    }

    fn adjust_tab(&mut self, ui: &mut egui::Ui) {
        const NAMES: [&str; 6] = ["1  Geometry", "2  Colour", "3  Texture", "4  Lighting", "5  Composition", "Background"];
        let look = looks::find(self.look).unwrap();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Starting from").weak());
            ui.label(egui::RichText::new(look.name).color(theme::now().accent));
        });
        egui::ScrollArea::vertical().id_salt("adjust").auto_shrink([false, false]).show(ui, |ui| {
            for (i, name) in NAMES.iter().enumerate() {
                let fresh = self.without_part(look, i);
                let mut open = self.open_parts[i];
                if theme::section(ui, name, &mut open, fresh != self.settings) {
                    self.settings = fresh;
                    self.sync_palette_text();
                }
                self.open_parts[i] = open;
                if open {
                    match i {
                        0 => self.style_section(ui),
                        1 => self.color_section(ui),
                        2 => self.texture_section(ui),
                        3 => self.lighting_section(ui),
                        4 => self.composition_section(ui),
                        _ => self.background_section(ui),
                    }
                    ui.add_space(10.0);
                }
            }
            ui.add_space(12.0);
        });
    }

    /// The current settings with section `i` set back to what the look gives.
    fn without_part(&self, look: &looks::Look, i: usize) -> Settings {
        let base = look.settings(&self.settings);
        let mut s = self.settings.clone();
        if let Some(part) = Part::ALL.get(i) {
            part.copy(&base, &mut s);
            // the background has its own section
            (s.background, s.bg_custom) = (self.settings.background, self.settings.bg_custom);
        } else {
            let plain = Settings::default();
            (s.background, s.bg_custom) = (base.background, base.bg_custom);
            (s.clean_bg, s.bg_tolerance) = (plain.clean_bg, plain.bg_tolerance);
        }
        s
    }

    fn texture_section(&mut self, ui: &mut egui::Ui) {
        let t = &mut self.settings.texture;
        amount(ui, &mut t.paper, "Paper", "Rough paper grain");
        amount(ui, &mut t.canvas, "Canvas / fabric", "Woven cloth");
        amount(ui, &mut t.bristle, "Brush bristles", "Fine ridges along the stroke direction");
        amount(ui, &mut t.glass, "Wavy glass", "Uneven hand-made glass");
        amount(ui, &mut t.cracks, "Cracks", "Old, cracked paint");
        amount(ui, &mut t.grain, "Film grain", "Fine noise");
    }

    fn lighting_section(&mut self, ui: &mut egui::Ui) {
        let l = &mut self.settings.light;
        amount(ui, &mut l.relief, "Relief", "Thick paint, raised tiles");
        amount(ui, &mut l.gloss, "Gloss", "Shiny spots on raised parts (needs relief or a texture)");
        amount(ui, &mut l.shadow, "Shadow", "Lighter shapes cast a shadow, like stacked paper");
        amount(ui, &mut l.glow, "Glow", "Bright parts shine");
        amount(ui, &mut l.vignette, "Dark corners", "Vignette");
        field(ui, "Light from", egui::Slider::new(&mut l.light_angle, 0.0..=360.0).suffix("°"))
            .on_hover_text("0 = right, 90 = top, 180 = left");
    }

    fn composition_section(&mut self, ui: &mut egui::Ui) {
        let c = &mut self.settings.comp;
        field_color(ui, "Ink lines", egui::Slider::new(&mut c.ink, 0.0..=1.0), &mut c.ink_color);
        if c.ink > 0.0 {
            field(ui, "Ink width", egui::Slider::new(&mut c.ink_width, 0.5..=6.0));
        }
        amount(ui, &mut c.wobble, "Hand wobble", "Edges wander a little");
        field(ui, "Swirl", egui::Slider::new(&mut c.swirl, -1.0..=1.0));
        field(ui, "Kaleidoscope", egui::Slider::new(&mut c.kaleido, 0..=16)).on_hover_text("Mirror segments, 0 = off");
        field(ui, "Unpainted margin", egui::Slider::new(&mut c.margin, 0.0..=80.0));
        amount(ui, &mut c.glitch, "Glitch", "Damaged signal");
        if c.glitch > 0.0 {
            combo(ui, "Glitch type", &mut c.glitch_kind, GlitchKind::ALL, GlitchKind::name);
        }
    }

    fn style_section(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        combo(ui, "Drawn with", &mut s.style, &Style::ALL, Style::name);
        ui.label(egui::RichText::new(s.style.hint()).weak());

        let shapes = s.style.uses_points() || s.style.uses_regions();
        ui.add_space(4.0);
        if shapes || matches!(s.style, Style::Strokes | Style::Dots) {
            field(ui, "Detail", egui::Slider::new(&mut s.detail, 0.0..=1.0))
                .on_hover_text("How much of the picture counts as detailed (gets small shapes)");
        }
        if s.style == Style::Photo {
            amount(ui, &mut s.abstraction, "Abstraction", "How strongly texture melts into soft patches");
        }
        if matches!(s.style, Style::Strokes | Style::Threads | Style::Sketch) {
            field(ui, "Stroke width", egui::Slider::new(&mut s.stroke_width, 2.0..=60.0).logarithmic(true));
        }
        if matches!(s.style, Style::Strokes | Style::Threads | Style::Sketch | Style::FlowLines) {
            field(ui, "Stroke length", egui::Slider::new(&mut s.stroke_length, 5.0..=200.0).logarithmic(true));
        }
        if matches!(s.style, Style::Dots | Style::Halftone | Style::Tiles | Style::CrossHatch | Style::FlowLines | Style::Ridges) {
            let label = match s.style {
                Style::Dots => "Dot size",
                Style::Tiles => "Tile size",
                Style::Halftone => "Cell size",
                _ => "Line distance",
            };
            field(ui, label, egui::Slider::new(&mut s.cell, 2.5..=60.0).logarithmic(true));
        }
        if s.style == Style::Dots {
            amount(ui, &mut s.tone, "Follow brightness", "0 = dots everywhere (pointillism), 1 = dots only where there is tone (stippling)");
        }
        if s.style == Style::Halftone {
            combo(ui, "Screen", &mut s.screen, Screen::ALL, Screen::name);
        }
        if s.style == Style::Tiles {
            combo(ui, "Layout", &mut s.tile_shape, TileShape::ALL, TileShape::name);
        }
        if s.style == Style::Sketch {
            amount(ui, &mut s.softness, "Softness", "0 = sharp pencil, 1 = smudged charcoal");
        }
        let flows = matches!(s.style, Style::Strokes | Style::Threads | Style::Sketch | Style::FlowLines)
            || (s.style == Style::Tiles && s.tile_shape == TileShape::Flow);
        if flows {
            amount(ui, &mut s.follow, "Follow the picture", "1 = along the shapes in the photo, 0 = all in one direction");
        }
        if flows || matches!(s.style, Style::Halftone | Style::CrossHatch) {
            field(ui, "Angle", egui::Slider::new(&mut s.angle, 0.0..=180.0).suffix("°"));
        }
        if matches!(s.style, Style::Strokes | Style::Threads | Style::Dots) {
            amount(ui, &mut s.jitter, "Colour variation", "How much neighbouring strokes differ in colour");
        }
        if shapes {
            ui.add_space(4.0);
            field(ui, "Smallest shape", egui::Slider::new(&mut s.min_size, 3.0..=60.0))
                .on_hover_text("Size of shapes on details, in px per 1000 px of image");
            if s.max_size < s.min_size + 5.0 {
                s.max_size = s.min_size + 5.0;
            }
            field(ui, "Largest shape", egui::Slider::new(&mut s.max_size, 10.0..=400.0).logarithmic(true))
                .on_hover_text("Size of shapes in flat areas. Keeps big areas from turning into giant shapes.");
            field(ui, "Feature boost", egui::Slider::new(&mut s.feature_boost, 0.0..=1.0))
                .on_hover_text("Extra small shapes on eyes, noses and other small high-contrast spots");
            field(ui, "Edge snap", egui::Slider::new(&mut s.edge_snap, 0.0..=1.0))
                .on_hover_text("How hard shape borders stick to outlines in the photo (stops features mixing with neighbours)");
        }
        if s.style.uses_points() {
            ui.add_space(4.0);
            combo(ui, "Point method", &mut s.method, &PointMethod::ALL, PointMethod::name);
            if s.method != PointMethod::Smart {
                field(ui, "Points", egui::Slider::new(&mut s.points, 50..=8000).logarithmic(true));
                ui.checkbox(&mut s.cap_big, "Fill empty areas up to the largest shape");
            }
        }
        if s.style.is_filled() {
            combo(ui, "Shape colour", &mut s.color_sample, &ColorSample::ALL, ColorSample::name);
            field(ui, "Facet shading", egui::Slider::new(&mut s.shading, 0.0..=1.0))
                .on_hover_text("Light / dark per facet for a carved 3D look");
        }
        if s.style == Style::CurvedShards {
            field(ui, "Curve", egui::Slider::new(&mut s.curve, 0.0..=1.5));
            ui.checkbox(&mut s.curve_flow, "Flowing curves (all bend the same way, like feathers)");
        }
        if s.style.uses_regions() {
            field(ui, "Smooth borders", egui::Slider::new(&mut s.smooth, 0.0..=1.0));
        }
        if s.style.is_filled() {
            let label = if s.style == Style::Tiles { "Grout" } else { "Outline" };
            field_color(ui, label, egui::Slider::new(&mut s.outline, 0.0..=8.0), &mut s.outline_color);
        }
        if matches!(s.style, Style::Wireframe | Style::LineArt | Style::CrossHatch | Style::FlowLines | Style::Ridges) {
            field(ui, "Line width", egui::Slider::new(&mut s.line_width, 0.3..=8.0));
        }
        if s.style.uses_ink() && !(s.style == Style::Halftone && s.screen == Screen::Cmyk) {
            row(ui, "Line colour", |ui| {
                ui.radio_value(&mut s.line_color, LineColor::Image, "From photo");
                ui.radio_value(&mut s.line_color, LineColor::Single, "One colour");
                if s.line_color == LineColor::Single {
                    ui.color_edit_button_srgb(&mut s.outline_color);
                }
            });
        }
        row(ui, "Random layout", |ui| {
            ui.add(egui::DragValue::new(&mut s.seed));
            if ui.button("Shuffle").on_hover_text("Same settings, different random layout").clicked() {
                s.seed = s.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) % 100_000;
            }
        });
        field(ui, "Working size", egui::Slider::new(&mut s.work_size, 400..=3000))
            .on_hover_text("Bigger = finer analysis but slower. Export is always sharp at full size.");
    }

    fn color_section(&mut self, ui: &mut egui::Ui) {
        {
            let s = &mut self.settings;
            combo(ui, "Colours", &mut s.palette_mode, &PaletteMode::ALL, PaletteMode::name);
            match s.palette_mode {
                PaletteMode::Original => {}
                PaletteMode::ImageColors => {
                    field(ui, "Number of colours", egui::Slider::new(&mut s.image_colors, 2..=24));
                }
                PaletteMode::Nearest | PaletteMode::Remix => {
                    field(ui, "Keep shading", egui::Slider::new(&mut s.variation, 0.0..=1.0));
                }
                PaletteMode::Gradient => {}
            }
        }

        self.color_sliders(ui);
        ui.add_space(8.0);
        theme::caption(ui, "Palette");
        ui.label(egui::RichText::new("Pick a preset or edit the colours to recolour the picture. Right-click a colour to remove it.").weak());
        self.palette_editor(ui);
    }

    fn palette_editor(&mut self, ui: &mut egui::Ui) {
        // current palette: click a swatch to edit, right click to remove
        let mut remove = None;
        ui.horizontal_wrapped(|ui| {
            let n = self.settings.palette.len();
            for (i, c) in self.settings.palette.iter_mut().enumerate() {
                let r = ui.color_edit_button_srgb(c);
                if n > palette::MIN_COLORS {
                    r.context_menu(|ui| {
                        if ui.button("Remove colour").clicked() {
                            remove = Some(i);
                            ui.close_menu();
                        }
                    });
                }
            }
            if n < palette::MAX_COLORS && ui.button("+").on_hover_text("Add a colour").clicked() {
                let last = *self.settings.palette.last().unwrap();
                let mut l = rgb_to_lab(from_u8(last));
                l[0] = (l[0] + 25.0) % 100.0;
                self.settings.palette.push(to_u8(lab_to_rgb(l)));
            }
        });
        if let Some(i) = remove {
            self.settings.palette.remove(i);
        }
        ui.add_space(4.0);
        ui.label("Or paste 2 to 16 hex colours:");
        let te = ui.add(egui::TextEdit::multiline(&mut self.palette_text).desired_rows(2).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            if ui.button("Use these").clicked() || (te.lost_focus() && te.changed()) {
                match palette::parse_palette(&self.palette_text) {
                    Ok(p) => self.set_palette(p),
                    Err(e) => self.palette_error = Some(e),
                }
            }
            if ui.button("Copy").clicked() {
                let t = self.settings.palette.iter().map(|c| to_hex(*c)).collect::<Vec<_>>().join(" ");
                ui.ctx().copy_text(t.clone());
                self.palette_text = t;
            }
        });
        if let Some(e) = &self.palette_error {
            ui.colored_label(theme::now().error, e);
        }
        ui.horizontal(|ui| {
            if ui.button("Take from this photo").clicked() {
                let _ = self.jobs.send(Job::ExtractPalette(self.settings.clone(), self.extract_k));
            }
            ui.add(egui::DragValue::new(&mut self.extract_k).range(2..=16).suffix(" colours"));
        });

        ui.add_space(6.0);
        let mut chosen = None;
        egui::Grid::new("presets").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            for (name, cols) in PRESETS {
                let rgb: Vec<[u8; 3]> = cols.iter().map(|h| parse_hex(h).unwrap()).collect();
                if ui.button(*name).clicked() {
                    chosen = Some(rgb.clone());
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for c in &rgb {
                        if swatch(ui, *c, 14.0).clicked() {
                            chosen = Some(rgb.clone());
                        }
                    }
                });
                ui.end_row();
            }
        });
        if let Some(p) = chosen {
            self.set_palette(p);
        }

    }

    fn color_sliders(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        field(ui, "Hue shift", egui::Slider::new(&mut s.hue_shift, -180.0..=180.0));
        field(ui, "Saturation", egui::Slider::new(&mut s.saturation, 0.0..=2.5));
        field(ui, "Contrast", egui::Slider::new(&mut s.contrast, 0.0..=2.0));
        field(ui, "Brightness steps", egui::Slider::new(&mut s.posterize, 0..=12)).on_hover_text("Flat cartoon shading, 0 = off");
        amount(ui, &mut s.wash, "Watery wash", "Pigment spreads unevenly, like watercolour");
        amount(ui, &mut s.pooling, "Pigment pooling", "Darker rims where a wash dries");
    }

    fn background_section(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        if s.style.uses_ink() {
            ui.label(egui::RichText::new("This is the paper. On dark paper, marks go where the photo is bright.").weak());
        }
        combo(ui, "Background", &mut s.background, &Background::ALL, Background::name);
        if s.background == Background::Custom {
            row(ui, "Colour", |ui| {
                ui.color_edit_button_srgb(&mut s.bg_custom);
            });
        }
        ui.checkbox(&mut s.clean_bg, "Replace the photo's plain backdrop with it");
        if s.clean_bg {
            field(ui, "Tolerance", egui::Slider::new(&mut s.bg_tolerance, 2.0..=40.0));
        }
    }

    fn export_window(&mut self, ctx: &egui::Context) {
        let mut open = self.export_open;
        egui::Window::new("Export")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(340.0)
            .anchor(egui::Align2::RIGHT_TOP, [-12.0, 56.0])
            .show(ctx, |ui| {
                ui.set_width(330.0);
                row(ui, "Size", |ui| {
                    ui.radio_value(&mut self.export_mode, 0, "Original");
                    ui.radio_value(&mut self.export_mode, 1, "Custom");
                });
                if self.export_mode == 1 {
                    row(ui, "Long side", |ui| {
                        ui.add(egui::DragValue::new(&mut self.export_long).range(64..=16000).speed(10).suffix(" px"));
                    });
                }
                let long = (self.export_mode == 1).then_some(self.export_long.max(64));
                let (w, h) = crate::output_size(self.orig_size, long);
                row(ui, "Result", |ui| ui.label(format!("{w} x {h} px")));
                let vector = self.settings.style.is_vector();
                ui.add_enabled(vector, egui::Checkbox::new(&mut self.export_svg, "Also save an SVG"))
                    .on_hover_text("Holds the drawing only: no texture, lighting, composition or second look")
                    .on_disabled_hover_text("This look is made of pixels, so it can't be an SVG");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add(theme::primary("Save")).on_hover_text("Into the outputs folder").clicked() {
                        self.quick_save();
                    }
                    if ui.button("Save as...").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("PNG", &["png"])
                            .add_filter("JPEG", &["jpg"])
                            .add_filter("SVG", &["svg"])
                            .set_directory(self.root.join("outputs"))
                            .set_file_name(self.default_out_name())
                            .save_file()
                        {
                            self.export(p);
                        }
                    }
                });
            });
        self.export_open = open;
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let ready = self.original.is_some();
        ui.horizontal(|ui| {
            if ui.button("Open photo...").on_hover_text("Ctrl+O, or drop a file onto the window").clicked() {
                self.pick_file();
            }
            let many = self.gallery.len() > 1;
            let mut step = 0;
            if ui.add_enabled(many, egui::Button::new("<")).on_hover_text("Previous photo in this folder").clicked() {
                step = -1;
            }
            let cur = self.current.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
            let mut pick = None;
            egui::ComboBox::from_id_salt("gallery")
                .width(190.0)
                .height(460.0)
                .truncate()
                .selected_text(cur.unwrap_or_else(|| "No photo".into()))
                .show_ui(ui, |ui| {
                    for p in &self.gallery {
                        let n = p.file_name().unwrap().to_string_lossy().to_string();
                        if ui.selectable_label(self.current.as_ref() == Some(p), n).clicked() {
                            pick = Some(p.clone());
                        }
                    }
                });
            if ui.add_enabled(many, egui::Button::new(">")).on_hover_text("Next photo in this folder").clicked() {
                step = 1;
            }
            if let Some(p) = pick {
                self.open(p);
            } else if step != 0 {
                self.step(step);
            }
            ui.separator();
            if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("Undo")).on_hover_text("Ctrl+Z").clicked() {
                self.travel(true);
            }
            if ui.add_enabled(!self.redo.is_empty(), egui::Button::new("Redo")).on_hover_text("Ctrl+Y").clicked() {
                self.travel(false);
            }
            if ui.add_enabled(ready, egui::Button::new("Surprise me")).on_hover_text("A random look with a random layout").clicked() {
                self.surprise();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(ready, theme::primary("Save")).on_hover_text("Ctrl+S: into the outputs folder").clicked() {
                    self.quick_save();
                }
                if ui.add_enabled(ready, egui::Button::new("Export...")).on_hover_text("Size, SVG, other folder").clicked() {
                    self.export_open = !self.export_open;
                }
                ui.add_enabled_ui(ready, |ui| {
                    ui.toggle_value(&mut self.compare, "Compare")
                        .on_hover_text("Drag the line between photo and artwork. Or hold Space to see the photo.");
                });
                ui.menu_button("Theme", |ui| {
                    for &t in Theme::ALL {
                        let r = ui.radio(self.theme == t, t.name());
                        let r = if t.hint().is_empty() { r } else { r.on_hover_text(t.hint()) };
                        if r.clicked() {
                            self.theme = t;
                            remember("theme.txt", t.name());
                            ui.close_menu();
                        }
                    }
                });
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if self.busy {
                theme::working(ui);
            }
            let color = if self.failed { theme::now().error } else { theme::now().muted };
            ui.add(egui::Label::new(egui::RichText::new(&self.status).color(color)).truncate());
            if let Some(p) = self.last_saved.clone() {
                if ui.link("Show in folder").clicked() {
                    show_in_folder(&p);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.original.is_some() && ui.available_width() > 200.0 {
                    if self.zoom != 1.0 && ui.button("Fit").on_hover_text("Or double-click the picture").clicked() {
                        (self.zoom, self.pan) = (1.0, egui::Vec2::ZERO);
                    }
                    let hint = if self.zoom == 1.0 { "Scroll to zoom".to_string() } else { format!("Zoom {:.1}x", self.zoom) };
                    ui.label(egui::RichText::new(hint).color(theme::now().muted));
                }
            });
        });
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let (area, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let photo_only = self.photo_key(ui.ctx());
        let Some(original) = self.original.clone() else {
            if self.current.is_none() || self.failed {
                let mid = area.center();
                let p = ui.painter();
                let c = egui::Align2::CENTER_CENTER;
                p.text(mid - egui::vec2(0.0, 44.0), c, "Drop a photo here", egui::FontId::proportional(24.0), theme::now().accent);
                p.text(mid - egui::vec2(0.0, 14.0), c, "PNG, JPG, WebP or BMP", egui::FontId::proportional(14.0), theme::now().muted);
                let r = egui::Rect::from_center_size(mid + egui::vec2(0.0, 26.0), egui::vec2(130.0, 32.0));
                if ui.put(r, theme::primary("Open photo...")).clicked() {
                    self.pick_file();
                }
            }
            return;
        };
        let art = self.preview.clone().unwrap_or_else(|| original.clone());

        // zoom around the pointer
        let ts = original.size_vec2();
        let room = area.shrink(16.0).size();
        let fit = (room.x / ts.x).min(room.y / ts.y).max(0.01);
        if let Some(m) = resp.hover_pos() {
            let k = ui.input(|i| (i.smooth_scroll_delta.y * 0.004).exp() * i.zoom_delta());
            let z = (self.zoom * k).clamp(1.0, 16.0);
            let from = m - area.center();
            self.pan = from - (from - self.pan) * (z / self.zoom);
            self.zoom = z;
        }
        if resp.double_clicked() {
            (self.zoom, self.pan) = (1.0, egui::Vec2::ZERO);
        }
        let size = ts * fit * self.zoom;
        let split_x = |pan: egui::Vec2, split: f32| area.center().x + pan.x - size.x * 0.5 + size.x * split;
        let near = |p: egui::Pos2, x: f32| (p.x - x).abs() < 14.0;
        let comparing = self.compare && !photo_only && self.preview.is_some();
        if resp.drag_started() {
            let at = ui.input(|i| i.pointer.press_origin());
            self.moving_split = comparing && at.is_some_and(|p| near(p, split_x(self.pan, self.split)));
        }
        if resp.dragged() {
            if self.moving_split {
                if let Some(p) = resp.interact_pointer_pos() {
                    self.split = ((p.x - split_x(self.pan, 0.0)) / size.x).clamp(0.0, 1.0);
                }
            } else {
                self.pan += resp.drag_delta();
            }
        }
        // the picture can't be pushed out of view
        let slack = ((size - room) * 0.5).max(egui::Vec2::ZERO);
        self.pan = self.pan.clamp(-slack, slack);

        let rect = egui::Rect::from_center_size(area.center() + self.pan, size);
        let p = ui.painter().with_clip_rect(area);
        if self.settings.background == Background::Transparent && !photo_only {
            checkerboard(&p, rect.intersect(area));
        } else {
            // the window may be see-through, the picture never is
            p.rect_filled(rect, 0.0, theme::now().solid);
        }
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        p.image(if photo_only { original.id() } else { art.id() }, rect, uv, egui::Color32::WHITE);
        if comparing {
            let x = rect.left() + size.x * self.split;
            let mut left = rect;
            left.max.x = x;
            let half = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(self.split, 1.0));
            p.image(original.id(), left, half, egui::Color32::WHITE);
            let y = rect.intersect(area).y_range();
            p.vline(x, y, egui::Stroke::new(4.0_f32, theme::now().on_accent));
            p.vline(x, y, egui::Stroke::new(2.0_f32, theme::now().accent));
            let knob = egui::pos2(x, y.center());
            p.circle(knob, 13.0, theme::now().accent, egui::Stroke::new(1.0_f32, theme::now().on_accent));
            for s in [-1.0f32, 1.0] {
                let tip = knob + egui::vec2(8.0 * s, 0.0);
                let tri = vec![tip, tip + egui::vec2(-5.0 * s, -4.0), tip + egui::vec2(-5.0 * s, 4.0)];
                p.add(egui::Shape::convex_polygon(tri, theme::now().on_accent, egui::Stroke::NONE));
            }
            if resp.hover_pos().is_some_and(|m| near(m, x)) || self.moving_split && resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
        }
    }

    /// Is Space held to peek at the photo?
    fn photo_key(&self, ctx: &egui::Context) -> bool {
        !ctx.wants_keyboard_input() && ctx.input(|i| i.key_down(egui::Key::Space))
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut as K, Modifiers as M};
        let hit = |m: M, k: Key| ctx.input_mut(|i| i.consume_shortcut(&K::new(m, k)));
        if hit(M::COMMAND, Key::O) {
            self.pick_file();
        }
        if hit(M::COMMAND, Key::S) {
            self.quick_save();
        }
        if !ctx.wants_keyboard_input() {
            // the longer shortcut first, or Ctrl+Z would take it
            if hit(M::COMMAND | M::SHIFT, Key::Z) || hit(M::COMMAND, Key::Y) {
                self.travel(false);
            } else if hit(M::COMMAND, Key::Z) {
                self.travel(true);
            }
        }
    }

    fn ui(&mut self, ctx: &egui::Context) -> Shade {
        let colors = theme::Colors::of(self.theme, ctx.system_theme() != Some(egui::Theme::Light));
        if colors != theme::now() {
            theme::paint_with(ctx, colors);
            ctx.request_repaint();
        }
        // drag & drop an image onto the window
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if let Some(p) = dropped.into_iter().next() {
            self.open(p);
        }
        self.shortcuts(ctx);
        self.poll(ctx);

        egui::TopBottomPanel::top("top").frame(theme::bar(theme::now().panel)).show(ctx, |ui| self.top_bar(ui));
        egui::TopBottomPanel::bottom("status").frame(theme::bar(theme::now().panel)).show(ctx, |ui| self.status_bar(ui));
        egui::SidePanel::left("controls")
            .resizable(true)
            .default_width(384.0)
            .width_range(330.0..=620.0)
            .frame(theme::bar(theme::now().panel))
            .show(ctx, |ui| {
                segment(ui, &mut self.tab, &[(Tab::Looks, "Looks"), (Tab::Adjust, "Adjust"), (Tab::Mix, "Mix")]);
                ui.add_space(4.0);
                match self.tab {
                    Tab::Looks => self.looks_tab(ui),
                    Tab::Adjust => self.adjust_tab(ui),
                    Tab::Mix => self.mix_tab(ui),
                }
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::now().canvas)).show(ctx, |ui| self.canvas(ui));
        if self.export_open {
            self.export_window(ctx);
        }
        self.track(ctx);
        let wanted = self.wanted.take();
        if wanted != self.asked {
            if let (Some(ask), false) = (&self.thumb_ask, wanted.is_empty()) {
                let _ = ask.send(wanted.clone());
            }
            self.asked = wanted;
        }
        self.theme.shade()
    }
}

/// Shows where the picture is see-through.
fn checkerboard(p: &egui::Painter, r: egui::Rect) {
    const S: f32 = 14.0;
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    p.rect_filled(r, 0.0, egui::Color32::from_gray(70));
    for y in 0..(r.height() / S).ceil().max(0.0) as i32 {
        for x in (y % 2..(r.width() / S).ceil().max(0.0) as i32).step_by(2) {
            let min = r.min + egui::vec2(x as f32 * S, y as f32 * S);
            p.rect_filled(egui::Rect::from_min_size(min, egui::vec2(S, S)), 0.0, egui::Color32::from_gray(95));
        }
    }
}

pub fn run(photo: Option<PathBuf>) -> Result<(), String> {
    let icon = image::load_from_memory(include_bytes!("../assets/icon.ico")).ok().map(|i| {
        let i = i.thumbnail(64, 64).to_rgba8();
        let (w, h) = i.dimensions();
        (i.into_raw(), w, h)
    });
    let last = photo.or_else(|| memory_file("last_photo.txt")
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(PathBuf::from)
        .filter(|p| p.is_file()));
    let opts = crate::window::Options { title: "Abstract Studio", size: [1500.0, 950.0], min_size: [980.0, 600.0], icon };
    crate::window::run(opts, |ctx| {
        let mut app = App::new(ctx, last);
        move |ctx: &egui::Context| app.ui(ctx)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Event, Key, Modifiers, PointerButton, Pos2};

    /// Runs the whole window without a screen and clicks in it like a user.
    struct Robot {
        ctx: egui::Context,
        app: App,
        time: f64,
        width: f32,
    }

    impl Robot {
        fn new() -> Robot {
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx, None);
            let photo = RgbaImage::from_fn(300, 200, |x, y| image::Rgba([x as u8, y as u8, 120, 255]));
            app.original = Some(to_texture(&ctx, "original", &photo));
            app.orig_size = (300, 200);
            let mut r = Robot { ctx, app, time: 0.0, width: 1400.0 };
            r.frame(vec![]);
            r.frame(vec![]);
            r
        }
        fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
            self.time += 0.02;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(self.width, 900.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            self.ctx.clone().run(input, |ctx| {
                app.ui(ctx);
            })
        }
        fn button(&mut self, p: Pos2, pressed: bool) {
            self.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }
        fn click(&mut self, p: Pos2) {
            self.time += 1.0; // not a double click
            self.frame(vec![Event::PointerMoved(p)]);
            self.button(p, true);
            self.button(p, false);
            self.frame(vec![]);
        }
        /// Centre of the painted text `s`.
        fn text(&mut self, s: &str) -> Pos2 {
            fn look(shape: &egui::Shape, s: &str) -> Option<Pos2> {
                match shape {
                    egui::Shape::Text(t) if t.galley.text() == s => Some(t.pos + t.galley.rect.center().to_vec2()),
                    egui::Shape::Vec(v) => v.iter().find_map(|x| look(x, s)),
                    _ => None,
                }
            }
            let out = self.frame(vec![]);
            out.shapes.iter().find_map(|c| look(&c.shape, s)).unwrap_or_else(|| panic!("'{s}' is not on screen"))
        }
        fn click_text(&mut self, s: &str) {
            let p = self.text(s);
            self.click(p);
        }
        /// Like click_text, but a painter gets the new textures.
        fn click_text_into(&mut self, s: &str, painter: &mut crate::soft::Painter) {
            let first = self.frame(vec![]);
            painter.set_textures(&first.textures_delta);
            let p = self.text(s);
            self.time += 1.0;
            for events in [vec![Event::PointerMoved(p)], self.press(p, true), self.press(p, false), vec![], vec![]] {
                let out = self.frame(events);
                painter.set_textures(&out.textures_delta);
            }
        }
        fn press(&self, pos: Pos2, pressed: bool) -> Vec<Event> {
            vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]
        }
        fn key(&mut self, key: Key) {
            let modifiers = Modifiers { ctrl: true, command: true, ..Default::default() };
            self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
            self.frame(vec![]);
        }
    }

    #[test]
    fn looks_undo_and_redo_by_clicking() {
        let mut r = Robot::new();
        r.click_text("Watercolour");
        assert_eq!(r.app.look, "watercolor");
        r.click_text("Oil painting");
        assert_eq!((r.app.look, r.app.settings.style), ("oil", Style::Strokes));
        r.click_text("Undo");
        assert_eq!((r.app.look, r.app.settings.style), ("watercolor", Style::Photo));
        r.key(Key::Z);
        assert_eq!(r.app.look, "lowpoly");
        r.key(Key::Y);
        r.click_text("Redo");
        assert_eq!(r.app.look, "oil");
    }

    #[test]
    fn sections_open_and_reset() {
        let mut r = Robot::new();
        r.click_text("Watercolour");
        r.click_text("Adjust");
        assert_eq!(r.app.tab, Tab::Adjust);
        r.click_text("1  Geometry"); // closes it, so the rest is on screen
        r.click_text("3  Texture");
        assert!(r.app.open_parts[2] && !r.app.open_parts[0]);
        r.app.settings.texture.paper = 0.9;
        r.click_text("Reset");
        assert_eq!(r.app.settings, looks::find("watercolor").unwrap().settings(&r.app.settings));
        assert!(r.app.open_parts[2], "reset must not fold the section");
    }

    #[test]
    fn second_look_can_be_added_and_removed() {
        let mut r = Robot::new();
        r.click_text("Mix");
        r.click_text("Gouache");
        assert_eq!(r.app.settings.mix.look, Some("gouache"));
        assert_eq!(r.app.look, "lowpoly", "the main look stays");
        r.click_text("Remove");
        assert_eq!(r.app.settings.mix.look, None);
    }

    #[test]
    fn compare_line_can_be_dragged_and_every_tab_draws() {
        let mut r = Robot::new();
        r.app.preview = r.app.original.clone();
        r.click_text("Compare");
        assert!(r.app.compare);
        // the line stands in the middle of the canvas, right of the side panel
        let y = 450.0;
        let x = (0..1400).step_by(4).map(|x| x as f32).find(|&x| {
            r.frame(vec![Event::PointerMoved(pos2(x, y))]).platform_output.cursor_icon == egui::CursorIcon::ResizeHorizontal && x > 420.0
        });
        let x = x.expect("no line found") + 8.0;
        r.frame(vec![Event::PointerMoved(pos2(x, y))]);
        r.button(pos2(x, y), true);
        r.frame(vec![Event::PointerMoved(pos2(x + 60.0, y))]);
        r.frame(vec![Event::PointerMoved(pos2(x + 150.0, y))]);
        r.button(pos2(x + 150.0, y), false);
        assert!(r.app.split > 0.55, "split {}", r.app.split);
        assert_eq!(r.app.pan, egui::Vec2::ZERO);
        r.app.open_parts = [true; 6];
        r.app.export_open = true;
        for l in LOOKS {
            r.app.apply_look(l);
            for tab in [Tab::Looks, Tab::Adjust, Tab::Mix] {
                r.app.tab = tab;
                r.frame(vec![]);
            }
        }
    }

    /// The window may be see-through, the picture never.
    #[test]
    fn every_theme_keeps_the_picture_solid() {
        use crate::soft::{Canvas, Painter, SOLID};
        let mut r = Robot::new();
        let (w, h) = (1400usize, 900usize);
        let mut painter = Painter::default();
        // the letters and the photo were handed out in the first frames
        r.ctx.set_fonts(egui::FontDefinitions::default());
        let photo = RgbaImage::from_fn(300, 200, |x, _| image::Rgba([200, 40, 90, if x < 150 { 255 } else { 0 }]));
        r.app.original = Some(to_texture(&r.ctx, "original", &photo));
        for &t in Theme::ALL {
            r.click_text_into("Theme", &mut painter);
            r.click_text_into(t.name(), &mut painter);
            assert_eq!(r.app.theme, t);
            let out = r.frame(vec![Event::PointerGone]);
            painter.set_textures(&out.textures_delta);
            let see_through = t.shade().backdrop != crate::backdrop::Backdrop::Solid;
            let mut px = vec![0x1234_5678u32; w * h];
            let empty = if see_through { 0 } else { SOLID };
            painter.paint(&r.ctx, out.shapes, 1.0, true, &mut Canvas { px: &mut px, w, h, empty });
            let alpha = |x: usize, y: usize| px[y * w + x] >> 24;
            for x in (440..1370).step_by(30) {
                assert_eq!(alpha(x, 450), 255, "{t:?}: the picture is see-through at {x}");
            }
            let thin = px.iter().filter(|&&p| p >> 24 < 255).count();
            assert_eq!(thin > w * h / 5, see_through, "{t:?}: {thin} see-through pixels");
        }
    }

    #[test]
    fn top_bar_fits_the_smallest_window() {
        let mut r = Robot::new();
        r.width = 980.0;
        r.frame(vec![]);
        let (left, right) = (r.text("Surprise me"), r.text("Theme"));
        assert!(right.x - left.x > 60.0, "{left:?} {right:?}");
    }

    #[test]
    fn saving_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("abstract-studio-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.png");
        assert_eq!(unused(p.clone()), p);
        std::fs::write(&p, "x").unwrap();
        assert_eq!(unused(p.clone()), dir.join("a_2.png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
