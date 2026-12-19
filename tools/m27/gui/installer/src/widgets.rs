//! The installer's own controls. Each one is drawn here from the theme, so they share one look, one focus
//! ring and one way of telling the debug port where they are.

use crate::theme::{self, *};
use egui::{pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, Id, Key, Layout, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2};
pub use egui_phosphor::regular as icon;
use serde::Serialize;

// ---- what is on the screen, for the debug port and tests -----------------------------------------------------
#[derive(Clone, Debug, Serialize)]
pub struct WidgetInfo {
    pub kind: &'static str,
    pub label: String,
    /// in pixels of the screen
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub enabled: bool,
    pub focused: bool,
}

#[derive(Clone, Default)]
pub struct Registry(pub Vec<WidgetInfo>);

fn registry_id() -> Id {
    Id::new("anathema-widget-registry")
}

pub fn registry_take(ctx: &egui::Context) -> Vec<WidgetInfo> {
    ctx.data_mut(|d| std::mem::take(&mut d.get_temp_mut_or_default::<Registry>(registry_id()).0))
}

fn register(ui: &Ui, kind: &'static str, label: &str, rect: Rect, enabled: bool, focused: bool) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let ppp = ui.ctx().pixels_per_point();
    let info = WidgetInfo { kind, label: label.to_string(), x: rect.min.x * ppp, y: rect.min.y * ppp, w: rect.width() * ppp, h: rect.height() * ppp, enabled, focused };
    ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Registry>(registry_id()).0.push(info));
}

/// True while the keyboard is what the user steers with: only then is the focus ring drawn.
pub fn keyboard_mode(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(Id::new("anathema-kbd")).unwrap_or(false))
}

pub fn track_keyboard_mode(ctx: &egui::Context) {
    let (keys, pointer) = ctx.input(|i| {
        let keys = i.events.iter().any(|e| matches!(e, egui::Event::Key { key: Key::Tab | Key::ArrowDown | Key::ArrowUp | Key::ArrowLeft | Key::ArrowRight, pressed: true, .. }));
        (keys, i.pointer.any_pressed())
    });
    if keys {
        ctx.data_mut(|d| d.insert_temp(Id::new("anathema-kbd"), true));
    } else if pointer {
        ctx.data_mut(|d| d.insert_temp(Id::new("anathema-kbd"), false));
    }
}

fn focus_ring(ui: &Ui, rect: Rect, radius: u8, r: &Response) {
    if r.has_focus() && keyboard_mode(ui.ctx()) {
        ui.painter().rect_stroke(rect.expand(3.0), CornerRadius::same(radius.saturating_add(3)), Stroke::new(2.0_f32, FOCUS), StrokeKind::Inside);
    }
}

// ---- text ------------------------------------------------------------------------------------------------
pub fn text(ui: &mut Ui, t: Type, color: Color32, s: impl Into<String>) -> Response {
    ui.add(egui::Label::new(RichText::new(s).font(font(t)).color(color).line_height(Some(leading(t)))).wrap())
}

pub fn text_nowrap(ui: &mut Ui, t: Type, color: Color32, s: impl Into<String>) -> Response {
    ui.add(egui::Label::new(RichText::new(s).font(font(t)).color(color)).truncate())
}

/// A small upper-case label over a group of things.
pub fn caption(ui: &mut Ui, s: &str) {
    ui.add(egui::Label::new(RichText::new(s.to_uppercase()).font(font(Type::Caption)).color(TEXT_3).extra_letter_spacing(0.8)));
}

pub fn glyph(ui: &Ui, center: egui::Pos2, g: &str, size: f32, color: Color32) {
    ui.painter().text(center, Align2::CENTER_CENTER, g, icon_font(size), color);
}

pub fn glyph_fill(ui: &Ui, center: egui::Pos2, g: &str, size: f32, color: Color32) {
    ui.painter().text(center, Align2::CENTER_CENTER, g, icon_fill_font(size), color);
}

/// An icon that takes part in the layout.
pub fn icon_inline(ui: &mut Ui, g: &str, size: f32, color: Color32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    glyph(ui, rect.center(), g, size, color);
    rect
}

// ---- buttons ---------------------------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    /// the one thing to do next: at most one on a screen
    Primary,
    Secondary,
    /// erases or stops something
    Danger,
    /// text only: a way out or back
    Ghost,
}

pub fn button(ui: &mut Ui, kind: Btn, label: &str, enabled: bool) -> Response {
    button_icon(ui, kind, label, None, enabled)
}

pub fn button_icon(ui: &mut Ui, kind: Btn, label: &str, lead: Option<&str>, enabled: bool) -> Response {
    let f = font(Type::BodyStrong);
    let galley = ui.painter().layout_no_wrap(label.to_string(), f, TEXT);
    let pad = if kind == Btn::Ghost { 12.0 } else { 20.0 };
    let icon_w = if lead.is_some() { 24.0 } else { 0.0 };
    let w = (galley.size().x + icon_w + pad * 2.0).max(if kind == Btn::Ghost { 0.0 } else { 104.0 });
    let (rect, r) = ui.allocate_exact_size(vec2(w, CTRL_H), if enabled { Sense::click() } else { Sense::hover() });
    register(ui, "button", label, rect, enabled, r.has_focus());
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_with_time(r.id.with("hover"), enabled && (r.hovered() || r.has_focus()), 0.12);
        let down = enabled && r.is_pointer_button_down_on();
        let (fill, fg, stroke) = match kind {
            Btn::Primary => (if down { Color32::from_gray(0xc8) } else { mix(Color32::from_gray(0xf3), Color32::WHITE, t) }, Color32::from_rgb(0x0b, 0x0b, 0x0d), Stroke::NONE),
            Btn::Danger => (if down { ACCENT_LO } else { mix(ACCENT, ACCENT_HI, t) }, Color32::WHITE, Stroke::NONE),
            Btn::Secondary => (if down { SURFACE_TOP } else { mix(SURFACE_HI, SURFACE_TOP, t) }, TEXT, Stroke::new(1.0_f32, mix(BORDER, BORDER_HI, t))),
            Btn::Ghost => (if down { SURFACE_HI } else { tint(SURFACE_HI, t) }, mix(TEXT_2, TEXT, t), Stroke::NONE),
        };
        let (fill, fg) = if enabled { (fill, fg) } else { (if kind == Btn::Ghost { Color32::TRANSPARENT } else { SURFACE_HI }, TEXT_3) };
        ui.painter().rect(rect, CornerRadius::same(R_CTRL), fill, if enabled { stroke } else { Stroke::NONE }, StrokeKind::Inside);
        let content_w = galley.size().x + icon_w;
        let mut x = rect.center().x - content_w / 2.0;
        if let Some(g) = lead {
            glyph(ui, pos2(x + 9.0, rect.center().y), g, 18.0, fg);
            x += icon_w;
        }
        ui.painter().galley_with_override_text_color(pos2(x, rect.center().y - galley.size().y / 2.0), galley, fg);
        focus_ring(ui, rect, R_CTRL, &r);
    }
    if enabled {
        r.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        r
    }
}

/// A round button that is only an icon (reveal the password, scan again).
pub fn icon_button(ui: &mut Ui, g: &str, label: &str, enabled: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(36.0), if enabled { Sense::click() } else { Sense::hover() });
    register(ui, "button", label, rect, enabled, r.has_focus());
    let t = ui.ctx().animate_bool_with_time(r.id.with("hover"), enabled && (r.hovered() || r.has_focus()), 0.12);
    ui.painter().rect_filled(rect, CornerRadius::same(R_CTRL), tint(SURFACE_TOP, t));
    glyph(ui, rect.center(), g, 19.0, if enabled { mix(TEXT_2, TEXT, t) } else { TEXT_3 });
    focus_ring(ui, rect, R_CTRL, &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// A text link inside running text.
pub fn link(ui: &mut Ui, label: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), font(Type::SmallStrong), TEXT);
    let (rect, r) = ui.allocate_exact_size(galley.size() + vec2(0.0, 4.0), Sense::click());
    register(ui, "link", label, rect, true, r.has_focus());
    let c = if r.hovered() || r.has_focus() { TEXT } else { TEXT_2 };
    ui.painter().galley_with_override_text_color(rect.min + vec2(0.0, 2.0), galley, c);
    ui.painter().line_segment([rect.left_bottom() + vec2(0.0, -1.0), rect.right_bottom() + vec2(0.0, -1.0)], Stroke::new(1.0_f32, tint(c, 0.45)));
    focus_ring(ui, rect, 3, &r);
    r.on_hover_cursor(CursorIcon::PointingHand)
}

// ---- fields ----------------------------------------------------------------------------------------------
pub struct Field<'a> {
    pub label: &'a str,
    pub hint: &'a str,
    pub password: bool,
    /// a password field, whether or not its text is shown right now: the debug port never sees inside it
    pub secret: bool,
    /// shown under the field in the warning colour; the field's border turns too
    pub error: Option<&'a str>,
    /// shown under the field when there is no error
    pub help: Option<&'a str>,
    pub width: f32,
    pub mono: bool,
}

impl<'a> Field<'a> {
    pub fn new(label: &'a str) -> Self {
        Field { label, hint: "", password: false, secret: false, error: None, help: None, width: 360.0, mono: false }
    }
    pub fn hint(mut self, h: &'a str) -> Self {
        self.hint = h;
        self
    }
    /// A password field; `masked` says whether its text is dots at the moment.
    pub fn password(mut self, masked: bool) -> Self {
        self.password = masked;
        self.secret = true;
        self
    }
    pub fn error(mut self, e: Option<&'a str>) -> Self {
        self.error = e;
        self
    }
    pub fn help(mut self, h: &'a str) -> Self {
        self.help = Some(h);
        self
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }

    pub fn show(self, ui: &mut Ui, value: &mut String) -> Response {
        let width = self.width.min(ui.available_width());
        ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            if !self.label.is_empty() {
                text_nowrap(ui, Type::SmallStrong, TEXT_2, self.label);
            }
            let (rect, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
            let bg = ui.painter().add(Shape::Noop);
            let inner = rect.shrink2(vec2(12.0, 0.0));
            let edit = egui::TextEdit::singleline(value)
                .id(Id::new(("field", self.label)))
                .frame(egui::Frame::NONE)
                .password(self.password)
                .hint_text(RichText::new(self.hint).color(TEXT_3).font(font(Type::Body)))
                .font(if self.mono { font(Type::Mono) } else { font(Type::Body) })
                .text_color(TEXT)
                .margin(egui::Margin::ZERO)
                .vertical_align(Align::Center)
                .desired_width(inner.width());
            let r = ui.put(inner, edit);
            let t = ui.ctx().animate_bool_with_time(r.id.with("focus"), r.has_focus(), 0.12);
            let border = match self.error {
                Some(_) => WARN,
                None => mix(if r.hovered() { BORDER_HI } else { BORDER }, TEXT, t),
            };
            ui.painter().set(bg, egui::epaint::RectShape::new(rect, CornerRadius::same(R_CTRL), mix(SURFACE, SURFACE_HI, t * 0.6), Stroke::new(1.0 + t * 0.5, border), StrokeKind::Inside));
            register(ui, if self.secret { "password" } else { "field" }, self.label, rect, true, r.has_focus());
            match (self.error, self.help) {
                (Some(e), _) => {
                    text(ui, Type::Small, WARN, e);
                }
                (None, Some(h)) => {
                    text(ui, Type::Small, TEXT_3, h);
                }
                _ => {}
            }
            r
        })
        .inner
    }
}

// ---- containers ------------------------------------------------------------------------------------------
/// A card. Returns the response of the whole card when `clickable`.
pub fn card<R>(ui: &mut Ui, id: impl std::hash::Hash, label: &str, selected: bool, enabled: bool, clickable: bool, add: impl FnOnce(&mut Ui) -> R) -> (Response, R) {
    let id = Id::new(id);
    let width = ui.available_width();
    let bg = ui.painter().add(Shape::Noop);
    let inner = ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(16, 14)).show(ui, |ui| {
            ui.set_width(width - 32.0);
            if !enabled {
                ui.multiply_opacity(0.55);
            }
            add(ui)
        })
        .inner
    });
    let rect = inner.response.rect;
    let r = ui.interact(rect, id, if clickable && enabled { Sense::click() } else { Sense::hover() });
    if clickable {
        register(ui, "choice", label, rect, enabled, r.has_focus());
    }
    let t = ui.ctx().animate_bool_with_time(id.with("hover"), clickable && enabled && (r.hovered() || r.has_focus()), 0.12);
    let s = ui.ctx().animate_bool_with_time(id.with("selected"), selected, 0.14);
    let fill = mix(mix(SURFACE, SURFACE_HI, t), SURFACE_HI, s);
    let stroke = Stroke::new(1.0 + s * 0.5, mix(mix(BORDER, BORDER_HI, t), TEXT, s));
    ui.painter().set(bg, egui::epaint::RectShape::new(rect, CornerRadius::same(R_CARD), fill, stroke, StrokeKind::Inside));
    focus_ring(ui, rect, R_CARD, &r);
    let r = if clickable && enabled { r.on_hover_cursor(CursorIcon::PointingHand) } else { r };
    (r, inner.inner)
}

/// The dot that says which of several cards is chosen.
pub fn radio_dot(ui: &mut Ui, selected: bool, enabled: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
    let c = rect.center();
    if selected {
        ui.painter().circle_filled(c, 10.0, TEXT);
        ui.painter().circle_filled(c, 4.0, BG);
    } else {
        ui.painter().circle_stroke(c, 9.0, Stroke::new(1.5_f32, if enabled { BORDER_HI } else { BORDER }));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Ok,
    Warn,
    Bad,
}

impl Tone {
    pub fn color(self) -> Color32 {
        match self {
            Tone::Info => INFO,
            Tone::Ok => OK,
            Tone::Warn => WARN,
            Tone::Bad => ACCENT_HI,
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Tone::Info => icon::INFO,
            Tone::Ok => icon::CHECK_CIRCLE,
            Tone::Warn => icon::WARNING,
            Tone::Bad => icon::WARNING_OCTAGON,
        }
    }
}

/// A notice: an icon, a heading and a sentence or two. Never colour alone: the icon and the words carry it.
pub fn banner<R>(ui: &mut Ui, tone: Tone, title: &str, body: &str, extra: impl FnOnce(&mut Ui) -> R) -> R {
    let width = ui.available_width();
    let bg = ui.painter().add(Shape::Noop);
    let inner = ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(16, 14)).show(ui, |ui| {
            ui.set_width(width - 32.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (ir, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                glyph_fill(ui, ir.center(), tone.icon(), 22.0, tone.color());
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if !title.is_empty() {
                        text(ui, Type::BodyStrong, TEXT, title);
                    }
                    if !body.is_empty() {
                        text(ui, Type::Small, TEXT_2, body);
                    }
                    extra(ui)
                })
                .inner
            })
            .inner
        })
        .inner
    });
    let rect = inner.response.rect;
    ui.painter().set(bg, egui::epaint::RectShape::new(rect, CornerRadius::same(R_CARD), mix(SURFACE, tone.color(), 0.07), Stroke::new(1.0_f32, mix(BORDER, tone.color(), 0.35)), StrokeKind::Inside));
    inner.inner
}

/// A row with an icon in a rounded square, a title and a line under it.
pub fn fact(ui: &mut Ui, g: &str, title: &str, body: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let (ir, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
        ui.painter().rect(ir, CornerRadius::same(10), SURFACE_HI, Stroke::new(1.0_f32, BORDER), StrokeKind::Inside);
        glyph(ui, ir.center(), g, 20.0, TEXT);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            text(ui, Type::BodyStrong, TEXT, title);
            text(ui, Type::Small, TEXT_2, body);
        });
    });
}

// ---- progress --------------------------------------------------------------------------------------------
/// A bar. `fraction` None means "working, amount unknown": a band moves along the track.
pub fn progress(ui: &mut Ui, fraction: Option<f32>, height: f32, active: bool) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let r = CornerRadius::same((height / 2.0) as u8);
    ui.painter().rect_filled(rect, r, SURFACE_TOP);
    match fraction {
        Some(f) => {
            let shown = ui.ctx().animate_value_with_time(ui.id().with(("bar", rect.min.y as i32)), f.clamp(0.0, 1.0), 0.4);
            if shown > 0.0 {
                let w = (rect.width() * shown).max(height);
                let fill = Rect::from_min_size(rect.min, vec2(w, height));
                ui.painter().rect_filled(fill, r, if active { ACCENT } else { TEXT_3 });
            }
        }
        None => {
            let t = ui.input(|i| i.time);
            let phase = ((t * 0.9) % 1.0) as f32;
            let w = rect.width() * 0.28;
            let x = rect.min.x - w + (rect.width() + w) * phase;
            let band = Rect::from_min_max(pos2(x.max(rect.min.x), rect.min.y), pos2((x + w).min(rect.max.x), rect.max.y));
            if band.width() > height {
                ui.painter().rect_filled(band, r, ACCENT);
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        }
    }
    rect
}

/// A small turning arc: "this is being worked on".
pub fn spinner(ui: &mut Ui, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    spinner_at(ui, rect.center(), size, color);
}

pub fn spinner_at(ui: &Ui, c: egui::Pos2, size: f32, color: Color32) {
    let t = ui.input(|i| i.time) as f32;
    let r = size / 2.0 - 1.5;
    let start = t * 5.0;
    let n = 20;
    let pts: Vec<egui::Pos2> = (0..=n).map(|k| {
        let a = start + k as f32 / n as f32 * std::f32::consts::TAU * 0.72;
        pos2(c.x + r * a.cos(), c.y + r * a.sin())
    }).collect();
    ui.painter().circle_stroke(c, r, Stroke::new(2.0_f32, tint(color, 0.18)));
    ui.painter().add(Shape::line(pts, Stroke::new(2.0_f32, color)));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}

/// Wi-Fi strength as four bars; the bars say it, the colour does not.
pub fn signal_bars(ui: &mut Ui, signal: u8) {
    let (rect, _) = ui.allocate_exact_size(vec2(20.0, 16.0), Sense::hover());
    let level = match signal {
        0..=24 => 1,
        25..=49 => 2,
        50..=74 => 3,
        _ => 4,
    };
    for k in 0..4 {
        let h = 4.0 + k as f32 * 4.0;
        let x = rect.min.x + k as f32 * 5.0;
        let bar = Rect::from_min_max(pos2(x, rect.max.y - h), pos2(x + 3.0, rect.max.y));
        ui.painter().rect_filled(bar, CornerRadius::same(1), if k < level { TEXT } else { BORDER_HI });
    }
}

/// A pill with a short status in it.
pub fn pill(ui: &mut Ui, s: &str, fg: Color32, bg: Color32) {
    let galley = ui.painter().layout_no_wrap(s.to_string(), font(Type::Caption), fg);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(16.0, 8.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(255), bg);
    ui.painter().galley(rect.min + vec2(8.0, 4.0), galley, fg);
}

pub fn hline(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0, BORDER);
}

/// A child area with its own layout that does not move the parent's cursor.
pub fn area(ui: &mut Ui, rect: Rect, layout: Layout) -> Ui {
    ui.new_child(UiBuilder::new().max_rect(rect).layout(layout))
}

/// A dialog over the screen. The content returns what was decided.
pub fn modal<R>(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let frame = egui::Frame::NONE
        .fill(SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER_HI))
        .corner_radius(CornerRadius::same(16))
        .inner_margin(egui::Margin::same(28))
        .shadow(egui::Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(160) });
    egui::Modal::new(Id::new(id))
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(170))
        .show(ctx, |ui| {
            ui.set_width(width.min(ui.ctx().content_rect().width() - 96.0));
            ui.spacing_mut().item_spacing.y = theme::S3;
            add(ui)
        })
        .inner
}
