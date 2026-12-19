//! The screens, in the order the user meets them. Each says one thing, in plain words, and asks for at most
//! one decision.

use crate::app::{panel, Act, App, Dialog, Foot, NetView, Screen};
use crate::backend::Cmd;
use crate::eta::Estimator;
use crate::model::*;
use crate::theme::*;
use crate::widgets::{self as w, icon, Btn, Field, Tone};
use egui::{pos2, vec2, Align, CornerRadius, Layout, Rect, Sense, Stroke, Ui};

impl App {
    pub(crate) fn heading(&self) -> (String, String) {
        let i = &self.snap.install;
        match self.screen {
            Screen::Welcome => (format!("Install {MACOS} on this PC"), "Anathema downloads macOS from Apple and rebuilds it to run on PC hardware. After a few questions it works on its own.".into()),
            Screen::Network => ("Connect to the internet".into(), "macOS is downloaded from Apple during installation.".into()),
            Screen::ThisPc => ("What will work on this PC".into(), "macOS was made for Apple's hardware. Here is how it gets on with yours.".into()),
            Screen::Licence => ("Apple's software licence".into(), format!("{MACOS} is Apple's software. To install it, read the licence and agree to it.")),
            Screen::Disk => ("Where should macOS go?".into(), "macOS needs a whole internal disk to itself. The disk you choose is erased.".into()),
            Screen::Account => ("Create your account".into(), "This is the account you will sign in to macOS with.".into()),
            Screen::Install => match i.phase {
                Phase::Failed => ("The installation stopped".into(), String::new()),
                Phase::Stopped => ("Installation stopped".into(), String::new()),
                _ => (format!("Installing {MACOS}"), "You can leave the PC to it. Nothing more is needed from you until it is done.".into()),
            },
            Screen::Done => (format!("{MACOS} is installed"), String::new()),
        }
    }

    pub(crate) fn foot(&self) -> Foot {
        let s = &self.snap;
        match self.screen {
            Screen::Welcome => Foot::default().right(Btn::Primary, "Continue", true, Act::Next),
            Screen::Network => match self.net_view {
                NetView::Manual => Foot::default().left(Btn::Ghost, "Cancel", true, Act::NetCancel).right(Btn::Primary, "Use these settings", true, Act::NetApplyManual),
                NetView::Password(_) | NetView::Hidden => Foot::default().left(Btn::Ghost, "Cancel", true, Act::NetCancel),
                NetView::Main => Foot::default().back(true).right(Btn::Primary, "Continue", s.net.ready(), Act::Next),
            },
            Screen::ThisPc => Foot::default().back(true).right(Btn::Primary, "Continue", s.hw.done && !self.blocked().is_some(), Act::Next),
            Screen::Licence => {
                let ready = matches!(s.licence, Licence::Ready { .. });
                Foot::default().back(true).right(Btn::Secondary, "Disagree", ready, Act::Disagree).right(Btn::Primary, "Agree", ready, Act::Agree)
            }
            Screen::Disk => Foot::default().back(true).right(Btn::Primary, "Install…", self.chosen_disk().is_some() && self.agreed_sha256.is_some(), Act::AskErase),
            Screen::Account => Foot::default().right(Btn::Primary, "Continue", true, Act::SubmitAccount),
            Screen::Install => {
                let details = if self.details { "Hide details" } else { "Show details" };
                match s.install.phase {
                    Phase::Failed => Foot::default().left(Btn::Ghost, "Give up", true, Act::AskStop).right(Btn::Secondary, details, true, Act::ToggleDetails).right(Btn::Primary, "Try again", true, Act::Retry),
                    Phase::Stopped => Foot::default().right(Btn::Secondary, details, true, Act::ToggleDetails).right(Btn::Primary, "Shut down", true, Act::ShutDown),
                    _ => Foot::default().left(Btn::Ghost, "Stop installing", true, Act::AskStop).right(Btn::Secondary, details, true, Act::ToggleDetails),
                }
            }
            Screen::Done => Foot::default().right(Btn::Secondary, "Shut down", true, Act::ShutDown).right(Btn::Primary, "Restart", true, Act::Restart),
        }
    }

    pub(crate) fn body(&mut self, ui: &mut Ui) {
        match self.screen {
            Screen::Welcome => self.welcome(ui),
            Screen::Network => self.network(ui),
            Screen::ThisPc => self.this_pc(ui),
            Screen::Licence => self.licence(ui),
            Screen::Disk => self.disk(ui),
            Screen::Account => self.account(ui),
            Screen::Install => self.install(ui),
            Screen::Done => self.done(ui),
        }
    }

    // ---- welcome -----------------------------------------------------------------------------------------
    fn welcome(&mut self, ui: &mut Ui) {
        let typical = human_duration(Estimator::typical(self.snap.hw.cpus));
        ui.spacing_mut().item_spacing.y = S4;
        w::fact(ui, icon::CLOCK, &format!("It takes {typical}"), "A few minutes of questions first. Then you can walk away.");
        w::fact(ui, icon::CLOUD_ARROW_DOWN, "About 10 GB is downloaded from Apple", "A network cable is best. Wi-Fi and a phone's USB tethering work too.");
        w::fact(ui, icon::HARD_DRIVES, "One internal disk is erased", "You choose which one. Nothing is changed until you confirm it.");
        w::fact(ui, icon::FLASK, "This is experimental", "Not all hardware works yet, and some of macOS's security checks are relaxed. Use a PC you can afford to experiment on.");
        ui.add_space(S1);
        w::hline(ui);
        ui.add_space(S1);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let (ir, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
            w::glyph(ui, ir.center(), icon::KEYBOARD, 22.0, TEXT_2);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                w::text_nowrap(ui, Type::Small, TEXT_3, "Keyboard layout");
                w::text_nowrap(ui, Type::BodyStrong, TEXT, crate::keymap::find(&self.layout_id).map(|l| l.name).unwrap_or("English (US)"));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if w::button(ui, Btn::Secondary, "Change", true).clicked() {
                    self.kb_filter.clear();
                    self.dialog = Dialog::Keyboard;
                }
            });
        });
    }

    pub(crate) fn keyboard_dialog(&mut self, ctx: &egui::Context, escape: bool) {
        let mut close = escape;
        w::modal(ctx, "keyboard", 480.0, |ui| {
            w::text(ui, Type::Heading, TEXT, "Keyboard layout");
            w::text(ui, Type::Small, TEXT_2, "Choose the layout printed on your keys. It is used at once, so the passwords you type here come out as you expect.");
            let r = Field::new("Search").hint("Search, for example German").width(480.0).show(ui, &mut self.kb_filter);
            if self.take_focus("Search") {
                r.request_focus();
            }
            let filter = self.kb_filter.to_lowercase();
            egui::ScrollArea::vertical().max_height(248.0).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let mut any = false;
                let hit = |name: &str| name.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|word| word.starts_with(&filter));
                for l in crate::keymap::layouts().iter().filter(|l| filter.is_empty() || hit(l.name) || l.id.starts_with(&filter)) {
                    any = true;
                    let selected = l.id == self.layout_id;
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                    let hot = resp.hovered() || resp.has_focus();
                    if selected || hot {
                        ui.painter().rect_filled(rect, CornerRadius::same(R_CTRL), if selected { SURFACE_TOP } else { SURFACE_HI });
                    }
                    ui.painter().text(pos2(rect.min.x + 12.0, rect.center().y), egui::Align2::LEFT_CENTER, l.name, font(if selected { Type::BodyStrong } else { Type::Body }), TEXT);
                    if selected {
                        w::glyph(ui, pos2(rect.max.x - 18.0, rect.center().y), icon::CHECK, 16.0, TEXT);
                    }
                    if resp.clicked() {
                        self.layout_id = l.id.to_string();
                        self.layout_dirty = true;
                    }
                }
                if !any {
                    ui.add_space(S5);
                    ui.vertical_centered(|ui| w::text(ui, Type::Body, TEXT_3, "No layout with that name."));
                }
            });
            Field::new("Try it").hint("Type here to check your keys: @ # / ? \" ' z y").width(480.0).show(ui, &mut self.kb_test);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if w::button(ui, Btn::Primary, "Done", true).clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.kb_test.clear();
            self.dialog = Dialog::None;
        }
    }

    // ---- network -----------------------------------------------------------------------------------------
    fn network(&mut self, ui: &mut Ui) {
        match self.net_view.clone() {
            NetView::Manual => return self.network_manual(ui),
            NetView::Password(net) => return self.network_password(ui, net),
            NetView::Hidden => return self.network_hidden(ui),
            NetView::Main => {}
        }
        let n = self.snap.net.clone();
        let waiting = |ui: &mut Ui, what: &str, more: &str| {
            panel(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    w::spinner(ui, 22.0, TEXT);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        w::text(ui, Type::BodyStrong, TEXT, what);
                        w::text(ui, Type::Small, TEXT_2, more);
                    });
                });
            });
        };
        match (&n.phase, &n.apple) {
            (NetPhase::Auto, _) => waiting(ui, "Looking for a connection", "Trying the network cable first."),
            (NetPhase::Connecting(_), _) => waiting(ui, "Connecting", "Asking the network for an address."),
            (NetPhase::Online, Reach::Unknown | Reach::Checking) => waiting(ui, "Connected. Checking Apple's servers", "Making sure macOS can be downloaded from here."),
            (NetPhase::Online, Reach::Ok) => {
                let how = match n.active_kind() {
                    Some(IfKind::Wifi) => format!("Wi-Fi network \"{}\"", n.wifi.connected.clone().unwrap_or_default()),
                    Some(IfKind::Tether) => "A phone's connection, shared over USB".to_string(),
                    _ => "Network cable".to_string(),
                };
                w::banner(ui, Tone::Ok, "Connected", &format!("{how}. Apple's servers can be reached."), |ui| {
                    ui.add_space(2.0);
                    w::text(ui, Type::Small, TEXT_3, format!("This PC's address is {}{}", n.ip.address, if n.manual { ", set by hand" } else { ", given by the network" }));
                });
                if !self.net_change {
                    if w::link(ui, "Use a different connection").clicked() {
                        self.net_change = true;
                        self.backend.send(Cmd::WifiScan);
                    }
                    return;
                }
            }
            (NetPhase::Online, bad) => {
                let (title, body) = match bad {
                    Reach::Dns => ("This PC is on the network, but can't look up names", "The network gave an address, but no working name server (DNS), so Apple's servers can't be found. If your network needs fixed settings, enter them by hand."),
                    Reach::Blocked => ("This PC is on the network, but Apple's servers don't answer", "Something between here and Apple is in the way: a firewall, or a network that wants you to sign in on a web page first (hotels, guest networks). Try another network, or a phone's USB tethering."),
                    Reach::Clock => ("Apple's servers can't be verified", "This usually means the PC's clock is far off, and the clock could not be set from the network. Set the date in the firmware setup and start again."),
                    _ => ("Apple's servers can't be reached", "The connection works only in part. Try again, or use another network."),
                };
                w::banner(ui, Tone::Warn, title, body, |ui| {
                    ui.add_space(S2);
                    ui.horizontal(|ui| {
                        if w::button(ui, Btn::Secondary, "Try again", true).clicked() {
                            self.backend.send(Cmd::CheckApple);
                        }
                        if w::button(ui, Btn::Ghost, "Enter settings by hand", true).clicked() {
                            self.open_manual();
                        }
                    });
                });
            }
            (NetPhase::Offline, _) => {
                if let Some(p) = &n.problem {
                    w::banner(ui, Tone::Warn, "Not connected yet", p, |_| {});
                }
            }
        }
        if matches!(n.phase, NetPhase::Auto | NetPhase::Connecting(_)) || (n.phase == NetPhase::Online && matches!(n.apple, Reach::Unknown | Reach::Checking)) {
            return;
        }

        // ---- the ways to connect
        ui.add_space(S2);
        w::caption(ui, "Cable");
        let wired: Vec<&Iface> = n.ifaces.iter().filter(|i| i.kind != IfKind::Wifi).collect();
        panel(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let linked = wired.iter().any(|i| i.carrier);
                w::icon_inline(ui, if linked { icon::PLUGS_CONNECTED } else { icon::PLUGS }, 22.0, TEXT_2);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let (t, s) = if wired.is_empty() {
                        ("No wired network adapter found", "Plug in a USB network adapter, or a phone with USB tethering switched on.")
                    } else if linked {
                        ("A cable is plugged in", "If your network hands out addresses, it is tried automatically. Otherwise enter the settings by hand.")
                    } else {
                        ("No cable is plugged in", "Plug one in and it is used at once. A phone with USB tethering switched on counts as a cable.")
                    };
                    w::text(ui, Type::BodyStrong, TEXT, t);
                    w::text(ui, Type::Small, TEXT_2, s);
                    if !wired.is_empty() {
                        ui.add_space(S2);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = S2;
                            if linked && w::button(ui, Btn::Secondary, "Try again", true).clicked() {
                                self.backend.send(Cmd::NetAuto);
                            }
                            if w::button(ui, Btn::Secondary, "Settings by hand", true).clicked() {
                                self.open_manual();
                            }
                        });
                    }
                });
            });
        });

        ui.add_space(S2);
        ui.horizontal(|ui| {
            w::caption(ui, "Wi-Fi");
            if n.wifi.scanning {
                w::spinner(ui, 12.0, TEXT_3);
            }
        });
        for gap in &n.wifi.gaps {
            self.wifi_gap(ui, gap, &n);
        }
        if let Some(e) = &n.wifi.error {
            w::banner(ui, Tone::Warn, "", e, |_| {});
        }
        if n.wifi.iface.is_none() {
            if n.wifi.gaps.is_empty() {
                panel(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        w::icon_inline(ui, icon::WIFI_SLASH, 22.0, TEXT_3);
                        w::text(ui, Type::Body, TEXT_2, "No Wi-Fi adapter was found in this PC.");
                    });
                });
            }
            return;
        }
        if n.wifi.nets.is_empty() {
            panel(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    if n.wifi.scanning || !n.wifi.scanned {
                        w::spinner(ui, 20.0, TEXT_2);
                        w::text(ui, Type::Body, TEXT_2, "Looking for networks");
                    } else {
                        w::icon_inline(ui, icon::WIFI_X, 22.0, TEXT_3);
                        w::text(ui, Type::Body, TEXT_2, "No Wi-Fi networks in range.");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if w::button(ui, Btn::Secondary, "Look again", true).clicked() {
                                self.backend.send(Cmd::WifiScan);
                            }
                        });
                    }
                });
            });
            return;
        }
        ui.spacing_mut().item_spacing.y = 6.0;
        for net in &n.wifi.nets {
            let usable = net.security != WifiSecurity::Enterprise;
            let joining = n.wifi.joining.as_deref() == Some(&net.ssid);
            let connected = n.wifi.connected.as_deref() == Some(&net.ssid) && n.active_kind() == Some(IfKind::Wifi);
            let (r, _) = w::card(ui, ("wifi", &net.ssid), &net.ssid, connected, usable && n.wifi.joining.is_none(), true, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    w::signal_bars(ui, net.signal);
                    w::text_nowrap(ui, Type::BodyStrong, TEXT, &net.ssid);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if joining {
                            w::spinner(ui, 16.0, TEXT);
                            w::text_nowrap(ui, Type::Small, TEXT_2, "Joining");
                        } else if connected {
                            w::icon_inline(ui, icon::CHECK, 16.0, TEXT);
                        } else {
                            match net.security {
                                WifiSecurity::Open => w::text_nowrap(ui, Type::Small, TEXT_3, "Open"),
                                WifiSecurity::Enterprise => w::text_nowrap(ui, Type::Small, TEXT_3, "Needs a company sign-in: not supported"),
                                _ => ui.label(""),
                            };
                            if !matches!(net.security, WifiSecurity::Open | WifiSecurity::Enterprise) {
                                w::icon_inline(ui, icon::LOCK_SIMPLE, 16.0, TEXT_3);
                            }
                        }
                    });
                });
            });
            if r.clicked() {
                if net.security == WifiSecurity::Open {
                    self.backend.send(Cmd::WifiJoin(net.clone(), String::new()));
                } else {
                    self.wifi_password.clear();
                    self.net_view = NetView::Password(net.clone());
                    self.focus_request = Some("Password");
                }
            }
        }
        ui.add_space(S1);
        ui.horizontal(|ui| {
            if w::button_icon(ui, Btn::Ghost, "Look again", Some(icon::ARROWS_CLOCKWISE), !n.wifi.scanning).clicked() {
                self.backend.send(Cmd::WifiScan);
            }
            if w::button(ui, Btn::Ghost, "Other network…", true).clicked() {
                self.hidden_ssid.clear();
                self.wifi_password.clear();
                self.net_view = NetView::Hidden;
                self.focus_request = Some("Network name");
            }
        });
    }

    fn wifi_gap(&mut self, ui: &mut Ui, gap: &WifiGap, n: &NetState) {
        match gap {
            WifiGap::NeedsB43Firmware { chip, legacy } => {
                let online = n.ready();
                let body = if online {
                    format!("The Wi-Fi chip in this PC ({chip}) needs firmware we're not allowed to include. It can be fetched from its maker's driver package now, over the connection you have.")
                } else {
                    format!("The Wi-Fi chip in this PC ({chip}) needs firmware we're not allowed to include. Connect a network cable, or tether a phone by USB, and we'll fetch it for you.")
                };
                w::banner(ui, Tone::Info, "This Wi-Fi chip needs a download first", &body, |ui| {
                    ui.add_space(S2);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        match &n.wifi.fetching {
                            Some(what) => {
                                w::spinner(ui, 18.0, TEXT);
                                w::text(ui, Type::Small, TEXT_2, what);
                            }
                            None => {
                                if w::button(ui, Btn::Secondary, "Fetch the firmware", online).clicked() {
                                    self.backend.send(Cmd::FetchB43(*legacy));
                                }
                            }
                        }
                    });
                });
            }
            WifiGap::NoDriver { chip } => {
                w::banner(ui, Tone::Info, "This Wi-Fi chip can't be used here", &format!("The Wi-Fi chip in this PC ({chip}) only works with its maker's own closed driver, which we may not include. Connect a network cable, or tether a phone by USB."), |_| {});
            }
            WifiGap::MissingFirmware { chip } => {
                w::banner(ui, Tone::Info, "This Wi-Fi chip can't be used here", &format!("The firmware for the Wi-Fi chip in this PC ({chip}) is not on this installer. Connect a network cable, or tether a phone by USB."), |_| {});
            }
        }
    }

    fn open_manual(&mut self) {
        let n = &self.snap.net;
        self.manual_iface = n.active.clone().or_else(|| n.ifaces.iter().find(|i| i.kind != IfKind::Wifi && i.carrier).map(|i| i.name.clone())).or_else(|| n.ifaces.first().map(|i| i.name.clone())).unwrap_or_default();
        if self.manual.address.is_empty() && !n.ip.address.is_empty() {
            self.manual = n.ip.clone();
        }
        self.manual_tried = false;
        self.net_view = NetView::Manual;
        self.focus_request = Some("IP address");
    }

    fn manual_errors(&self) -> [Option<&'static str>; 4] {
        let ip = |s: &str| s.trim().parse::<std::net::Ipv4Addr>().is_ok();
        let m = &self.manual;
        let mask_ok = match m.mask.trim().parse::<std::net::Ipv4Addr>() {
            Ok(a) => {
                let b = u32::from(a);
                b != 0 && b.leading_ones() + b.trailing_zeros() == 32
            }
            Err(_) => m.mask.trim().trim_start_matches('/').parse::<u8>().is_ok_and(|p| (1..=32).contains(&p)),
        };
        [
            (!ip(&m.address)).then_some("Four numbers with dots, for example 192.168.1.50"),
            (!mask_ok).then_some("For example 255.255.255.0"),
            (!ip(&m.gateway)).then_some("The address of your router, for example 192.168.1.1"),
            (!m.dns.trim().is_empty() && !m.dns.split([',', ' ']).filter(|s| !s.is_empty()).all(ip)).then_some("An address such as 1.1.1.1, or leave it empty to ask the router"),
        ]
    }

    fn network_manual(&mut self, ui: &mut Ui) {
        w::text(ui, Type::Body, TEXT_2, "For networks that don't hand out addresses by themselves. Your network's administrator, or your router's settings page, has these numbers.");
        let wired: Vec<Iface> = self.snap.net.ifaces.clone();
        if wired.len() > 1 {
            ui.add_space(S1);
            w::text_nowrap(ui, Type::SmallStrong, TEXT_2, "Use");
            ui.horizontal(|ui| {
                for i in &wired {
                    let label = match i.kind {
                        IfKind::Wifi => format!("Wi-Fi ({})", i.name),
                        IfKind::Tether => format!("Phone ({})", i.name),
                        IfKind::Wired => format!("Cable ({})", i.name),
                    };
                    let on = self.manual_iface == i.name;
                    if w::button(ui, if on { Btn::Secondary } else { Btn::Ghost }, &label, true).clicked() {
                        self.manual_iface = i.name.clone();
                    }
                }
            });
        }
        ui.add_space(S1);
        let e = if self.manual_tried { self.manual_errors() } else { [None; 4] };
        ui.spacing_mut().item_spacing.y = S4;
        let r = Field::new("IP address").hint("192.168.1.50").error(e[0]).show(ui, &mut self.manual.address);
        if self.take_focus("IP address") {
            r.request_focus();
        }
        Field::new("Subnet mask").hint("255.255.255.0").error(e[1]).show(ui, &mut self.manual.mask);
        Field::new("Router").hint("192.168.1.1").error(e[2]).show(ui, &mut self.manual.gateway);
        Field::new("DNS server").hint("Leave empty to use the router").error(e[3]).show(ui, &mut self.manual.dns);
    }

    pub(crate) fn apply_manual(&mut self) {
        self.manual_tried = true;
        if self.manual_errors().iter().any(Option::is_some) {
            return;
        }
        let mut ip = self.manual.clone();
        for f in [&mut ip.address, &mut ip.mask, &mut ip.gateway, &mut ip.dns] {
            *f = f.trim().to_string();
        }
        if ip.dns.is_empty() {
            ip.dns = ip.gateway.clone();
        }
        self.backend.send(Cmd::NetStatic(self.manual_iface.clone(), ip));
        self.net_view = NetView::Main;
        self.net_change = false;
    }

    fn network_password(&mut self, ui: &mut Ui, net: WifiNet) {
        panel(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                w::signal_bars(ui, net.signal);
                w::text_nowrap(ui, Type::BodyStrong, TEXT, &net.ssid);
            });
        });
        ui.add_space(S2);
        let n = &self.snap.net.wifi;
        let joining = n.joining.is_some();
        let err = n.error.clone();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = S2;
            let r = Field::new("Password").password(!self.wifi_show).error(err.as_deref()).help("The Wi-Fi password, as printed on the router or set by whoever runs the network.").show(ui, &mut self.wifi_password);
            if self.take_focus("Password") {
                r.request_focus();
            }
            ui.vertical(|ui| {
                ui.add_space(28.0);
                if w::icon_button(ui, if self.wifi_show { icon::EYE_SLASH } else { icon::EYE }, "Show password", true).clicked() {
                    self.wifi_show = !self.wifi_show;
                }
            });
        });
        ui.add_space(S2);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let ok = self.wifi_password.chars().count() >= if net.security == WifiSecurity::Wep { 5 } else { 8 };
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (w::button(ui, Btn::Primary, "Join", ok && !joining).clicked() || (enter && ok && !joining)) && !joining {
                self.backend.send(Cmd::WifiJoin(net.clone(), self.wifi_password.clone()));
            }
            if joining {
                w::spinner(ui, 18.0, TEXT);
                w::text(ui, Type::Small, TEXT_2, "Joining the network");
            }
        });
        // joined: back to the overview, which now shows the connection
        if self.snap.net.wifi.connected.as_deref() == Some(&net.ssid) && self.snap.net.phase == NetPhase::Online {
            self.wifi_password.clear();
            self.net_view = NetView::Main;
            self.net_change = false;
        }
    }

    fn network_hidden(&mut self, ui: &mut Ui) {
        w::text(ui, Type::Body, TEXT_2, "For a network that doesn't show its name. Type the name exactly, capitals included.");
        ui.spacing_mut().item_spacing.y = S4;
        let r = Field::new("Network name").show(ui, &mut self.hidden_ssid);
        if self.take_focus("Network name") {
            r.request_focus();
        }
        Field::new("Password").password(!self.wifi_show).help("Leave empty for a network without a password.").error(self.snap.net.wifi.error.as_deref()).show(ui, &mut self.wifi_password);
        let joining = self.snap.net.wifi.joining.is_some();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let ok = !self.hidden_ssid.trim().is_empty() && (self.wifi_password.is_empty() || self.wifi_password.chars().count() >= 8);
            if w::button(ui, Btn::Primary, "Join", ok && !joining).clicked() {
                let net = WifiNet { ssid: self.hidden_ssid.trim().to_string(), signal: 0, security: if self.wifi_password.is_empty() { WifiSecurity::Open } else { WifiSecurity::Psk } };
                self.backend.send(Cmd::WifiJoin(net, self.wifi_password.clone()));
            }
            if joining {
                w::spinner(ui, 18.0, TEXT);
                w::text(ui, Type::Small, TEXT_2, "Joining the network");
            }
        });
        if self.snap.net.wifi.connected.as_deref() == Some(self.hidden_ssid.trim()) && self.snap.net.phase == NetPhase::Online {
            self.net_view = NetView::Main;
            self.net_change = false;
        }
    }

    // ---- this PC -----------------------------------------------------------------------------------------
    /// Why macOS cannot be installed on this PC at all, if so.
    pub(crate) fn blocked(&self) -> Option<String> {
        let hw = &self.snap.hw;
        hw.items.iter().find(|i| matches!(i.item.as_str(), "cpu" | "firmware") && i.status == Support::Unsupported).map(|i| match i.item.as_str() {
            "cpu" => format!("Its processor ({}) can't run macOS 27: {}.", i.name, i.detail),
            _ => format!("It was not started in UEFI mode: {}.", i.detail),
        })
    }

    fn this_pc(&mut self, ui: &mut Ui) {
        let hw = self.snap.hw.clone();
        if hw.running || (!hw.done && hw.error.is_none()) {
            panel(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    w::spinner(ui, 22.0, TEXT);
                    w::text(ui, Type::Body, TEXT_2, "Looking at this PC's hardware");
                });
            });
            return;
        }
        if let Some(e) = &hw.error {
            w::banner(ui, Tone::Warn, "The hardware could not be checked", e, |ui| {
                ui.add_space(S2);
                if w::button(ui, Btn::Secondary, "Try again", true).clicked() {
                    self.backend.send(Cmd::HwCheck);
                }
            });
            return;
        }
        let rows: Vec<Row> = hw.items.iter().map(describe).collect();
        let bad: Vec<&Row> = rows.iter().filter(|r| r.status == Support::Unsupported).collect();
        let partial: Vec<&Row> = rows.iter().filter(|r| r.status == Support::Partial).collect();
        let unknown: Vec<&Row> = rows.iter().filter(|r| r.status == Support::Unknown).collect();
        let good: Vec<&Row> = rows.iter().filter(|r| r.status == Support::Supported).collect();

        if let Some(why) = self.blocked() {
            w::banner(ui, Tone::Bad, "macOS 27.3 can't be installed on this PC", &why, |_| {});
        } else if bad.is_empty() && partial.is_empty() && unknown.is_empty() {
            w::banner(ui, Tone::Ok, "Everything here is known to work", "", |_| {});
        } else {
            let mut miss: Vec<&str> = bad.iter().map(|r| r.short).collect();
            miss.dedup();
            let title = if miss.is_empty() { "macOS should run on this PC, with some limits".to_string() } else { format!("macOS should run on this PC, but without {}", join_words(&miss)) };
            w::banner(ui, Tone::Info, &title, "Nothing has been changed yet. If something you need is in the first list below, this is the moment to stop.", |_| {});
        }
        if hw.on_battery == Some(true) {
            w::banner(ui, Tone::Warn, "Plug in the power adapter", "The PC is running on its battery, and installing keeps the processor busy for a long while.", |_| {});
        }
        if hw.ram_mib > 0 && hw.ram_mib < 7_000 {
            w::banner(ui, Tone::Warn, "Not much memory", &format!("This PC has {} GB of memory. Installing works, but takes longer, and macOS itself will feel slow with less than 8 GB.", (hw.ram_mib as f64 / 1024.0).round()), |_| {});
        }
        let group = |ui: &mut Ui, title: &str, tone: Option<Tone>, rows: &[&Row]| {
            if rows.is_empty() {
                return;
            }
            ui.add_space(S2);
            w::caption(ui, title);
            panel(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                for (k, r) in rows.iter().enumerate() {
                    if k > 0 {
                        w::hline(ui);
                    }
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        let (ir, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                        w::glyph(ui, ir.center(), r.icon, 20.0, tone.map(Tone::color).unwrap_or(TEXT_2));
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            w::text(ui, Type::BodyStrong, TEXT, &r.title);
                            if !r.body.is_empty() {
                                w::text(ui, Type::Small, TEXT_2, &r.body);
                            }
                            if !r.device.is_empty() {
                                w::text(ui, Type::Small, TEXT_3, &r.device);
                            }
                        });
                    });
                }
            });
        };
        group(ui, "Won't work in macOS yet", Some(Tone::Bad), &bad);
        group(ui, "Works, with limits", Some(Tone::Warn), &partial);
        group(ui, "Not tried yet", None, &unknown);
        if !good.is_empty() {
            ui.add_space(S2);
            w::caption(ui, "Works");
            panel(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(18.0, 8.0);
                    for r in &good {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            w::icon_inline(ui, icon::CHECK, 15.0, OK);
                            w::text_nowrap(ui, Type::Body, TEXT, r.short_cap());
                        });
                    }
                });
            });
        }
        if !hw.limitations.is_empty() {
            ui.add_space(S2);
            w::caption(ui, "True of every PC for now");
            for l in &hw.limitations {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.add_space(2.0);
                    w::icon_inline(ui, icon::DOT_OUTLINE, 14.0, TEXT_3);
                    w::text(ui, Type::Small, TEXT_2, l.replace('`', ""));
                });
            }
        }
    }

    // ---- licence -----------------------------------------------------------------------------------------
    fn licence(&mut self, ui: &mut Ui) {
        match self.snap.licence.clone() {
            Licence::Idle | Licence::Loading => {
                panel(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        w::spinner(ui, 22.0, TEXT);
                        w::text(ui, Type::Body, TEXT_2, "Getting the licence from Apple");
                    });
                });
            }
            Licence::Failed(e) => {
                w::banner(ui, Tone::Warn, "The licence could not be fetched from Apple", &e, |ui| {
                    ui.add_space(S2);
                    ui.horizontal(|ui| {
                        if w::button(ui, Btn::Secondary, "Try again", true).clicked() {
                            self.backend.send(Cmd::LicenceFetch);
                        }
                        if w::button(ui, Btn::Ghost, "Network settings", true).clicked() {
                            self.go(Screen::Network);
                        }
                    });
                });
            }
            Licence::Ready { text, .. } => {
                let h = (ui.available_height() - 8.0).max(160.0);
                let width = ui.available_width();
                egui::Frame::NONE.fill(SURFACE).stroke(Stroke::new(1.0_f32, BORDER)).corner_radius(CornerRadius::same(R_CARD)).inner_margin(egui::Margin { left: 20, right: 8, top: 4, bottom: 4 }).show(ui, |ui| {
                    ui.set_width(width - 28.0);
                    ui.set_height(h - 8.0);
                    let out = egui::ScrollArea::vertical().id_salt("licence-text").auto_shrink([false, false]).show(ui, |ui| {
                        ui.set_width(ui.available_width() - 16.0);
                        ui.spacing_mut().item_spacing.y = 10.0;
                        ui.add_space(12.0);
                        for para in text.split('\n').map(str::trim).filter(|p| !p.is_empty()) {
                            // headings in Apple's text are short lines in capitals
                            let heading = para.len() < 80 && para.chars().any(char::is_alphabetic) && !para.chars().any(char::is_lowercase);
                            w::text(ui, if heading { Type::BodyStrong } else { Type::Small }, if heading { TEXT } else { TEXT_2 }, para);
                        }
                        ui.add_space(12.0);
                    });
                    // the keyboard reads it too
                    let (down, up, page_down, page_up, home, end) = ui.input(|i| (i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::PageDown) || i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::PageUp), i.key_pressed(egui::Key::Home), i.key_pressed(egui::Key::End)));
                    let mut st = out.state;
                    let max = (out.content_size.y - out.inner_rect.height()).max(0.0);
                    let page = out.inner_rect.height() - 40.0;
                    let before = st.offset.y;
                    st.offset.y += if down { 60.0 } else if up { -60.0 } else if page_down { page } else if page_up { -page } else { 0.0 };
                    if home {
                        st.offset.y = 0.0;
                    }
                    if end {
                        st.offset.y = max;
                    }
                    st.offset.y = st.offset.y.clamp(0.0, max);
                    if st.offset.y != before && self.dialog == Dialog::None {
                        st.store(ui.ctx(), out.id);
                        ui.ctx().request_repaint();
                    }
                });
            }
        }
    }

    // ---- disk --------------------------------------------------------------------------------------------
    fn disk(&mut self, ui: &mut Ui) {
        if !self.snap.disks_loaded {
            panel(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    w::spinner(ui, 22.0, TEXT);
                    w::text(ui, Type::Body, TEXT_2, "Looking for disks");
                });
            });
            return;
        }
        let disks = self.snap.disks.clone();
        let usable = disks.iter().filter(|d| d.refusal.is_none()).count();
        if disks.is_empty() {
            w::banner(ui, Tone::Warn, "No disk was found", "This PC shows no internal disk. If it has one, its controller may be set to a RAID mode in the firmware setup: switch it to AHCI and start again.", |ui| {
                ui.add_space(S2);
                if w::button(ui, Btn::Secondary, "Look again", true).clicked() {
                    self.backend.send(Cmd::Disks);
                }
            });
            return;
        }
        if usable == 0 {
            w::banner(ui, Tone::Warn, "None of these disks can take macOS", &format!("macOS needs an internal disk of at least {}. The reason is given with each disk.", human_size(DISK_MIN)), |ui| {
                ui.add_space(S2);
                if w::button(ui, Btn::Secondary, "Look again", true).clicked() {
                    self.backend.send(Cmd::Disks);
                }
            });
        } else if usable == 1 && self.disk_choice.is_none() {
            // with one candidate there is nothing to choose; erasing still takes the confirmation
            self.disk_choice = disks.iter().find(|d| d.refusal.is_none()).map(|d| d.id.clone());
        }
        ui.spacing_mut().item_spacing.y = S2;
        for d in &disks {
            let ok = d.refusal.is_none();
            let selected = self.disk_choice.as_deref() == Some(&d.id) && ok;
            let (r, _) = w::card(ui, ("disk", &d.id), &d.model, selected, ok, true, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    w::radio_dot(ui, selected, ok);
                    w::icon_inline(ui, if d.bus == Bus::Usb { icon::USB } else { icon::HARD_DRIVE }, 24.0, TEXT_2);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        w::text_nowrap(ui, Type::BodyStrong, TEXT, &d.model);
                        w::text_nowrap(ui, Type::Small, TEXT_2, format!("{} · {} · {}", human_size(d.size), bus_name(d), contents(d)));
                    });
                    if let Some(why) = &d.refusal {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            w::pill(ui, &refusal_text(why), TEXT_2, SURFACE_TOP);
                        });
                    }
                });
                disk_map(ui, d, selected);
            });
            if r.clicked() {
                self.disk_choice = Some(d.id.clone());
            }
        }
        if let Some(d) = self.chosen_disk() {
            if let Some(l) = layout_for(d.size) {
                ui.add_space(S1);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    w::icon_inline(ui, icon::INFO, 16.0, TEXT_3);
                    w::text(ui, Type::Small, TEXT_2, format!("macOS gets {} of this disk. The last {} is working space while installing and is left unused afterwards.", human_size(l.macos), human_size(l.scratch)));
                });
            }
        }
    }

    // ---- account -----------------------------------------------------------------------------------------
    fn account_errors(&self) -> [Option<String>; 4] {
        let name = self.full_name.trim().is_empty().then(|| "Enter your name.".to_string());
        let u = &self.user;
        let user = if u.is_empty() {
            Some("Enter an account name.".to_string())
        } else if !u.chars().next().is_some_and(|c| c.is_ascii_lowercase()) || !u.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-') {
            Some("Small letters and digits only, starting with a letter.".to_string())
        } else if u.len() > 31 {
            Some("At most 31 characters.".to_string())
        } else if ["root", "daemon", "nobody", "admin", "guest", "wheel", "staff"].contains(&u.as_str()) {
            Some(format!("\"{u}\" is taken by macOS itself."))
        } else {
            None
        };
        let pw = if self.password.chars().count() < 4 {
            Some("At least four characters.".to_string())
        } else if self.password.chars().any(|c| c.is_control()) {
            Some("That contains a character that can't be typed at the login window.".to_string())
        } else {
            None
        };
        let again = (self.password != self.password2).then(|| "The two passwords are not the same.".to_string());
        [name, user, pw, again]
    }

    pub(crate) fn submit_account(&mut self) {
        self.account_tried = true;
        if self.account_errors().iter().any(Option::is_some) {
            return;
        }
        if !self.account_sent {
            self.account_sent = true;
            self.backend.send(Cmd::InstallAccount(Account { full_name: self.full_name.trim().to_string(), user: self.user.clone(), password: self.password.clone(), keyboard: self.layout_id.clone() }));
        }
        self.go(Screen::Install);
    }

    fn account(&mut self, ui: &mut Ui) {
        // the download is already running: say so, quietly
        let i = &self.snap.install;
        if let Some(st) = i.stages.iter().find(|s| s.id == "download") {
            let (g, line) = match (st.state, i.phase) {
                (_, Phase::Failed) => (icon::WARNING, "The download has stopped. You can finish here; the next screen says what happened.".to_string()),
                (StageState::Done, _) => (icon::CHECK_CIRCLE, "macOS has been downloaded. Installation carries on as soon as you are done here.".to_string()),
                (StageState::Active, _) if st.total > 0 => (icon::CLOUD_ARROW_DOWN, format!("macOS is downloading in the meantime: {}", stage_detail(st))),
                _ => (icon::CLOUD_ARROW_DOWN, "The disk is being prepared and the download is starting in the meantime.".to_string()),
            };
            panel(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    w::icon_inline(ui, g, 18.0, TEXT_2);
                    w::text(ui, Type::Small, TEXT_2, line);
                });
                if st.state == StageState::Active && st.total > 0 {
                    w::progress(ui, Some(st.done as f32 / st.total as f32), 4.0, true);
                }
            });
            ui.add_space(S2);
        }
        let e = if self.account_tried { self.account_errors() } else { [None, None, None, (!self.password2.is_empty() && self.password != self.password2 && self.password2.len() >= self.password.len()).then(|| "The two passwords are not the same.".to_string())] };
        ui.spacing_mut().item_spacing.y = S4;
        let before = self.full_name.clone();
        let r = Field::new("Full name").hint("Ada Lovelace").error(e[0].as_deref()).show(ui, &mut self.full_name);
        if self.take_focus("Full name") {
            r.request_focus();
        }
        if self.full_name != before && !self.user_edited {
            self.user = suggest_user(&self.full_name);
        }
        let ub = self.user.clone();
        Field::new("Account name").hint("ada").error(e[1].as_deref()).help("The short name of your home folder. It can't be changed later.").show(ui, &mut self.user);
        if self.user != ub {
            self.user_edited = !self.user.is_empty();
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = S2;
            Field::new("Password").password(!self.show_password).error(e[2].as_deref()).show(ui, &mut self.password);
            ui.vertical(|ui| {
                ui.add_space(28.0);
                if w::icon_button(ui, if self.show_password { icon::EYE_SLASH } else { icon::EYE }, "Show password", true).clicked() {
                    self.show_password = !self.show_password;
                }
            });
        });
        Field::new("Password again").password(!self.show_password).error(e[3].as_deref()).show(ui, &mut self.password2);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            w::icon_inline(ui, icon::KEYBOARD, 16.0, TEXT_3);
            let name = crate::keymap::find(&self.layout_id).map(|l| l.name).unwrap_or("English (US)");
            w::text(ui, Type::Small, TEXT_2, format!("You are typing with the {name} layout."));
            if w::link(ui, "Change").clicked() {
                self.kb_filter.clear();
                self.dialog = Dialog::Keyboard;
            }
        });
    }

    // ---- install -----------------------------------------------------------------------------------------
    fn install(&mut self, ui: &mut Ui) {
        let i = self.snap.install.clone();
        match i.phase {
            Phase::Failed => {
                let f = i.failure.clone().unwrap_or_default();
                let stage = i.stages.iter().find(|s| s.state == StageState::Failed).map(|s| s.title).unwrap_or("the installation");
                let mut body = format!("It stopped while {}: {}", lower_first(stage), f.text);
                if !body.ends_with('.') {
                    body.push('.');
                }
                w::banner(ui, Tone::Bad, &plain_failure(&f), &body, |ui| {
                    if !f.hint.is_empty() {
                        ui.add_space(2.0);
                        w::text(ui, Type::Small, TEXT, upper_first(&f.hint));
                    }
                });
                w::text(ui, Type::Small, TEXT_2, if f.disk_erased { "The disk has been erased and has no system on it yet. \"Try again\" carries on from where it stopped; what was downloaded is kept." } else { "Nothing on the disk was changed." });
            }
            Phase::Stopped => {
                w::banner(ui, Tone::Warn, "You stopped the installation", "The disk was erased and has no system on it. To install, start this PC from the installer again.", |_| {});
            }
            _ => {
                // the one number that matters, and what is happening now
                let active = i.active();
                ui.horizontal(|ui| {
                    let line = match active {
                        Some(st) => st.title.to_string(),
                        None if i.waiting_for_account => "Waiting for your account details".to_string(),
                        None => "Starting".to_string(),
                    };
                    w::text_nowrap(ui, Type::Heading, TEXT, line);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let left = match i.eta {
                            Some(s) if i.eta_rough => format!("Usually {}", human_duration(s)),
                            Some(s) => format!("{} left", upper_first(&human_duration(s))),
                            None => String::new(),
                        };
                        w::text_nowrap(ui, Type::Body, TEXT_2, left);
                    });
                });
                w::progress(ui, Some(i.fraction), 8.0, true);
                ui.horizontal(|ui| {
                    w::text_nowrap(ui, Type::Small, TEXT_2, active.map(stage_detail).unwrap_or_default());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        w::text_nowrap(ui, Type::Small, TEXT_3, format!("{} so far", exact_duration(i.elapsed)));
                    });
                });
            }
        }
        ui.add_space(S2);
        if self.details {
            self.log_view(ui);
        } else {
            stage_list(ui, &i);
        }
    }

    fn log_view(&mut self, ui: &mut Ui) {
        let h = (ui.available_height() - 8.0).max(160.0);
        let width = ui.available_width();
        egui::Frame::NONE.fill(SURFACE).stroke(Stroke::new(1.0_f32, BORDER)).corner_radius(CornerRadius::same(R_CARD)).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(width - 28.0);
            ui.set_height(h - 20.0);
            let total = self.backend.state(|s| s.log.lines.len());
            let row_h = leading(Type::Mono);
            egui::ScrollArea::both().id_salt("log").auto_shrink([false, false]).stick_to_bottom(true).show_rows(ui, row_h, total, |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let lines: Vec<LogLine> = self.backend.state(|s| s.log.lines.range(range.start.min(s.log.lines.len())..range.end.min(s.log.lines.len())).cloned().collect());
                for l in lines {
                    let c = match l.level {
                        "error" => ACCENT_HI,
                        "warn" => WARN,
                        _ if l.source == Source::Installer => TEXT,
                        _ => TEXT_2,
                    };
                    let who = match l.source {
                        Source::Installer => "installer",
                        Source::Core => "core     ",
                        Source::Kernel => "kernel   ",
                    };
                    let (m, s) = ((l.t / 60.0) as u64, l.t % 60.0);
                    ui.add(egui::Label::new(egui::RichText::new(format!("{m:3}:{s:04.1}  {who}  {}", l.text.replace('\t', "  "))).font(font(Type::Mono)).color(c)).extend());
                }
            });
        });
    }

    // ---- done --------------------------------------------------------------------------------------------
    fn done(&mut self, ui: &mut Ui) {
        let i = self.snap.install.clone();
        let user = if i.user.is_empty() { self.user.clone() } else { i.user.clone() };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = S4;
            let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 28.0, tint(OK, 0.16));
            w::glyph(ui, r.center(), icon::CHECK, 28.0, OK);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(6.0);
                w::text(ui, Type::BodyStrong, TEXT, format!("It took {}.", exact_duration(i.elapsed)));
                if let Some(d) = &i.disk {
                    w::text(ui, Type::Small, TEXT_2, format!("macOS is on {} ({}).", d.model, human_size(d.size)));
                }
            });
        });
        ui.add_space(S3);
        w::caption(ui, "What happens next");
        panel(ui, |ui| {
            ui.spacing_mut().item_spacing.y = S3;
            let step = |ui: &mut Ui, n: &str, title: &str, body: &str| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    let (r, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 13.0, SURFACE_TOP);
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, n, font(Type::SmallStrong), TEXT);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        w::text(ui, Type::BodyStrong, TEXT, title);
                        w::text(ui, Type::Small, TEXT_2, body);
                    });
                });
            };
            step(ui, "1", "Restart, and take out the installer's USB stick", "Pull it out when the screen goes dark, so the PC starts from its own disk. If you started over the network, there is nothing to remove.");
            step(ui, "2", "Give the first start a few minutes", "macOS sets itself up the first time. The screen may stay on the progress bar for a while.");
            step(ui, "3", &format!("Sign in as {user}"), "Use the password you chose here. It is typed with the keyboard layout macOS starts with, which may differ from this one for symbols.");
        });
        let rows: Vec<Row> = self.snap.hw.items.iter().map(describe).filter(|r| r.status == Support::Unsupported).collect();
        if !rows.is_empty() {
            let mut miss: Vec<&str> = rows.iter().map(|r| r.short).collect();
            miss.dedup();
            ui.add_space(S1);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                w::icon_inline(ui, icon::INFO, 16.0, TEXT_3);
                w::text(ui, Type::Small, TEXT_2, format!("A reminder: {} won't work in macOS on this PC yet.", join_words(&miss)));
            });
        }
    }
}

// ---- helpers ---------------------------------------------------------------------------------------------

fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_lowercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn join_words(w: &[&str]) -> String {
    match w {
        [] => String::new(),
        [a] => a.to_string(),
        [a, b] => format!("{a} or {b}"),
        _ => format!("{} or {}", w[..w.len() - 1].join(", "), w[w.len() - 1]),
    }
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "3.2 of 10.1 GB · 84 MB/s", "312 of 1,072 programs".
pub fn stage_detail(st: &Stage) -> String {
    if st.total == 0 {
        return String::new();
    }
    match st.unit.as_str() {
        "bytes" => {
            let gb = |b: u64| b as f64 / 1e9;
            let amount = if st.total >= 1_000_000_000 { format!("{:.1} of {:.1} GB", gb(st.done), gb(st.total)) } else { format!("{:.0} of {:.0} MB", st.done as f64 / 1e6, st.total as f64 / 1e6) };
            match st.rate {
                Some(r) if st.state == StageState::Active && r > 0.0 => format!("{amount} · {:.0} MB a second", (r / 1e6).max(1.0)),
                _ => amount,
            }
        }
        "binaries" => format!("{} of {} programs", thousands(st.done), thousands(st.total)),
        unit => format!("{} of {} {unit}", thousands(st.done), thousands(st.total)),
    }
}

fn plain_failure(f: &Failure) -> String {
    match f.code.as_str() {
        "network" => "The connection to Apple was lost".into(),
        "license" => "Apple's licence changed while installing".into(),
        "space" | "disk" => "The disk ran out of room".into(),
        "prepare" | "prepare-check" => "The disk could not be used".into(),
        "write" => "macOS could not be written to the disk".into(),
        _ => "Something went wrong".into(),
    }
}

fn stage_list(ui: &mut Ui, i: &Install) {
    panel(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for st in &i.stages {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            let c = pos2(row.min.x + 11.0, row.center().y);
            let (tc, tt) = match st.state {
                StageState::Done => {
                    w::glyph(ui, c, icon::CHECK, 16.0, TEXT_2);
                    (TEXT_2, Type::Body)
                }
                StageState::Active => {
                    w::spinner_at(ui, c, 16.0, TEXT);
                    (TEXT, Type::BodyStrong)
                }
                StageState::Failed => {
                    w::glyph_fill(ui, c, icon::WARNING_OCTAGON, 16.0, ACCENT_HI);
                    (TEXT, Type::BodyStrong)
                }
                StageState::Pending => {
                    ui.painter().circle_filled(c, 2.5, BORDER_HI);
                    (TEXT_3, Type::Body)
                }
            };
            ui.painter().text(pos2(row.min.x + 34.0, row.center().y), egui::Align2::LEFT_CENTER, st.title, font(tt), tc);
            let right = match st.state {
                StageState::Done => exact_duration(st.secs),
                StageState::Active => {
                    let d = stage_detail(st);
                    if d.is_empty() { exact_duration(st.secs) } else { d }
                }
                StageState::Pending if st.left >= 1.0 => human_duration(st.left),
                _ => String::new(),
            };
            ui.painter().text(pos2(row.max.x, row.center().y), egui::Align2::RIGHT_CENTER, right, font(Type::Small), if st.state == StageState::Active { TEXT_2 } else { TEXT_3 });
        }
    });
}

fn suggest_user(full: &str) -> String {
    let first = full.split_whitespace().next().unwrap_or("");
    let mut u: String = first.chars().filter_map(|c| {
        let c = c.to_ascii_lowercase();
        match c {
            'a'..='z' | '0'..='9' => Some(c),
            'ä' | 'á' | 'à' | 'â' | 'å' | 'ã' => Some('a'),
            'ö' | 'ó' | 'ò' | 'ô' | 'ø' | 'õ' => Some('o'),
            'ü' | 'ú' | 'ù' | 'û' => Some('u'),
            'é' | 'è' | 'ê' | 'ë' => Some('e'),
            'í' | 'ì' | 'î' | 'ï' => Some('i'),
            'ñ' => Some('n'),
            'ç' => Some('c'),
            'ß' => Some('s'),
            _ => None,
        }
    }).collect();
    while u.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        u.remove(0);
    }
    u.truncate(31);
    u
}

pub fn bus_name(d: &Disk) -> &'static str {
    match (d.bus, d.rotational) {
        (Bus::Nvme, _) => "NVMe SSD",
        (Bus::Sata, true) => "hard disk",
        (Bus::Sata, false) => "SATA SSD",
        (Bus::Usb, _) => "USB",
        (Bus::Mmc, _) => "built-in flash",
        (Bus::Virtual, _) => "virtual disk",
        (Bus::Other, true) => "hard disk",
        (Bus::Other, false) => "disk",
    }
}

fn contents(d: &Disk) -> String {
    if !d.systems.is_empty() {
        return d.systems.join(" and ");
    }
    match d.parts.len() {
        0 if d.table.is_empty() => "empty".into(),
        0 => "no partitions".into(),
        1 => "1 partition".into(),
        n => format!("{n} partitions"),
    }
}

fn refusal_text(r: &Refusal) -> String {
    match r {
        Refusal::BootMedium => "This is the installer".into(),
        Refusal::External => "External drive".into(),
        Refusal::TooSmall { need } => format!("Too small: {} needed", human_size(*need)),
        Refusal::ReadOnly => "Write-protected".into(),
        Refusal::Sector(n) => format!("{n}-byte sectors are not supported"),
        Refusal::InUse => "In use".into(),
        Refusal::NoSerial => "Can't be told apart safely".into(),
    }
}

fn part_label(p: &Part) -> String {
    let what = if !p.label.is_empty() && !p.fs.is_empty() {
        format!("{} ({})", p.label, p.fs)
    } else if !p.fs.is_empty() {
        format!("{} ({})", if p.kind.is_empty() { "Partition" } else { &p.kind }, p.fs)
    } else if !p.kind.is_empty() {
        p.kind.clone()
    } else {
        format!("Partition {}", p.number)
    };
    format!("{what}, {}", human_size(p.size))
}

/// What erasing this disk destroys, in the user's terms.
pub fn what_is_lost(d: &Disk) -> Vec<String> {
    let mut v: Vec<String> = d.systems.iter().map(|s| format!("{s} and everything stored in it")).collect();
    let mut parts: Vec<&Part> = d.parts.iter().collect();
    parts.sort_by(|a, b| b.size.cmp(&a.size));
    for p in parts.iter().take(5) {
        v.push(part_label(p));
    }
    if parts.len() > 5 {
        v.push(format!("{} more partitions", parts.len() - 5));
    }
    v
}

/// The disk as a bar: each partition a piece in proportion, free space left dark.
fn disk_map(ui: &mut Ui, d: &Disk, legend: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(5), SURFACE_TOP);
    let scale = rect.width() / d.size.max(1) as f32;
    let clip = ui.painter().with_clip_rect(rect);
    for (k, p) in d.parts.iter().enumerate() {
        let x0 = rect.min.x + p.start as f32 * scale;
        let wd = (p.size as f32 * scale).max(3.0);
        let seg = Rect::from_min_max(pos2(x0, rect.min.y), pos2((x0 + wd - 1.5).max(x0 + 1.5), rect.max.y));
        clip.rect_filled(seg, CornerRadius::same(2), PARTS[k % PARTS.len()]);
    }
    if !legend || d.parts.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        for (k, p) in d.parts.iter().enumerate() {
            // a square and its words are measured as one piece, so a line never breaks between them
            let label = part_label(p);
            let galley = ui.painter().layout_no_wrap(label, font(Type::Small), TEXT_2);
            let (r, _) = ui.allocate_exact_size(vec2(16.0 + galley.size().x + 10.0, 18.0), Sense::hover());
            let sq = Rect::from_min_size(pos2(r.min.x, r.center().y - 5.0), vec2(10.0, 10.0));
            ui.painter().rect_filled(sq, CornerRadius::same(3), PARTS[k % PARTS.len()]);
            ui.painter().galley(pos2(r.min.x + 16.0, r.center().y - galley.size().y / 2.0), galley, TEXT_2);
        }
    });
}

// ---- the hardware check in plain words -----------------------------------------------------------------------

pub struct Row {
    pub status: Support,
    pub icon: &'static str,
    /// one or two words for a list ("Wi-Fi")
    pub short: &'static str,
    pub title: String,
    pub body: String,
    pub device: String,
}

impl Row {
    fn short_cap(&self) -> String {
        upper_first(self.short)
    }
}

fn vendor(name: &str) -> &'static str {
    let id = name.rsplit('[').next().unwrap_or(name).trim_end_matches(']');
    match id.split(':').next().unwrap_or("") {
        "8086" => "Intel",
        "10ec" => "Realtek",
        "14e4" => "Broadcom",
        "168c" | "17cb" => "Qualcomm Atheros",
        "14c3" => "MediaTek",
        "1022" => "AMD",
        "1002" => "AMD Radeon",
        "10de" => "NVIDIA",
        "144d" => "Samsung",
        "15b7" | "1b96" => "Western Digital",
        "1c5c" => "SK hynix",
        "c0a9" | "1344" => "Micron",
        "1e0f" => "Kioxia",
        "2646" => "Kingston",
        "1987" => "Phison",
        "126f" => "Silicon Motion",
        "1b21" => "ASMedia",
        "1af4" => "virtual (VirtIO)",
        "1234" | "1b36" => "virtual (QEMU)",
        "15ad" => "virtual (VMware)",
        "1969" | "1cc1" => "Atheros",
        "11ab" | "1b4b" => "Marvell",
        "1d6a" => "Aquantia",
        _ => "",
    }
}

/// One line of the core's check, said the way a person would.
pub fn describe(i: &CheckItem) -> Row {
    let v = vendor(&i.name);
    let wifi = i.item == "network" && (i.detail.to_lowercase().contains("wi-fi") || i.detail.to_lowercase().contains("wifi") || i.name.to_lowercase().contains("wireless"));
    let device = if matches!(i.item.as_str(), "cpu" | "ram" | "firmware" | "secure-boot") { String::new() } else if v.is_empty() { format!("Device {}", i.name) } else { format!("{v} ({})", i.name) };
    let detail = upper_first(i.detail.trim_end_matches('.'));
    let (icon, short, title): (&'static str, &'static str, String) = match (i.item.as_str(), i.status) {
        ("cpu", Support::Supported) => (icon::CPU, "processor", "Processor".into()),
        ("cpu", Support::Unsupported) => (icon::CPU, "the processor", "The processor can't run macOS 27".into()),
        ("cpu", _) => (icon::CPU, "processor", "The processor may work".into()),
        ("ram", Support::Supported) => (icon::MEMORY, "memory", "Memory".into()),
        ("ram", _) => (icon::MEMORY, "memory", "Little memory".into()),
        ("firmware", _) => (icon::CIRCUITRY, "firmware", "Firmware".into()),
        ("secure-boot", Support::Supported) => (icon::SHIELD_CHECK, "Secure Boot setting", "Secure Boot is off".into()),
        ("secure-boot", _) => (icon::SHIELD_WARNING, "Secure Boot", "Secure Boot must be switched off".into()),
        ("storage", Support::Supported) => (icon::HARD_DRIVES, "disk controller", "Disk controller".into()),
        ("storage", Support::Unsupported) => (icon::HARD_DRIVES, "this disk controller", "A disk controller macOS can't use".into()),
        ("storage", _) => (icon::HARD_DRIVES, "disk controller", "Disk controller".into()),
        ("network", Support::Supported) if wifi => (icon::WIFI_HIGH, "Wi-Fi", "Wi-Fi".into()),
        ("network", _) if wifi => (icon::WIFI_SLASH, "Wi-Fi", "Wi-Fi won't work in macOS yet".into()),
        ("network", Support::Supported) => (icon::PLUGS_CONNECTED, "wired network", "Wired network".into()),
        ("network", _) => (icon::PLUGS, "the wired network", "The wired network adapter has no macOS driver yet".into()),
        ("gpu", Support::Supported) => (icon::MONITOR, "graphics", "Graphics".into()),
        ("gpu", Support::Unsupported) => (icon::MONITOR, "this graphics card", "This graphics card won't work".into()),
        ("gpu", _) => (icon::MONITOR, "graphics", "Graphics work, but slowly".into()),
        ("audio", Support::Supported) => (icon::SPEAKER_HIGH, "sound", "Sound".into()),
        ("audio", _) => (icon::SPEAKER_SLASH, "sound", "No sound yet".into()),
        ("usb", Support::Supported) => (icon::USB, "USB", "USB".into()),
        ("usb", _) => (icon::USB, "USB", "USB works, with limits".into()),
        _ => (icon::CIRCUITRY, "a device", upper_first(&i.item)),
    };
    let body = match (i.item.as_str(), i.status, wifi) {
        ("network", Support::Unsupported | Support::Unknown, true) => "macOS has no driver for this Wi-Fi chip. Plan on a network cable, or a USB network adapter that macOS supports.".to_string(),
        ("network", Support::Unsupported | Support::Unknown, false) => "macOS will have no wired network on this PC until a driver exists.".to_string(),
        ("audio", Support::Unsupported, _) => "macOS will be silent on this PC for now.".to_string(),
        ("gpu", Support::Partial, _) => "The screen works at full resolution, without graphics acceleration: animations and video are slow.".to_string(),
        ("cpu" | "ram", _, _) if !detail.is_empty() => format!("{}. {detail}.", i.name),
        ("cpu" | "ram", _, _) => i.name.clone(),
        _ => if detail.is_empty() { String::new() } else { format!("{detail}.") },
    };
    Row { status: i.status, icon, short, title, body, device }
}
