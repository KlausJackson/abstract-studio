//! How the app looks: a black and white shell, so the only colour on screen is the artwork.

use egui::{self, vec2, Color32, CornerRadius, FontId, Margin, Response, Sense, Stroke, StrokeKind, Ui};

pub const INK: Color32 = Color32::from_rgb(18, 18, 18);
pub const PANEL: Color32 = Color32::from_rgb(27, 27, 27);
pub const RAISED: Color32 = Color32::from_rgb(44, 44, 44);
pub const LINE: Color32 = Color32::from_rgb(56, 56, 56);
pub const MUTED: Color32 = Color32::from_rgb(158, 158, 158);
pub const TEXT: Color32 = Color32::from_rgb(222, 222, 222);
pub const PAPER: Color32 = Color32::from_rgb(236, 236, 236);
pub const ERROR: Color32 = Color32::from_rgb(255, 128, 118);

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
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0_f32, LINE);
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(6);
        v.extreme_bg_color = INK;
        v.faint_bg_color = RAISED;
        v.slider_trailing_fill = true;
        v.selection.bg_fill = Color32::from_rgb(170, 170, 170);
        v.selection.stroke = Stroke::new(1.0_f32, INK);
        v.hyperlink_color = PAPER;
        let r = CornerRadius::same(5);
        let w = &mut v.widgets;
        w.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        for (st, fill, edge, text) in [
            (&mut w.inactive, RAISED, Color32::TRANSPARENT, TEXT),
            (&mut w.hovered, Color32::from_rgb(62, 62, 62), Color32::from_rgb(110, 110, 110), PAPER),
            (&mut w.active, Color32::from_rgb(82, 82, 82), PAPER, Color32::WHITE),
            (&mut w.open, Color32::from_rgb(56, 56, 56), LINE, PAPER),
        ] {
            st.bg_fill = fill;
            st.weak_bg_fill = fill;
            st.bg_stroke = Stroke::new(1.0_f32, edge);
            st.fg_stroke = Stroke::new(1.0_f32, text);
            st.corner_radius = r;
            st.expansion = 0.0;
        }
        // checkbox and slider knob must stand out from the panel
        w.inactive.bg_fill = Color32::from_rgb(74, 74, 74);
    });
}

pub fn bar(fill: Color32) -> egui::Frame {
    egui::Frame::new().fill(fill).inner_margin(Margin::symmetric(12, 8))
}

pub fn caption(ui: &mut Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(15.0).color(PAPER));
}

/// Small "working" sign. It moves in steps, 8 a second, instead of redrawing all the time.
pub fn working(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    let step = (ui.input(|i| i.time) * 8.0) as usize % 8;
    for k in 0..8 {
        let dir = egui::Vec2::angled(k as f32 * std::f32::consts::TAU / 8.0);
        let light = 60 + 22 * ((k + 7 - step) % 8) as u8;
        ui.painter().circle_filled(rect.center() + dir * 5.5, 1.6, Color32::from_gray(light));
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(125));
}

/// The one main action: black on white, like the app icon.
pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(INK)).fill(PAPER).min_size(vec2(72.0, 28.0))
}

/// Label on the left, control on the right.
pub fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let h = ui.spacing().interact_size.y;
        let (rect, _) = ui.allocate_exact_size(vec2(LABEL_W, h), Sense::hover());
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, font, TEXT);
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
    ui.painter().rect_filled(rect, 7.0, INK);
    let w = rect.width() / all.len() as f32;
    for (i, (v, name)) in all.iter().enumerate() {
        let r = egui::Rect::from_min_size(rect.min + vec2(w * i as f32, 0.0), vec2(w, rect.height())).shrink(3.0);
        let resp = ui.interact(r, ui.id().with(("tab", i)), Sense::click());
        let on = *cur == *v;
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, *name));
        if on {
            ui.painter().rect_filled(r, 5.0, PAPER);
        } else if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(r, 5.0, RAISED);
        }
        let c = if on { INK } else { TEXT };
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
            let s = t.size_vec2();
            let (want, have) = (w / pic_h, s.x / s.y);
            let keep = if have > want { vec2(want / have, 1.0) } else { vec2(1.0, have / want) };
            // tall photos: show the upper part, where faces are
            let y = (1.0 - keep.y) * 0.3;
            let uv = egui::Rect::from_min_size(egui::pos2((1.0 - keep.x) * 0.5, y), keep);
            p.add(egui::epaint::RectShape::filled(pic, 5.0, Color32::WHITE).with_texture(t.id(), uv));
        }
        None => {
            p.rect_filled(pic, 5.0, RAISED);
        }
    }
    if on {
        p.rect_stroke(pic, 5.0, Stroke::new(3.0_f32, PAPER), StrokeKind::Inside);
        p.rect_stroke(pic.shrink(3.0), 3.0, Stroke::new(1.0_f32, INK), StrokeKind::Inside);
    } else if resp.hovered() || resp.has_focus() {
        p.rect_stroke(pic, 5.0, Stroke::new(1.5_f32, MUTED), StrokeKind::Inside);
    }
    let color = if on { Color32::WHITE } else { TEXT };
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
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, LINE));
    let c = if resp.hovered() || resp.has_focus() { Color32::WHITE } else { PAPER };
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
