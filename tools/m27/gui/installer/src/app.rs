//! The installer's window: a sidebar that shows where you are, and one screen at a time beside it.
//! Screens live in screens.rs; this file is the frame around them and the rules for moving between them.

use crate::backend::{Backend, Cmd};
use crate::model::*;
use crate::theme::{self, *};
use crate::widgets::{self as w, icon, Btn};
use egui::{pos2, vec2, Align, Align2, Color32, CornerRadius, Key, Layout, Rect, Sense, Stroke, StrokeKind, Ui};
use serde::Serialize;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash, Serialize)]
pub enum Screen {
    Welcome,
    Network,
    ThisPc,
    Licence,
    Disk,
    Account,
    Install,
    Done,
}

impl Screen {
    pub const STEPS: [(Screen, &'static str); 7] = [
        (Screen::Welcome, "Welcome"),
        (Screen::Network, "Network"),
        (Screen::ThisPc, "This PC"),
        (Screen::Licence, "Licence"),
        (Screen::Disk, "Disk"),
        (Screen::Account, "Account"),
        (Screen::Install, "Install"),
    ];
    pub fn parse(s: &str) -> Option<Screen> {
        Some(match s {
            "welcome" => Screen::Welcome,
            "network" => Screen::Network,
            "thispc" | "this-pc" => Screen::ThisPc,
            "licence" | "license" => Screen::Licence,
            "disk" => Screen::Disk,
            "account" => Screen::Account,
            "install" => Screen::Install,
            "done" => Screen::Done,
            _ => return None,
        })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Dialog {
    None,
    Keyboard,
    Disagree,
    /// the disk about to be erased
    Erase(Box<Disk>),
    Stop,
    Power,
}

/// What a button in the footer does.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Back,
    Next,
    Agree,
    Disagree,
    AskErase,
    SubmitAccount,
    ToggleDetails,
    AskStop,
    Retry,
    Restart,
    ShutDown,
    NetApplyManual,
    NetCancel,
    Rescan,
}

pub struct FootBtn {
    pub kind: Btn,
    pub label: String,
    pub enabled: bool,
    pub act: Act,
    pub icon: Option<&'static str>,
}

#[derive(Default)]
pub struct Foot {
    pub left: Vec<FootBtn>,
    pub right: Vec<FootBtn>,
    /// a line of small text between the two groups
    pub note: Option<String>,
}

impl Foot {
    pub fn back(mut self, enabled: bool) -> Self {
        self.left.push(FootBtn { kind: Btn::Ghost, label: "Back".into(), enabled, act: Act::Back, icon: Some(icon::ARROW_LEFT) });
        self
    }
    pub fn left(mut self, kind: Btn, label: &str, enabled: bool, act: Act) -> Self {
        self.left.push(FootBtn { kind, label: label.into(), enabled, act, icon: None });
        self
    }
    pub fn right(mut self, kind: Btn, label: &str, enabled: bool, act: Act) -> Self {
        self.right.push(FootBtn { kind, label: label.into(), enabled, act, icon: None });
        self
    }
    pub fn note(mut self, n: impl Into<String>) -> Self {
        self.note = Some(n.into());
        self
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum NetView {
    /// the status and, when offline, the ways to connect
    Main,
    Manual,
    /// a network was picked and wants its password
    Password(WifiNet),
    Hidden,
}

/// The backend's state as it was at the start of this frame.
#[derive(Clone)]
pub struct Snap {
    pub net: NetState,
    pub hw: HwCheck,
    pub licence: Licence,
    pub disks: Vec<Disk>,
    pub disks_loaded: bool,
    pub install: Install,
}

pub struct App {
    pub backend: Backend,
    pub screen: Screen,
    pub dialog: Dialog,
    pub snap: Snap,
    /// "Debug port: 192.168.1.57:7000" when the boot parameter switched it on
    pub debug_note: Option<String>,
    /// the keyboard layout in use; `layout_dirty` tells the input side to switch
    pub layout_id: String,
    pub layout_dirty: bool,
    emblem: Option<egui::TextureHandle>,
    entered: f64,
    /// the network screen was reached while the silent attempt was still running
    net_waiting: bool,
    pub(crate) focus_request: Option<&'static str>,
    prev_focus_kind: Option<&'static str>,
    /// when a key was last pressed or a button clicked, and whether that happened in this frame
    last_input: f64,
    input_now: bool,
    dialog_opened: f64,
    /// the pointer went down after enough quiet: its release may press a destructive button
    press_armed: bool,
    release_armed: bool,
    pub last_widgets: Vec<w::WidgetInfo>,

    // welcome
    pub(crate) kb_filter: String,
    pub(crate) kb_test: String,
    // network
    pub(crate) net_view: NetView,
    pub(crate) net_change: bool,
    pub(crate) manual: Ipv4,
    pub(crate) manual_iface: String,
    pub(crate) manual_tried: bool,
    pub(crate) wifi_password: String,
    pub(crate) wifi_show: bool,
    pub(crate) hidden_ssid: String,
    // licence
    pub agreed_sha256: Option<String>,
    // disk
    pub(crate) disk_choice: Option<String>,
    // account
    pub(crate) full_name: String,
    pub(crate) user: String,
    pub(crate) user_edited: bool,
    pub(crate) password: String,
    pub(crate) password2: String,
    pub(crate) show_password: bool,
    pub(crate) account_tried: bool,
    pub(crate) account_sent: bool,
    // install
    pub(crate) details: bool,
    pub(crate) log_follow: bool,
}

impl App {
    pub fn new(backend: Backend) -> App {
        let snap = snapshot(&backend);
        App {
            backend,
            screen: Screen::Welcome,
            dialog: Dialog::None,
            snap,
            debug_note: None,
            layout_id: "us".into(),
            layout_dirty: false,
            emblem: None,
            entered: 0.0,
            net_waiting: false,
            focus_request: None,
            prev_focus_kind: None,
            last_input: -100.0,
            input_now: false,
            dialog_opened: -100.0,
            press_armed: false,
            release_armed: false,
            last_widgets: vec![],
            kb_filter: String::new(),
            kb_test: String::new(),
            net_view: NetView::Main,
            net_change: false,
            manual: Ipv4 { mask: "255.255.255.0".into(), ..Ipv4::default() },
            manual_iface: String::new(),
            manual_tried: false,
            wifi_password: String::new(),
            wifi_show: false,
            hidden_ssid: String::new(),
            agreed_sha256: None,
            disk_choice: None,
            full_name: String::new(),
            user: String::new(),
            user_edited: false,
            password: String::new(),
            password2: String::new(),
            show_password: false,
            account_tried: false,
            account_sent: false,
            details: false,
            log_follow: true,
        }
    }

    pub fn go(&mut self, s: Screen) {
        if s == self.screen {
            return;
        }
        self.screen = s;
        self.entered = -1.0;
        self.dialog = Dialog::None;
        match s {
            Screen::Network => {
                self.net_view = NetView::Main;
                self.net_change = false;
            }
            Screen::ThisPc if !self.snap.hw.done && !self.snap.hw.running => self.backend.send(Cmd::HwCheck),
            Screen::Licence if matches!(self.snap.licence, Licence::Idle) => self.backend.send(Cmd::LicenceFetch),
            Screen::Disk => self.backend.send(Cmd::Disks),
            Screen::Account => self.focus_request = Some("Full name"),
            _ => {}
        }
    }

    /// The erase was confirmed by a click: from here the disk is being changed.
    pub fn locked_in(&self) -> bool {
        self.snap.install.phase != Phase::Idle
    }

    fn next(&mut self) {
        match self.screen {
            Screen::Welcome => {
                // a working connection needs no screen of its own
                if self.snap.net.ready() {
                    self.go(Screen::ThisPc)
                } else {
                    self.net_waiting = matches!(self.snap.net.phase, NetPhase::Auto | NetPhase::Connecting(_)) || self.snap.net.apple == Reach::Checking;
                    self.go(Screen::Network)
                }
            }
            Screen::Network => self.go(Screen::ThisPc),
            Screen::ThisPc => self.go(Screen::Licence),
            Screen::Licence => self.go(Screen::Disk),
            Screen::Disk => self.go(Screen::Account),
            Screen::Account => self.go(Screen::Install),
            Screen::Install => self.go(Screen::Done),
            Screen::Done => {}
        }
    }

    fn back(&mut self) {
        let to = match self.screen {
            Screen::Network => Screen::Welcome,
            Screen::ThisPc => Screen::Network,
            Screen::Licence => Screen::ThisPc,
            Screen::Disk => Screen::Licence,
            _ => return,
        };
        self.net_waiting = false;
        self.go(to);
    }

    pub fn act(&mut self, a: Act, now: f64) {
        match a {
            Act::Back => self.back(),
            Act::Next => self.next(),
            Act::Agree => {
                if let Licence::Ready { sha256, .. } = &self.snap.licence {
                    self.agreed_sha256 = Some(sha256.clone());
                    self.backend.log("info", format!("the licence was agreed to on the screen (sha256 {sha256})"));
                    self.next();
                }
            }
            Act::Disagree => self.open(Dialog::Disagree, now),
            Act::AskErase => {
                if let Some(d) = self.chosen_disk() {
                    self.open(Dialog::Erase(Box::new(d)), now);
                }
            }
            Act::SubmitAccount => self.submit_account(),
            Act::ToggleDetails => self.details = !self.details,
            Act::AskStop => self.open(Dialog::Stop, now),
            Act::Retry => self.backend.send(Cmd::InstallRetry),
            Act::Restart => self.backend.send(Cmd::Power { off: false }),
            Act::ShutDown => self.open(Dialog::Power, now),
            Act::NetApplyManual => self.apply_manual(),
            Act::NetCancel => self.net_view = NetView::Main,
            Act::Rescan => self.backend.send(Cmd::Disks),
        }
    }

    pub fn chosen_disk(&self) -> Option<Disk> {
        let id = self.disk_choice.as_ref()?;
        self.snap.disks.iter().find(|d| &d.id == id && d.refusal.is_none()).cloned()
    }

    fn emblem(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        self.emblem
            .get_or_insert_with(|| {
                // the emblem file has a black background: its brightness becomes the alpha, so it sits on any dark surface
                let png = include_bytes!("../../../../../.github/assets/emblem.png");
                let mut dec = png::Decoder::new(std::io::Cursor::new(&png[..]));
                dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
                let mut reader = dec.read_info().expect("emblem.png");
                let mut buf = vec![0u8; reader.output_buffer_size().expect("emblem size")];
                let info = reader.next_frame(&mut buf).expect("emblem.png");
                let n = match info.color_type {
                    png::ColorType::Rgba => 4,
                    _ => 3,
                };
                let mut rgba = Vec::with_capacity((info.width * info.height * 4) as usize);
                for px in buf[..info.buffer_size()].chunks_exact(n) {
                    let a = px[0].max(px[1]).max(px[2]);
                    let un = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255) / a as u32).min(255) as u8 };
                    rgba.extend_from_slice(&[un(px[0]), un(px[1]), un(px[2]), a]);
                }
                let img = egui::ColorImage::from_rgba_unmultiplied([info.width as usize, info.height as usize], &rgba);
                ctx.load_texture("emblem", img, egui::TextureOptions::LINEAR)
            })
            .clone()
    }

    pub fn draw_emblem(&mut self, ui: &Ui, rect: Rect) {
        let tex = self.emblem(ui.ctx());
        ui.painter().image(tex.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }

    /// Seconds of quiet a destructive answer needs before it is taken.
    pub const ARM_SECS: f64 = 2.0;

    /// Called with every frame's input before egui sees it. While an installation runs or a question is on the
    /// screen, a held key counts once: its repeats are dropped, so leaning on the keyboard is one key press.
    pub fn filter_input(&mut self, raw: &mut egui::RawInput) {
        let guarded = self.snap.install.phase == Phase::Running || self.dialog != Dialog::None;
        if guarded {
            let mut repeated = false;
            raw.events.retain(|e| {
                let r = matches!(e, egui::Event::Key { repeat: true, .. });
                repeated |= r;
                !r
            });
            if repeated {
                // the text a repeating key would type goes with it
                raw.events.retain(|e| !matches!(e, egui::Event::Text(_)));
                self.input_now = true;
            }
        }
        // a click is a press and, a frame or more later, a release: the release inherits what held at the press
        let quiet = self.armed(raw.time.unwrap_or(0.0)) && !self.input_now;
        for e in &raw.events {
            match e {
                egui::Event::PointerButton { pressed: true, .. } => self.press_armed = quiet,
                egui::Event::PointerButton { pressed: false, .. } => self.release_armed = std::mem::take(&mut self.press_armed),
                egui::Event::Key { pressed: true, .. } | egui::Event::Text(_) => self.press_armed = false,
                _ => {}
            }
        }
        self.input_now |= raw.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. } | egui::Event::PointerButton { pressed: true, .. } | egui::Event::Text(_) | egui::Event::MouseWheel { .. }));
    }

    /// May a destructive button be pressed now? Only after two seconds in which nothing was pressed: a cat on
    /// the keyboard, a dropped book or a double click never gets that far, a person reading the question does.
    fn armed(&self, now: f64) -> bool {
        now - self.last_input.max(self.dialog_opened) >= Self::ARM_SECS
    }

    fn open(&mut self, d: Dialog, now: f64) {
        self.dialog = d;
        self.dialog_opened = now;
    }

    /// One frame.
    #[allow(deprecated)]
    pub fn ui(&mut self, ctx: &egui::Context) {
        w::track_keyboard_mode(ctx);
        self.snap = snapshot(&self.backend);
        let now = ctx.input(|i| i.time);
        let armed = self.armed(now) || std::mem::take(&mut self.release_armed);
        if self.input_now {
            self.last_input = now;
            self.input_now = false;
        }
        if self.entered < 0.0 {
            self.entered = now;
        }
        self.automatic(now);
        let enter = ctx.input(|i| i.key_pressed(Key::Enter)) && self.dialog == Dialog::None;
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));
        // Enter does the screen's main thing unless a button or a list entry has the focus (then it presses that)
        let enter_free = enter && matches!(self.prev_focus_kind, None | Some("field") | Some("password"));

        let mut clicked: Option<Act> = None;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(BG)).show(ctx, |ui| {
            let full = ui.max_rect();
            let side = Rect::from_min_max(full.min, pos2(full.min.x + SIDEBAR_W, full.max.y));
            let main = Rect::from_min_max(pos2(side.max.x, full.min.y), full.max);
            ui.painter().rect_filled(side, 0, SIDEBAR);
            ui.painter().line_segment([side.right_top(), side.right_bottom()], Stroke::new(1.0_f32, BORDER));
            let mut sui = w::area(ui, side.shrink2(vec2(S5, S5)), Layout::top_down(Align::Min));
            if let Some(a) = self.sidebar(&mut sui) {
                clicked = Some(a);
            }

            // the reading column: centred in what is left, never wider than text reads well
            let pad = ((main.width() - CONTENT_W) / 2.0).max(40.0);
            let col = Rect::from_min_max(pos2(main.min.x + pad, main.min.y), pos2(main.max.x - pad, main.max.y));
            let foot_h = 84.0;
            let foot = Rect::from_min_max(pos2(col.min.x, col.max.y - foot_h), col.max);
            let fade = ctx.animate_value_with_time(egui::Id::new(("screen-in", self.screen)), 1.0, 0.16);

            let (title, sub) = self.heading();
            let mut hui = w::area(ui, Rect::from_min_max(pos2(col.min.x, col.min.y + 52.0 + (1.0 - fade) * 6.0), pos2(col.max.x, foot.min.y)), Layout::top_down(Align::Min));
            hui.set_opacity(fade);
            hui.spacing_mut().item_spacing.y = S2;
            w::text(&mut hui, Type::Title, TEXT, title);
            if !sub.is_empty() {
                w::text(&mut hui, Type::Body, TEXT_2, sub);
            }
            hui.add_space(S5 - S2);
            let body = hui.available_rect_before_wrap();
            let mut bui = w::area(ui, body, Layout::top_down(Align::Min));
            bui.set_opacity(fade);
            bui.set_clip_rect(body.expand2(vec2(8.0, 0.0)));
            egui::ScrollArea::vertical().id_salt(("body", self.screen)).auto_shrink([false, false]).show(&mut bui, |ui| {
                ui.set_width(body.width());
                ui.spacing_mut().item_spacing.y = S3;
                self.body(ui);
                ui.add_space(S4);
            });

            // the footer: where to go from here
            ui.painter().line_segment([pos2(main.min.x, foot.min.y), pos2(main.max.x, foot.min.y)], Stroke::new(1.0_f32, BORDER));
            let f = self.foot();
            let primary = f.right.iter().rev().find(|b| matches!(b.kind, Btn::Primary | Btn::Danger) && b.enabled).map(|b| b.act);
            let row = Rect::from_center_size(foot.center(), vec2(foot.width(), CTRL_H));
            let mut lui = w::area(ui, row, Layout::left_to_right(Align::Center));
            lui.spacing_mut().item_spacing.x = S2;
            for b in &f.left {
                if w::button_icon(&mut lui, b.kind, &b.label, b.icon, b.enabled).clicked() {
                    clicked = Some(b.act);
                }
            }
            if let Some(n) = &f.note {
                lui.add_space(S2);
                w::text_nowrap(&mut lui, Type::Small, TEXT_3, n);
            }
            let mut rui = w::area(ui, row, Layout::right_to_left(Align::Center));
            rui.spacing_mut().item_spacing.x = S3;
            for b in f.right.iter().rev() {
                if w::button_icon(&mut rui, b.kind, &b.label, b.icon, b.enabled).clicked() {
                    clicked = Some(b.act);
                }
            }
            if enter_free && clicked.is_none() {
                clicked = primary;
            }
        });

        if let Some(a) = clicked {
            self.act(a, now);
        }
        self.dialogs(ctx, armed, escape);
        if escape && self.dialog == Dialog::None && self.net_view != NetView::Main && self.screen == Screen::Network {
            self.net_view = NetView::Main;
        }

        self.last_widgets = w::registry_take(ctx);
        self.prev_focus_kind = self.last_widgets.iter().find(|i| i.focused).map(|i| i.kind);
        // something is always moving while a job runs; otherwise the screen is still and nothing is drawn
        if self.snap.install.phase == Phase::Running {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// Steps the user is spared: moving on when a wait ends by itself.
    fn automatic(&mut self, now: f64) {
        match self.screen {
            Screen::Network if self.net_waiting => {
                if self.snap.net.ready() {
                    // let "Connected" be seen for a moment, then carry on
                    if now - self.entered > 0.9 {
                        self.net_waiting = false;
                        self.go(Screen::ThisPc);
                    }
                } else if self.snap.net.phase == NetPhase::Offline || !matches!(self.snap.net.apple, Reach::Unknown | Reach::Checking | Reach::Ok) {
                    self.net_waiting = false;
                }
            }
            Screen::Install if self.snap.install.phase == Phase::Done => self.go(Screen::Done),
            _ => {}
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
            self.draw_emblem(ui, r);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(2.0);
                w::text_nowrap(ui, Type::Heading, TEXT, "Anathema");
                w::text_nowrap(ui, Type::Small, TEXT_3, format!("{MACOS} installer"));
            });
        });
        ui.add_space(S6 + 4.0);

        let current = if self.screen == Screen::Done { 7 } else { Screen::STEPS.iter().position(|(s, _)| *s == self.screen).unwrap_or(0) };
        for (i, (_, name)) in Screen::STEPS.iter().enumerate() {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
            let c = pos2(row.min.x + 11.0, row.center().y);
            if i + 1 < Screen::STEPS.len() {
                ui.painter().line_segment([c + vec2(0.0, 12.0), c + vec2(0.0, 26.0)], Stroke::new(1.5_f32, if i < current { BORDER_HI } else { BORDER }));
            }
            let t = ui.ctx().animate_bool_with_time(egui::Id::new(("step", i)), i == current, 0.2);
            let (label_c, label_t) = if i < current {
                ui.painter().circle_filled(c, 10.0, SURFACE_TOP);
                w::glyph(ui, c, icon::CHECK, 12.0, TEXT_2);
                (TEXT_2, Type::Body)
            } else if i == current {
                ui.painter().circle_filled(c, 10.0, tint(ACCENT, 0.22 * t));
                ui.painter().circle_filled(c, 5.0, ACCENT);
                (TEXT, Type::BodyStrong)
            } else {
                ui.painter().circle_stroke(c, 9.25, Stroke::new(1.5_f32, BORDER));
                (TEXT_3, Type::Body)
            };
            ui.painter().text(pos2(row.min.x + 34.0, row.center().y), Align2::LEFT_CENTER, *name, font(label_t), label_c);
        }

        // the bottom: what is true the whole way through
        let bottom = ui.max_rect();
        let mut b = w::area(ui, Rect::from_min_max(pos2(bottom.min.x, bottom.max.y - 132.0), bottom.max), Layout::bottom_up(Align::Min));
        b.spacing_mut().item_spacing.y = 2.0;
        if w::button_icon(&mut b, Btn::Ghost, "Shut down", Some(icon::POWER), true).clicked() {
            act = Some(Act::ShutDown);
        }
        b.add_space(S2);
        if let Some(n) = &self.debug_note {
            status_row(&mut b, icon::BUG, WARN, n);
        }
        let kb = crate::keymap::find(&self.layout_id).map(|l| l.name).unwrap_or("English (US)");
        status_row(&mut b, icon::KEYBOARD, TEXT_3, kb);
        let n = &self.snap.net;
        let (g, c, s) = match (&n.phase, &n.apple) {
            (NetPhase::Online, Reach::Ok) => (
                match n.active_kind() {
                    Some(IfKind::Wifi) => icon::WIFI_HIGH,
                    Some(IfKind::Tether) => icon::DEVICE_MOBILE,
                    _ => icon::PLUGS_CONNECTED,
                },
                TEXT_2,
                match n.active_kind() {
                    Some(IfKind::Wifi) => "Connected by Wi-Fi",
                    Some(IfKind::Tether) => "Connected through a phone",
                    _ => "Connected by cable",
                },
            ),
            (NetPhase::Online, Reach::Unknown | Reach::Checking) => (icon::PLUGS_CONNECTED, TEXT_3, "Checking the connection"),
            (NetPhase::Online, _) => (icon::WARNING, WARN, "Apple is out of reach"),
            (NetPhase::Offline, _) => (icon::PLUGS, TEXT_3, "Not connected"),
            _ => (icon::PLUGS, TEXT_3, "Connecting"),
        };
        status_row(&mut b, g, c, s);
        act
    }

    fn dialogs(&mut self, ctx: &egui::Context, armed: bool, escape: bool) {
        match self.dialog.clone() {
            Dialog::None => {}
            Dialog::Keyboard => self.keyboard_dialog(ctx, escape),
            Dialog::Disagree => {
                let mut close = escape;
                w::modal(ctx, "disagree", 460.0, |ui| {
                    w::text(ui, Type::Heading, TEXT, "macOS can't be installed without the licence");
                    w::text(ui, Type::Body, TEXT_2, "macOS is Apple's software, and Apple's licence is the condition for using it. If you don't agree, nothing is downloaded and nothing on this PC is changed.");
                    ui.add_space(S2);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = S3;
                        let r = w::button(ui, Btn::Primary, "Read it again", true);
                        if self.take_focus("Read it again") {
                            r.request_focus();
                        }
                        if r.clicked() {
                            close = true;
                        }
                        if w::button(ui, Btn::Secondary, "Shut down", true).clicked() {
                            self.backend.send(Cmd::Power { off: true });
                        }
                    });
                });
                if close {
                    self.dialog = Dialog::None;
                }
            }
            Dialog::Erase(disk) => {
                let mut close = escape;
                let mut go = false;
                // a second Enter or a double click must not be able to answer for the user
                if !armed {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                w::modal(ctx, "erase", 520.0, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                        ui.painter().rect_filled(r, CornerRadius::same(12), tint(ACCENT, 0.16));
                        w::glyph_fill(ui, r.center(), icon::WARNING, 24.0, ACCENT_HI);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            w::text(ui, Type::Heading, TEXT, "Erase this disk?");
                            w::text(ui, Type::Small, TEXT_2, format!("{} · {}", disk.model, human_size(disk.size)));
                        });
                    });
                    ui.add_space(S1);
                    let lost = crate::screens::what_is_lost(&disk);
                    if lost.is_empty() {
                        w::text(ui, Type::Body, TEXT_2, "The disk looks empty. Anything that is on it all the same will be deleted for good.");
                    } else {
                        w::text(ui, Type::Body, TEXT_2, "Everything on it will be deleted for good:");
                        egui::Frame::NONE.fill(BG).corner_radius(CornerRadius::same(R_CTRL)).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 4.0;
                            for l in &lost {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    w::icon_inline(ui, icon::X, 14.0, ACCENT_HI);
                                    w::text(ui, Type::Body, TEXT, l);
                                });
                            }
                        });
                    }
                    w::text(ui, Type::Body, TEXT_2, "This can't be undone, and it starts as soon as you confirm. No other disk is touched.");
                    ui.add_space(S2);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = S3;
                        if w::button(ui, Btn::Danger, "Erase disk and install", armed).clicked() {
                            go = true;
                        }
                        let r = w::button(ui, Btn::Secondary, "Cancel", true);
                        if self.take_focus("Cancel") {
                            r.request_focus();
                        }
                        if r.clicked() {
                            close = true;
                        }
                    });
                });
                if go {
                    let sha = self.agreed_sha256.clone().unwrap_or_default();
                    self.backend.log("info", format!("erasing {} ({}) was confirmed on the screen", disk.model, human_size(disk.size)));
                    self.backend.send(Cmd::InstallStart { disk: *disk, licence_sha256: sha });
                    self.dialog = Dialog::None;
                    self.go(Screen::Account);
                } else if close {
                    self.dialog = Dialog::None;
                }
            }
            Dialog::Stop => {
                let mut close = escape;
                if !armed {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                w::modal(ctx, "stop", 460.0, |ui| {
                    w::text(ui, Type::Heading, TEXT, "Stop the installation?");
                    w::text(ui, Type::Body, TEXT_2, "The disk has already been erased. If you stop now it is left without a system, and the installation has to start again from the beginning, download included.");
                    ui.add_space(S2);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = S3;
                        let r = w::button(ui, Btn::Primary, "Keep installing", true);
                        if self.take_focus("Keep installing") {
                            r.request_focus();
                        }
                        if r.clicked() {
                            close = true;
                        }
                        if w::button(ui, Btn::Secondary, "Stop", armed).clicked() {
                            self.backend.log("warn", "stopping the installation was confirmed on the screen");
                            self.backend.send(Cmd::InstallStop);
                            close = true;
                        }
                    });
                });
                if close {
                    self.dialog = Dialog::None;
                }
            }
            Dialog::Power => {
                let mut close = escape;
                let busy = self.snap.install.phase == Phase::Running;
                // while installing, turning the PC off is as final as stopping: the same patience is asked
                let may = armed || !busy;
                if !may {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                w::modal(ctx, "power", 440.0, |ui| {
                    w::text(ui, Type::Heading, TEXT, if busy { "Shut down in the middle of installing?" } else { "Shut down this PC?" });
                    w::text(ui, Type::Body, TEXT_2, if busy {
                        "The disk has already been erased. Shutting down now leaves it without a system."
                    } else if self.snap.install.phase == Phase::Done {
                        "macOS is installed. Remove the installer's USB stick before you turn the PC on again."
                    } else {
                        "Nothing on this PC has been changed."
                    });
                    ui.add_space(S2);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = S3;
                        let r = w::button(ui, Btn::Primary, "Cancel", true);
                        if self.take_focus("Cancel") {
                            r.request_focus();
                        }
                        if r.clicked() {
                            close = true;
                        }
                        if w::button(ui, Btn::Secondary, "Restart", may).clicked() {
                            self.backend.send(Cmd::Power { off: false });
                            close = true;
                        }
                        if w::button(ui, Btn::Secondary, "Shut down", may).clicked() {
                            self.backend.send(Cmd::Power { off: true });
                            close = true;
                        }
                    });
                });
                if close {
                    self.dialog = Dialog::None;
                }
            }
        }
        // a dialog that just opened puts the focus on its safe answer
        if self.dialog != Dialog::None && self.focus_request.is_none() && self.prev_dialog_closed() {
            self.focus_request = Some(match self.dialog {
                Dialog::Disagree => "Read it again",
                Dialog::Stop => "Keep installing",
                Dialog::Keyboard => "Search",
                _ => "Cancel",
            });
        }
    }

    fn prev_dialog_closed(&self) -> bool {
        // no widget of a dialog was on the screen last frame
        !self.last_widgets.iter().any(|i| matches!(i.label.as_str(), "Read it again" | "Keep installing" | "Cancel" | "Search"))
    }

    /// True once, for the widget that was asked to take the focus.
    pub(crate) fn take_focus(&mut self, label: &str) -> bool {
        if self.focus_request.is_some_and(|f| f == label) {
            self.focus_request = None;
            true
        } else {
            false
        }
    }
}

fn status_row(ui: &mut Ui, g: &str, color: Color32, s: &str) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    w::glyph(ui, pos2(row.min.x + 11.0, row.center().y), g, 17.0, color);
    let galley = ui.painter().layout_no_wrap(s.to_string(), font(Type::Small), if color == WARN { WARN } else { TEXT_2 });
    let clip = Rect::from_min_max(pos2(row.min.x + 34.0, row.min.y), row.max);
    ui.painter().with_clip_rect(clip).galley(pos2(clip.min.x, row.center().y - galley.size().y / 2.0), galley, TEXT_2);
}

pub fn snapshot(b: &Backend) -> Snap {
    b.state(|s| Snap { net: s.net.clone(), hw: s.hw.clone(), licence: s.licence.clone(), disks: s.disks.clone(), disks_loaded: s.disks_loaded, install: s.install.clone() })
}

/// A plain rounded box, for groups of rows.
pub fn panel<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let width = ui.available_width();
    egui::Frame::NONE
        .fill(SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(R_CARD))
        .inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(width - 32.0);
            add(ui)
        })
        .inner
}

#[allow(dead_code)]
pub fn outline(ui: &Ui, rect: Rect) {
    ui.painter().rect_stroke(rect, CornerRadius::same(R_CARD), Stroke::new(1.0_f32, BORDER), StrokeKind::Inside);
}

pub fn scale_for(w: u32, h: u32) -> f32 {
    theme::scale_for(w, h)
}
