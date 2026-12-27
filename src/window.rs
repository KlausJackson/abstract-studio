//! The window: passes input to egui and puts the picture from soft.rs on screen. It sleeps until something
//! happens, so an idle app uses no CPU at all.

use crate::backdrop::{self, Backdrop};
use crate::soft::{Canvas, Painter, SOLID};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

/// At most 60 pictures a second.
const FRAME: Duration = Duration::from_millis(16);

/// "Draw again at this time", also sent by the worker threads.
struct Wake(Instant);

pub struct Options {
    pub title: &'static str,
    pub size: [f64; 2],
    pub min_size: [f64; 2],
    /// rgba, width, height
    pub icon: Option<(Vec<u8>, u32, u32)>,
}

/// What the user interface wants from the window, returned with every picture.
#[derive(Clone, Copy, PartialEq)]
pub struct Shade {
    pub backdrop: Backdrop,
    /// Title bar; None = like the system.
    pub dark: Option<bool>,
}

struct Open {
    window: Arc<Window>,
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    input: egui_winit::State,
    /// Size of the pixels in `surface`; 0 = nothing drawn yet.
    size: (u32, u32),
    /// What the window has now: the wish, and whether that came out dark.
    shade: Option<(Shade, bool)>,
}

struct Shell<U> {
    ctx: egui::Context,
    ui: U,
    opts: Options,
    open: Option<Open>,
    painter: Painter,
    next: Option<Instant>,
    last: Instant,
    error: Option<String>,
}

/// Opens the window and runs until it is closed.
pub fn run<U: FnMut(&egui::Context) -> Shade>(opts: Options, make: impl FnOnce(&egui::Context) -> U) -> Result<(), String> {
    let events = EventLoop::<Wake>::with_user_event().build().map_err(|e| e.to_string())?;
    let ctx = egui::Context::default();
    let proxy = std::sync::Mutex::new(events.create_proxy());
    ctx.set_request_repaint_callback(move |r| {
        if let Some(t) = Instant::now().checked_add(r.delay) {
            let _ = proxy.lock().unwrap().send_event(Wake(t));
        }
    });
    let ui = make(&ctx);
    let now = Instant::now();
    let mut shell = Shell { ctx, ui, opts, open: None, painter: Painter::default(), next: Some(now), last: now, error: None };
    events.run_app(&mut shell).map_err(|e| e.to_string())?;
    shell.error.map_or(Ok(()), Err)
}

impl Open {
    /// Give the window its backdrop and title bar. True if something changed.
    fn restyle(&mut self, want: Shade) -> bool {
        if self.shade.is_none_or(|(old, _)| old.dark != want.dark) {
            self.window.set_theme(want.dark.map(|d| if d { winit::window::Theme::Dark } else { winit::window::Theme::Light }));
        }
        let system = self.window.theme();
        if want.dark.is_none() {
            self.input.egui_input_mut().system_theme = system.map(|t| match t {
                winit::window::Theme::Dark => egui::Theme::Dark,
                winit::window::Theme::Light => egui::Theme::Light,
            });
        }
        let new = Some((want, want.dark.unwrap_or(system != Some(winit::window::Theme::Light))));
        let changed = self.shade != new;
        if changed {
            self.shade = new;
            backdrop::set(&self.window, want.backdrop, new.unwrap().1);
        }
        changed
    }
}

impl<U: FnMut(&egui::Context) -> Shade> Shell<U> {
    fn create(&mut self, el: &ActiveEventLoop) -> Result<Open, String> {
        let o = &mut self.opts;
        let icon = o.icon.take().and_then(|(px, w, h)| winit::window::Icon::from_rgba(px, w, h).ok());
        // the whole window should fit on the screen, with room for the task bar and the title
        let screen = el.primary_monitor().map(|m| m.size().to_logical::<f64>(m.scale_factor()));
        if let Some(s) = screen {
            o.size = [o.size[0].min(s.width - 40.0), o.size[1].min(s.height - 100.0)];
            o.min_size = [o.min_size[0].min(o.size[0]), o.min_size[1].min(o.size[1])];
        }
        let mut look = Window::default_attributes()
            .with_title(o.title)
            .with_inner_size(LogicalSize::new(o.size[0], o.size[1]))
            .with_min_inner_size(LogicalSize::new(o.min_size[0], o.min_size[1]))
            .with_window_icon(icon)
            .with_visible(false); // shown after the first picture, or it would flash white
        if let Some(s) = screen {
            let place = [(s.width - o.size[0]) / 2.0, (s.height - 90.0 - o.size[1]) / 2.0];
            look = look.with_position(LogicalPosition::new(place[0], place[1]));
        }
        let window = Arc::new(el.create_window(look).map_err(|e| e.to_string())?);
        let system = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface = softbuffer::Surface::new(&system, window.clone()).map_err(|e| e.to_string())?;
        let input = egui_winit::State::new(
            self.ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(4096),
        );
        Ok(Open { window, surface, input, size: (0, 0), shade: None })
    }

    /// One picture. `full`: also what did not change, because the system lost it.
    fn frame(&mut self, full: bool) {
        let Some(o) = &mut self.open else { return };
        self.next = None;
        self.last = Instant::now();
        let size = o.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return; // minimised: the next size change brings it back
        };
        let input = o.input.take_egui_input(&o.window);
        let mut want = Shade { backdrop: Backdrop::Solid, dark: None };
        let out = self.ctx.run(input, |ctx| want = (self.ui)(ctx));
        let restyled = o.restyle(want);
        o.input.handle_platform_output(&o.window, out.platform_output);
        if let Some(v) = out.viewport_output.get(&egui::ViewportId::ROOT) {
            self.next = Instant::now().checked_add(v.repaint_delay);
        }
        if restyled {
            self.next = Some(Instant::now()); // "like the system" is only known from now on
        }
        self.painter.set_textures(&out.textures_delta);
        let fresh = o.size != (size.width, size.height);
        if fresh && o.surface.resize(w, h).is_err() {
            return;
        }
        let first = o.size == (0, 0);
        if let Ok(mut buf) = o.surface.buffer_mut() {
            let full = full || fresh || restyled || buf.age() != 1;
            let empty = if want.backdrop == Backdrop::Solid { SOLID } else { 0 };
            let mut to = Canvas { px: &mut buf, w: size.width as usize, h: size.height as usize, empty };
            let changed = self.painter.paint(&self.ctx, out.shapes, out.pixels_per_point, full, &mut to);
            let changed: Vec<softbuffer::Rect> = changed
                .iter()
                .filter_map(|a| {
                    let (width, height) = (NonZeroU32::new((a.r - a.l) as u32)?, NonZeroU32::new((a.b - a.t) as u32)?);
                    Some(softbuffer::Rect { x: a.l as u32, y: a.t as u32, width, height })
                })
                .collect();
            if !changed.is_empty() && buf.present_with_damage(&changed).is_ok() {
                o.size = (size.width, size.height);
            }
        }
        self.painter.free_textures(&out.textures_delta);
        if first {
            o.window.set_visible(true);
            if let Some((s, dark)) = o.shade {
                backdrop::set(&o.window, s.backdrop, dark); // tools that restyle windows do so when they appear
            }
        }
    }

    /// Show the pixels again as they are.
    fn show_again(&mut self) {
        if let Some(o) = self.open.as_mut().filter(|o| o.size != (0, 0)) {
            if let Ok(buf) = o.surface.buffer_mut() {
                if buf.age() == 1 {
                    let _ = buf.present();
                    return;
                }
            }
        }
        self.wake(Instant::now());
    }

    fn wake(&mut self, t: Instant) {
        self.next = Some(self.next.map_or(t, |n| n.min(t)));
    }
}

impl<U: FnMut(&egui::Context) -> Shade> ApplicationHandler<Wake> for Shell<U> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.open.is_none() {
            match self.create(el) {
                Ok(o) => self.open = Some(o),
                Err(e) => {
                    self.error = Some(e);
                    el.exit();
                }
            }
            self.frame(true);
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, Wake(t): Wake) {
        self.wake(t);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(o) = &mut self.open else { return };
        let answer = o.input.on_window_event(&o.window, &event);
        match event {
            WindowEvent::CloseRequested => el.exit(),
            // the system asks for the contents again
            WindowEvent::RedrawRequested => self.frame(true),
            // at once, or the window shows gaps while it is being resized; and all of it, because the old
            // picture is lost when the window was minimised
            WindowEvent::Resized(_) => self.frame(true),
            // Windows keeps no picture of parts that were outside the screen, and doesn't ask for them
            WindowEvent::Moved(_) | WindowEvent::Focused(_) => {
                self.show_again();
                self.wake(Instant::now());
            }
            _ if answer.repaint => self.wake(Instant::now()),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.next.is_some_and(|t| t.max(self.last + FRAME) <= Instant::now()) {
            self.frame(false);
        }
        el.set_control_flow(match self.next {
            Some(t) => ControlFlow::WaitUntil(t.max(self.last + FRAME)),
            None => ControlFlow::Wait,
        });
    }
}
