//! How the app looks: a shell without colour, so the only colour on screen is the artwork.

use crate::backdrop::Backdrop;
use crate::window::Shade;
use egui::{self, vec2, Color32, CornerRadius, FontId, Margin, Response, Sense, Stroke, StrokeKind, Ui};

/// What the user can choose.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Theme {
    System,
    Dark,
    Light,
    Transparent,
    Mica,
}

impl Theme {
    pub const ALL: &'static [Theme] = &[Theme::System, Theme::Dark, Theme::Light, Theme::Transparent, Theme::Mica];

    pub fn name(self) -> &'static str {
        match self {
            Theme::System => "System",
            Theme::Dark => "Dark",
            Theme::Light => "Light",
            Theme::Transparent => "Transparent",
            Theme::Mica => "Mica",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Theme::System => "Dark or light, like Windows",
            Theme::Dark | Theme::Light => "",
            Theme::Transparent => "Blurred glass; the picture stays solid",
            Theme::Mica => "A soft tint of the wallpaper; the picture stays solid",
        }
    }
    pub fn shade(self) -> Shade {
        let backdrop = match self {
            Theme::Transparent if cfg!(windows) => Backdrop::Glass,
            Theme::Mica if cfg!(windows) => Backdrop::Mica,
            _ => Backdrop::Solid,
        };
        let dark = match self {
            Theme::Dark => Some(true),
            Theme::Light => Some(false),
            _ => None,
        };
        Shade { backdrop, dark }
    }
}

/// The colours of the running theme.
#[derive(Clone, Copy, PartialEq)]
pub struct Colors {
    pub dark: bool,
    /// Around the picture.
    pub canvas: Color32,
    pub panel: Color32,
    /// Menus and floating windows, and what lies under pictures: never see-through.
    pub solid: Color32,
    /// Behind tabs, text fields and scroll bars.
    pub trough: Color32,
    /// Buttons: at rest, under the pointer, open, pressed.
    pub raised: Color32,
    pub hover: Color32,
    pub open: Color32,
    pub press: Color32,
    /// Checkbox and slider knob.
    pub knob: Color32,
    pub line: Color32,
    pub edge: Color32,
    pub muted: Color32,
    pub text: Color32,
    pub strong: Color32,
    /// The main button and what is selected, and the text on it.
    pub accent: Color32,
    pub on_accent: Color32,
    pub error: Color32,
}

const fn gray(v: u8) -> Color32 {
    Color32::from_rgb(v, v, v)
}

/// Grey `v` that covers `a` of 255.
const fn veil(v: u8, a: u8) -> Color32 {
    let p = (v as u32 * a as u32 / 255) as u8;
    Color32::from_rgba_premultiplied(p, p, p, a)
}

const DARK: Colors = Colors {
    dark: true,
    canvas: gray(18),
    panel: gray(27),
    solid: gray(27),
    trough: gray(18),
    raised: gray(44),
    hover: gray(62),
    open: gray(56),
    press: gray(82),
    knob: gray(74),
    line: gray(56),
    edge: gray(110),
    muted: gray(158),
    text: gray(222),
    strong: gray(255),
    accent: gray(236),
    on_accent: gray(18),
    error: Color32::from_rgb(255, 128, 118),
};

const LIGHT: Colors = Colors {
    dark: false,
    canvas: gray(228),
    panel: gray(246),
    solid: gray(250),
    trough: gray(226),
    raised: gray(230),
    hover: gray(216),
    open: gray(212),
    press: gray(198),
    knob: gray(188),
    line: gray(210),
    edge: gray(150),
    muted: gray(96),
    text: gray(34),
    strong: gray(0),
    accent: gray(26),
    on_accent: gray(250),
    error: Color32::from_rgb(186, 36, 26),
};

impl Colors {
    pub fn of(theme: Theme, system_dark: bool) -> Colors {
        let Shade { backdrop, dark } = theme.shade();
        let c = if dark.unwrap_or(system_dark) { DARK } else { LIGHT };
        if backdrop == Backdrop::Solid {
            return c;
        }
        let glass = backdrop == Backdrop::Glass;
        if c.dark {
            Colors {
                // any window can be behind glass, so it needs some shade to keep the text readable
                canvas: if glass { veil(0, 40) } else { veil(58, 76) },
                panel: if glass { veil(12, 130) } else { Color32::TRANSPARENT },
                trough: veil(0, 90),
                raised: veil(255, 24),
                hover: veil(255, 44),
                open: veil(255, 36),
                press: veil(255, 66),
                knob: veil(255, 72),
                line: veil(255, 34),
                muted: gray(188),
                text: gray(236),
                accent: gray(244),
                ..c
            }
        } else {
            Colors {
                canvas: if glass { veil(255, 60) } else { veil(255, 128) },
                panel: if glass { veil(255, 150) } else { Color32::TRANSPARENT },
                trough: veil(0, 24),
                raised: veil(0, 18),
                hover: veil(0, 34),
                open: veil(0, 40),
                press: veil(0, 56),
                knob: veil(0, 72),
                line: veil(0, 40),
                muted: gray(74),
                text: gray(22),
                ..c
            }
        }
    }
}

thread_local!(static NOW: std::cell::Cell<Colors> = const { std::cell::Cell::new(DARK) });

pub fn now() -> Colors {
    NOW.get()
}

const LABEL_W: f32 = 122.0;

pub fn apply(ctx: &egui::Context) {
    // the system font where there is one; egui's own fonts stay as fallback for symbols
    if let Ok(bytes) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") {
        let mut f = egui::FontDefinitions::default();
        f.font_data.insert("system".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        f.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "system".into());
        ctx.set_fonts(f);
    }
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut(|s| {
        use egui::TextStyle::*;
        for (style, size) in [(Small, 12.0), (Body, 14.0), (Button, 14.0), (Heading, 18.0)] {
            s.text_styles.insert(style, FontId::proportional(size));
        }
        s.spacing.item_spacing = vec2(8.0, 7.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 26.0;
        s.spacing.slider_rail_height = 4.0;
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 8.0;
        s.interaction.tooltip_delay = 0.3;
    });
    paint_with(ctx, DARK);
}

/// Use these colours from now on.
pub fn paint_with(ctx: &egui::Context, c: Colors) {
    NOW.set(c);
    ctx.style_mut(|s| {
        let v = &mut s.visuals;
        *v = if c.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = c.panel;
        v.window_fill = c.solid;
        v.window_stroke = Stroke::new(1.0_f32, c.line);
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(6);
        v.extreme_bg_color = c.trough;
        v.faint_bg_color = c.raised;
        v.slider_trailing_fill = true;
        v.selection.bg_fill = if c.dark { gray(170) } else { gray(84) };
        v.selection.stroke = Stroke::new(1.0_f32, c.on_accent);
        v.hyperlink_color = c.accent;
        let r = CornerRadius::same(5);
        let w = &mut v.widgets;
        w.noninteractive.bg_stroke = Stroke::new(1.0_f32, c.line);
        w.noninteractive.fg_stroke = Stroke::new(1.0_f32, c.text);
        for (st, fill, edge, text) in [
            (&mut w.inactive, c.raised, Color32::TRANSPARENT, c.text),
            (&mut w.hovered, c.hover, c.edge, c.accent),
            (&mut w.active, c.press, c.accent, c.strong),
            (&mut w.open, c.open, c.line, c.accent),
        ] {
            st.bg_fill = fill;
            st.weak_bg_fill = fill;
            st.bg_stroke = Stroke::new(1.0_f32, edge);
            st.fg_stroke = Stroke::new(1.0_f32, text);
            st.corner_radius = r;
            st.expansion = 0.0;
        }
        // checkbox and slider knob must stand out from the panel
        w.inactive.bg_fill = c.knob;
    });
}

pub fn bar(fill: Color32) -> egui::Frame {
    egui::Frame::new().fill(fill).inner_margin(Margin::symmetric(12, 8))
}

pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(15.0).color(now().accent));
}

/// Small "working" sign. It moves in steps, 8 a second, instead of redrawing all the time.
pub fn working(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    let step = (ui.input(|i| i.time) * 8.0) as usize % 8;
    for k in 0..8 {
        let dir = egui::Vec2::angled(k as f32 * std::f32::consts::TAU / 8.0);
        let light = 0.2 + 0.11 * ((k + 7 - step) % 8) as f32;
        ui.painter().circle_filled(rect.center() + dir * 5.5, 1.6, now().text.gamma_multiply(light));
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(125));
}

/// The one main action: black on white, like the app icon.
pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(now().on_accent)).fill(now().accent).min_size(vec2(72.0, 28.0))
}

/// Label on the left, control on the right.
pub fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let h = ui.spacing().interact_size.y;
        let (rect, _) = ui.allocate_exact_size(vec2(LABEL_W, h), Sense::hover());
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, font, now().text);
        add(ui)
    })
    .inner
}

fn slider(ui: &mut Ui, label: &str, s: egui::Slider<'_>, spare: f32) -> Response {
    ui.spacing_mut().slider_width = (ui.available_width() - 62.0 - spare).max(50.0);
    let r = ui.add(s);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, label));
    r
}

pub fn field(ui: &mut Ui, label: &str, s: egui::Slider<'_>) -> Response {
    row(ui, label, |ui| slider(ui, label, s, 0.0))
}

pub fn field_color(ui: &mut Ui, label: &str, s: egui::Slider<'_>, color: &mut [u8; 3]) -> Response {
    row(ui, label, |ui| {
        let r = slider(ui, label, s, 50.0);
        ui.color_edit_button_srgb(color);
        r
    })
}

pub fn combo<T: Copy + PartialEq>(ui: &mut Ui, label: &str, v: &mut T, all: &[T], name: fn(T) -> &'static str) {
    row(ui, label, |ui| {
        let width = ui.available_width() - 2.0;
        egui::ComboBox::from_id_salt(label).width(width).height(460.0).selected_text(name(*v)).show_ui(ui, |ui| {
            for &o in all {
                ui.selectable_value(v, o, name(o));
            }
        });
    });
}

/// A row of equal tabs. Returns the one clicked.
pub fn segment<T: Copy + PartialEq>(ui: &mut Ui, cur: &mut T, all: &[(T, &str)]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    ui.painter().rect_filled(rect, 7.0, now().trough);
    let w = rect.width() / all.len() as f32;
    for (i, (v, name)) in all.iter().enumerate() {
        let r = egui::Rect::from_min_size(rect.min + vec2(w * i as f32, 0.0), vec2(w, rect.height())).shrink(3.0);
        let resp = ui.interact(r, ui.id().with(("tab", i)), Sense::click());
        let on = *cur == *v;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, *name));
        if on {
            ui.painter().rect_filled(r, 5.0, now().accent);
        } else if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(r, 5.0, now().raised);
        }
        let c = if on { now().on_accent } else { now().text };
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, name, FontId::proportional(14.0), c);
        if resp.clicked() {
            *cur = *v;
        }
    }
}

/// Picture with a name under it. The picture is cropped to fill the card.
pub fn card(ui: &mut Ui, w: f32, tex: Option<&egui::TextureHandle>, name: &str, on: bool) -> Response {
    let pic_h = (w * 0.74).round();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, pic_h + 22.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, name));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let pic = egui::Rect::from_min_size(rect.min, vec2(w, pic_h));
    let p = ui.painter();
    match tex {
        Some(t) => {
            p.rect_filled(pic, 5.0, now().solid);
            let s = t.size_vec2();
            let (want, have) = (w / pic_h, s.x / s.y);
            let keep = if have > want { vec2(want / have, 1.0) } else { vec2(1.0, have / want) };
            // tall photos: show the upper part, where faces are
            let y = (1.0 - keep.y) * 0.3;
            let uv = egui::Rect::from_min_size(egui::pos2((1.0 - keep.x) * 0.5, y), keep);
            p.add(egui::epaint::RectShape::filled(pic, 5.0, Color32::WHITE).with_texture(t.id(), uv));
        }
        None => {
            p.rect_filled(pic, 5.0, now().raised);
        }
    }
    if on {
        p.rect_stroke(pic, 5.0, Stroke::new(3.0_f32, now().accent), StrokeKind::Inside);
        p.rect_stroke(pic.shrink(3.0), 3.0, Stroke::new(1.0_f32, now().on_accent), StrokeKind::Inside);
    } else if resp.hovered() || resp.has_focus() {
        p.rect_stroke(pic, 5.0, Stroke::new(1.5_f32, now().muted), StrokeKind::Inside);
    }
    let color = if on { now().strong } else { now().text };
    let galley = p.layout_no_wrap(name.to_string(), FontId::proportional(12.5), color);
    let pos = egui::pos2(rect.left() + 1.0, pic.bottom() + 3.0);
    p.with_clip_rect(rect).galley(pos, galley, color);
    resp
}

/// Clickable section title with a triangle.
pub fn section(ui: &mut Ui, name: &str, open: &mut bool, changed: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let is_open = *open;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, is_open, name));
    let mut reset = false;
    if changed {
        let r = egui::Rect::from_min_max(egui::pos2(rect.right() - 58.0, rect.top() + 4.0), rect.max - vec2(2.0, 4.0));
        reset = ui.put(r, egui::Button::new("Reset").small()).on_hover_text("Back to the look's own settings").clicked();
    }
    if resp.clicked() && !reset {
        *open = !*open;
    }
    let p = ui.painter();
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, now().line));
    let c = if resp.hovered() || resp.has_focus() { now().strong } else { now().accent };
    let m = rect.left_center() + vec2(7.0, 0.0);
    let tri = if *open {
        [m + vec2(-4.5, -2.5), m + vec2(4.5, -2.5), m + vec2(0.0, 3.5)]
    } else {
        [m + vec2(-2.5, -4.5), m + vec2(3.5, 0.0), m + vec2(-2.5, 4.5)]
    };
    p.add(egui::Shape::convex_polygon(tri.to_vec(), c, Stroke::NONE));
    p.text(rect.left_center() + vec2(22.0, 0.0), egui::Align2::LEFT_CENTER, name, FontId::proportional(15.0), c);
    reset
}
