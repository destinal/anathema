//! What the installer knows at any moment. The backend threads write it, the UI reads it once per frame, and the
//! debug port serialises it: one state, three readers.

use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Arc;

/// What the drive screen calls a drive that an installation was started on and never finished.
pub const UNFINISHED: &str = "An unfinished Anathema installation";
pub const MACOS: &str = "macOS 27.3";
/// Apple's build the core pins.
pub const BUILD: &str = "26C62";
pub const GIB: u64 = 1 << 30;
pub const MIB: u64 = 1 << 20;

// ---- network ---------------------------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum IfKind {
    Wired,
    Wifi,
    /// a phone sharing its connection over USB
    Tether,
}

#[derive(Clone, Debug, Serialize)]
pub struct Iface {
    pub name: String,
    pub kind: IfKind,
    /// A cable is plugged in (wired) or the adapter is associated (Wi-Fi).
    pub carrier: bool,
    pub driver: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum WifiSecurity {
    Open,
    Wep,
    Psk,
    Sae,
    /// 802.1X: needs a user name and certificates, which the installer does not ask for
    Enterprise,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WifiNet {
    pub ssid: String,
    /// 0 to 100
    pub signal: u8,
    pub security: WifiSecurity,
}

/// A Wi-Fi chip that is there but cannot work in the installer, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum WifiGap {
    /// b43/b43legacy: the driver is here, its firmware may not be shipped; it can be fetched on this PC
    NeedsB43Firmware { chip: String, legacy: bool },
    /// only Broadcom's closed driver supports it
    NoDriver { chip: String },
    /// the driver loaded but its firmware file is not in the image
    MissingFirmware { chip: String },
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct WifiState {
    pub iface: Option<String>,
    pub scanning: bool,
    pub scanned: bool,
    pub nets: Vec<WifiNet>,
    pub joining: Option<String>,
    pub connected: Option<String>,
    pub error: Option<String>,
    pub gaps: Vec<WifiGap>,
    /// fetching b43 firmware: what it is doing now
    pub fetching: Option<String>,
    /// whether the files most Wi-Fi adapters need to start are there
    pub pack: WifiPack,
}

/// The Wi-Fi firmware lives in a pack on the installer's USB drive, not in the program that starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum WifiPack {
    #[default]
    Present,
    /// started from a USB drive that should carry it, and it was not found there
    Missing,
    /// started over the network, which does not carry it (and has a cable)
    NotCarried,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Reach {
    Unknown,
    Checking,
    Ok,
    /// the PC has an address but names cannot be looked up
    Dns,
    /// names resolve but Apple's servers do not answer (a firewall, a sign-in page, no route)
    Blocked,
    /// the connection is refused as untrusted: nearly always the PC's clock
    Clock,
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum NetPhase {
    /// looking at what is there, trying the cable on its own
    Auto,
    /// nothing works yet: the wizard is needed
    Offline,
    /// an address is being obtained on this interface
    Connecting(String),
    Online,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Ipv4 {
    pub address: String,
    pub mask: String,
    pub gateway: String,
    pub dns: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct NetState {
    pub phase: NetPhase,
    pub ifaces: Vec<Iface>,
    /// the interface in use, with its settings
    pub active: Option<String>,
    pub ip: Ipv4,
    pub manual: bool,
    pub apple: Reach,
    /// why the last attempt failed, in plain words
    pub problem: Option<String>,
    pub wifi: WifiState,
}

impl Default for NetState {
    fn default() -> Self {
        NetState { phase: NetPhase::Auto, ifaces: vec![], active: None, ip: Ipv4::default(), manual: false, apple: Reach::Unknown, problem: None, wifi: WifiState::default() }
    }
}

impl NetState {
    pub fn ready(&self) -> bool {
        self.phase == NetPhase::Online && self.apple == Reach::Ok
    }
    /// How this PC is connected, in the words the menu bar and the network screen use: "by Ethernet" (a USB
    /// network adapter is Ethernet too), "by Wi-Fi", or "via …" for a phone or another device sharing its
    /// connection over USB, named when its kind is known.
    pub fn connection_words(&self) -> &'static str {
        let active = self.active.as_ref().and_then(|a| self.ifaces.iter().find(|i| &i.name == a));
        match active.map(|i| (i.kind, i.driver.as_str())) {
            Some((IfKind::Wifi, _)) => "by Wi-Fi",
            Some((IfKind::Tether, "ipheth")) => "via iPhone tethering",
            Some((IfKind::Tether, "rndis_host")) => "via Android tethering",
            Some((IfKind::Tether, _)) => "via tethered device",
            _ => "by Ethernet",
        }
    }
    pub fn active_kind(&self) -> Option<IfKind> {
        let a = self.active.as_ref()?;
        self.ifaces.iter().find(|i| &i.name == a).map(|i| i.kind)
    }
}

// ---- this PC ---------------------------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum Support {
    Supported,
    Partial,
    Unsupported,
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct CheckItem {
    pub item: String,
    pub name: String,
    pub status: Support,
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct HwCheck {
    pub running: bool,
    pub done: bool,
    pub items: Vec<CheckItem>,
    pub limitations: Vec<String>,
    pub error: Option<String>,
    pub ram_mib: u64,
    pub cpus: usize,
    pub on_battery: Option<bool>,
    /// the processor as the kernel's model table sees it (CPUID family and model), for a report
    pub cpu_family: Option<u32>,
    pub cpu_model: Option<u32>,
    /// what "Check this PC" warned about when the person chose to go on all the same
    pub continued_despite: Vec<String>,
}

// ---- licence ---------------------------------------------------------------------------------------------
#[derive(Clone, Debug, Serialize)]
pub enum Licence {
    Idle,
    Loading,
    Ready {
        #[serde(skip)]
        text: Arc<str>,
        sha256: String,
    },
    Failed(String),
}

// ---- disks -----------------------------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum Bus {
    Nvme,
    Sata,
    Usb,
    Mmc,
    Virtual,
    Other,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Part {
    pub number: u32,
    pub start: u64,
    pub size: u64,
    /// what the partition table says it is ("EFI system", "Microsoft basic data")
    pub kind: String,
    pub name: String,
    /// what is actually found in it ("NTFS", "ext4", "APFS"), if recognised
    pub fs: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Refusal {
    BootMedium,
    External,
    TooSmall { need: u64 },
    ReadOnly,
    Sector(u32),
    InUse,
    NoSerial,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Disk {
    /// the kernel's name: stable while the disk stays plugged in
    pub id: String,
    pub model: String,
    pub serial: String,
    pub size: u64,
    pub bus: Bus,
    pub rotational: bool,
    pub table: String,
    pub parts: Vec<Part>,
    /// systems recognised on it, friendliest first ("Windows", "Ubuntu")
    pub systems: Vec<String>,
    pub refusal: Option<Refusal>,
    /// changes when the disk is unplugged and another takes its name
    pub generation: String,
}

impl Disk {
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.systems.is_empty()
    }
    /// Who made it, when the model says so in a way we know ("Samsung SSD 970 EVO" does, "QEMU HARDDISK" does not).
    pub fn maker(&self) -> Option<&'static str> {
        const MAKERS: [(&str, &str); 44] = [
            ("samsung", "Samsung"), ("sandisk", "SanDisk"), ("wdc", "Western Digital"), ("wd ", "Western Digital"), ("wd_", "Western Digital"),
            ("western digital", "Western Digital"), ("crucial", "Crucial"), ("kingston", "Kingston"), ("intel", "Intel"), ("toshiba", "Toshiba"),
            ("kioxia", "Kioxia"), ("seagate", "Seagate"), ("hitachi", "Hitachi"), ("hgst", "HGST"), ("micron", "Micron"), ("sk hynix", "SK hynix"),
            ("skhynix", "SK hynix"), ("hynix", "SK hynix"), ("adata", "ADATA"), ("sabrent", "Sabrent"), ("corsair", "Corsair"), ("pny", "PNY"),
            ("lexar", "Lexar"), ("transcend", "Transcend"), ("apple", "Apple"), ("lite-on", "Lite-On"), ("liteon", "Lite-On"), ("patriot", "Patriot"),
            ("teamgroup", "Team"), ("sony", "Sony"), ("verbatim", "Verbatim"), ("plextor", "Plextor"), ("ocz", "OCZ"), ("mushkin", "Mushkin"),
            ("gigabyte", "Gigabyte"), ("silicon power", "Silicon Power"), ("netac", "Netac"), ("maxtor", "Maxtor"), ("fujitsu", "Fujitsu"),
            ("phison", "Phison"), ("solidigm", "Solidigm"), ("lenovo", "Lenovo"), ("dell", "Dell"), ("hp ", "HP"),
        ];
        let m = self.model.trim().to_lowercase();
        if let Some((_, name)) = MAKERS.iter().find(|(k, _)| m.starts_with(k) || m.replace('-', " ").starts_with(k)) {
            return Some(name);
        }
        // model numbers that are a maker's own scheme: ST2000DM008 (Seagate), CT1000MX500SSD1 (Crucial), MTFD… (Micron)
        let digit_after = |pre: &str| m.strip_prefix(pre).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
        if digit_after("st") {
            Some("Seagate")
        } else if digit_after("ct") {
            Some("Crucial")
        } else if m.starts_with("mtfd") {
            Some("Micron")
        } else if m.starts_with("hfs") || m.starts_with("hfm") {
            Some("SK hynix")
        } else {
            None
        }
    }
    /// What a person calls it: "500 GB Samsung drive". The model string is for the small print.
    pub fn friendly(&self) -> String {
        let kind = if self.bus == Bus::Usb { "USB drive" } else { "drive" };
        match self.maker() {
            Some(m) => format!("{} {m} {kind}", human_size(self.size)),
            None => format!("{} {kind}", human_size(self.size)),
        }
    }
    /// The same physical disk as `other`, as far as the kernel can tell.
    pub fn same_as(&self, other: &Disk) -> bool {
        self.id == other.id && self.serial == other.serial && self.size == other.size && self.model == other.model && self.generation == other.generation
    }
}

/// Sizes of what the installer puts on the target (tools/m27/online/installer.py measured them).
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Layout {
    pub esp: u64,
    pub macos: u64,
    pub scratch: u64,
}

pub const ESP_SIZE: u64 = 200 * MIB;
pub const MACOS_MIN: u64 = 40 * GIB;
pub const MACOS_MAX: u64 = 512 * GIB;
/// The build area. With the core writing the volume straight onto its partition, main's engine peaked at 52.4 GiB
/// (the e2e of #351, 2026-12-19); 64 GiB leaves 18 % for the file system's own needs and room to be wrong, and a
/// drive sold as 120 GB still fits. (An engine with the later fast-install commits peaked at 39.6 GiB.)
pub const SCRATCH_SIZE: u64 = 64 * GIB;
pub const DISK_MIN: u64 = ESP_SIZE + MACOS_MIN + SCRATCH_SIZE + 2 * GIB;

/// The most macOS can get on a drive of this size: everything but the boot partition and the build area.
pub fn macos_room(disk_size: u64) -> Option<u64> {
    if disk_size < DISK_MIN {
        return None;
    }
    Some(((disk_size - ESP_SIZE - SCRATCH_SIZE - 4 * MIB) / GIB * GIB).min(MACOS_MAX))
}

/// What macOS gets when the user does not say: about half of what fits, never under 64 GiB (when that fits) and
/// never over 256 GiB, so a second system has room on a large drive and macOS has room on a small one.
pub fn macos_default(disk_size: u64) -> Option<u64> {
    let room = macos_room(disk_size)?;
    Some((room / 2 / GIB * GIB).clamp((64 * GIB).min(room), (256 * GIB).min(room)))
}

/// The layout with macOS at `macos` bytes (the default when None). The build area is whatever is left behind it.
pub fn layout_with(disk_size: u64, macos: Option<u64>) -> Option<Layout> {
    let room = macos_room(disk_size)?;
    let macos = macos.or_else(|| macos_default(disk_size))? / GIB * GIB;
    if macos < MACOS_MIN || macos > room {
        return None;
    }
    Some(Layout { esp: ESP_SIZE, macos, scratch: disk_size - ESP_SIZE - macos - 4 * MIB })
}

pub fn layout_for(disk_size: u64) -> Option<Layout> {
    layout_with(disk_size, None)
}

// ---- the translator --------------------------------------------------------------------------------------
/// How Apple's arm64 programs are turned into x86-64 ones. The fast backend (Cranelift) takes about ten minutes
/// for a system; the old one (C through clang) takes hours, so falling back to it unnoticed must not happen.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Translator {
    /// "cranelift" or "c"; empty before the self-test has run
    pub backend: String,
    /// who makes the glue: "cranelift" (no compiler needed) or "clang"
    pub glue: String,
    /// the backends the image's m27aot has
    pub available: Vec<String>,
    /// the C compiler the image carries, if any
    pub clang: Option<String>,
    /// what the core reported when the build started (must agree)
    pub confirmed: bool,
    pub problem: Option<String>,
}

// ---- versions: what someone reads out when reporting a bug ------------------------------------------------------
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Versions {
    /// the Anathema release this installs, from the core bundle's own description ("beta1")
    pub release: String,
    /// the bundle the kexts, the loader and the companion app were taken from ("v6.3")
    pub bundle: String,
    /// the commit the engine (anathema-core and the translator) was built from: this checkout, not the bundle
    pub engine_commit: String,
    /// what that commit holds beyond main ("main 8714498c + #342 #347 …"), from image/engine.txt
    pub engine_contains: String,
    /// this program: its version, the commit it was built from, and when
    pub installer: String,
    pub installer_commit: String,
    pub built: String,
    pub macos: String,
    pub macos_build: String,
    /// the boot image's id (empty on a desktop)
    pub image_id: String,
    /// started in safe mode (the S key at start-up, or the safe-mode file)
    pub safe_mode: bool,
}

impl Versions {
    /// For the log and the debug port: "Anathema beta1 (engine 8bfd9b3a), macOS 27.3 (26C62)"
    pub fn line(&self) -> String {
        format!("Anathema {} (engine {}), {} ({})", self.release, self.engine_short(), self.macos, self.macos_build)
    }
    /// For the screens: no commit ids outside the About window.
    pub fn plain_line(&self) -> String {
        format!("Anathema {}, {} ({})", self.release_words(), self.macos, self.macos_build)
    }
    /// "beta1" as people write it: "beta 1".
    pub fn release_words(&self) -> String {
        match self.release.find(|c: char| c.is_ascii_digit()) {
            Some(i) if i > 0 && !self.release[..i].ends_with(' ') => format!("{} {}", &self.release[..i], &self.release[i..]),
            _ => self.release.clone(),
        }
    }
    pub fn engine_short(&self) -> &str {
        let c = self.engine_commit.split('+').next().unwrap_or_default();
        if c.len() > 8 && c.bytes().all(|b| b.is_ascii_hexdigit()) { &c[..8] } else { &self.engine_commit }
    }
    /// The parts every platform knows: this program and the macOS it installs.
    pub fn of_this_program() -> Versions {
        Versions {
            installer: env!("CARGO_PKG_VERSION").to_string(),
            installer_commit: option_env!("ANATHEMA_INSTALLER_COMMIT").unwrap_or("not recorded").to_string(),
            built: option_env!("ANATHEMA_BUILD_DATE").unwrap_or("a development build").to_string(),
            macos: MACOS.to_string(),
            macos_build: BUILD.to_string(),
            ..Versions::default()
        }
    }
}

// ---- account ---------------------------------------------------------------------------------------------
#[derive(Clone, Debug, Default)]
pub struct Account {
    pub full_name: String,
    pub user: String,
    pub password: String,
    pub keyboard: String,
}

// ---- installation ----------------------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum StageState {
    Pending,
    Active,
    Done,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
pub struct Stage {
    pub id: &'static str,
    /// what it is doing, for the list ("Downloading macOS")
    pub title: &'static str,
    pub state: StageState,
    pub done: u64,
    pub total: u64,
    pub unit: String,
    /// units per second, smoothed; None until measured
    pub rate: Option<f64>,
    /// seconds it has run (or ran)
    pub secs: f64,
    /// seconds it is still expected to take
    pub left: f64,
    pub note: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum Phase {
    Idle,
    Running,
    Done,
    Failed,
    Stopped,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Failure {
    pub stage: String,
    pub code: String,
    pub text: String,
    pub hint: String,
    /// the disk had already been erased when it happened
    pub disk_erased: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Install {
    pub phase: Phase,
    pub stages: Vec<Stage>,
    pub elapsed: f64,
    /// seconds left over all stages; None before anything is known
    pub eta: Option<f64>,
    /// true while the estimate rests on typical numbers rather than this PC's
    pub eta_rough: bool,
    pub fraction: f32,
    /// the download is done (or far enough) and the account is still missing
    pub waiting_for_account: bool,
    pub failure: Option<Failure>,
    pub disk: Option<Disk>,
    pub user: String,
    pub peak_ram_mib: u64,
    pub peak_scratch_mib: u64,
    /// what the installer is doing about heat (full speed when nothing)
    pub cooling: crate::cooling::Cooling,
    /// the reading nearest its limit, for the debug port
    pub hottest: Option<crate::cooling::Reading>,
}

impl Default for Install {
    fn default() -> Self {
        Install { phase: Phase::Idle, stages: vec![], elapsed: 0.0, eta: None, eta_rough: true, fraction: 0.0, waiting_for_account: false, failure: None, disk: None, user: String::new(), peak_ram_mib: 0, peak_scratch_mib: 0, cooling: crate::cooling::Cooling::default(), hottest: None }
    }
}

impl Install {
    pub fn active(&self) -> Option<&Stage> {
        self.stages.iter().find(|s| s.state == StageState::Active)
    }
}

// ---- log -------------------------------------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum Source {
    Installer,
    Core,
    Kernel,
}

#[derive(Clone, Debug, Serialize)]
pub struct LogLine {
    pub seq: u64,
    /// seconds since the installer started
    pub t: f64,
    pub source: Source,
    pub level: &'static str,
    pub text: String,
}

#[derive(Default)]
pub struct Log {
    pub lines: VecDeque<LogLine>,
    pub next: u64,
}

impl Log {
    pub const KEEP: usize = 20_000;
    pub fn push(&mut self, t: f64, source: Source, level: &'static str, text: impl Into<String>) {
        let text = text.into();
        if self.lines.len() >= Self::KEEP {
            self.lines.pop_front();
        }
        self.lines.push_back(LogLine { seq: self.next, t, source, level, text });
        self.next += 1;
    }
}

// ---- everything ------------------------------------------------------------------------------------------
pub struct State {
    pub net: NetState,
    pub hw: HwCheck,
    pub licence: Licence,
    pub disks: Vec<Disk>,
    pub disks_loaded: bool,
    pub install: Install,
    pub translator: Translator,
    pub versions: Versions,
    pub log: Log,
    /// raw events of the core, as the debug port relays them
    pub events: VecDeque<(u64, String)>,
    pub next_event: u64,
}

impl Default for State {
    fn default() -> Self {
        State { net: NetState::default(), hw: HwCheck::default(), licence: Licence::Idle, disks: vec![], disks_loaded: false, install: Install::default(), translator: Translator::default(), versions: Versions::default(), log: Log::default(), events: VecDeque::new(), next_event: 0 }
    }
}

/// The smallest drive that takes this installation, as a size drives are sold in ("128 GB").
pub fn smallest_drive_gb() -> u64 {
    const SOLD: [u64; 9] = [32, 64, 120, 128, 240, 250, 256, 480, 500];
    // a drive sold as N GB holds a little less than N * 10^9 bytes once it is formatted; 2 % covers that
    SOLD.iter().copied().find(|gb| gb * 1_000_000_000 * 98 / 100 >= DISK_MIN).unwrap_or(512)
}

pub fn human_size(bytes: u64) -> String {
    // disks are sold in decimal units, so that is what people recognise ("500 GB")
    let b = bytes as f64;
    if b >= 0.95e12 {
        format!("{:.1} TB", b / 1e12).replace(".0 ", " ")
    } else if b >= 0.95e9 {
        format!("{:.0} GB", b / 1e9)
    } else if b >= 0.95e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} KB", (b / 1e3).max(1.0))
    }
}

/// "about 40 minutes", "about 1 hour 10 minutes", "less than a minute": never falsely exact.
pub fn human_duration(secs: f64) -> String {
    let s = secs.max(0.0);
    if s < 50.0 {
        return "less than a minute".into();
    }
    let mins = (s / 60.0).round() as u64;
    let mins = if mins > 20 { (mins + 2) / 5 * 5 } else { mins.max(1) };
    let (h, m) = (mins / 60, mins % 60);
    let hours = |h| if h == 1 { "1 hour".to_string() } else { format!("{h} hours") };
    let minutes = |m| if m == 1 { "1 minute".to_string() } else { format!("{m} minutes") };
    match (h, m) {
        (0, m) => format!("about {}", minutes(m)),
        (h, 0) => format!("about {}", hours(h)),
        (h, m) => format!("about {} {}", hours(h), minutes(m)),
    }
}

/// "3 min 20 s" for something that has happened.
pub fn exact_duration(secs: f64) -> String {
    let s = secs.round() as u64;
    match (s / 3600, s % 3600 / 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s:02} s"),
        (h, m, _) => format!("{h} h {m:02} min"),
    }
}

#[cfg(test)]
mod size_tests {
    use super::*;

    /// The numbers the user is told: a drive sold as 120 GB (120,034,123,776 bytes is the usual one) is enough, and
    /// the build area holds main's measured peak with room to spare.
    #[test]
    fn a_120_gb_drive_is_enough_and_the_build_area_has_a_margin() {
        assert_eq!(smallest_drive_gb(), 120);
        assert!(macos_room(120_034_123_776).is_some_and(|m| m >= MACOS_MIN));
        assert!(macos_room(100 * 1_000_000_000).is_none());
        let peak = 524 * GIB / 10; // 52.4 GiB
        assert!(SCRATCH_SIZE * 85 / 100 >= peak, "the build area keeps 15 % above the measured peak");
    }
}
