//! A pretend PC for the desktop build: design work, screenshots and tests without a disk to erase. It behaves
//! as its scenario says and runs the fake core (src/bin/anathema-fake-core.rs), a replayed event stream.

use super::*;
use crate::cert::CertError;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SimNet {
    /// a cable with a network behind it: no question is asked
    Wired,
    /// nothing plugged in, a Wi-Fi adapter with networks around
    Wifi,
    /// a cable, but no address is handed out
    NoDhcp,
    /// an address, but Apple cannot be reached
    Blocked,
    /// an address, but names do not resolve
    NoDns,
    /// no cable and a Broadcom chip that needs fetched firmware
    B43,
    /// no cable and a chip only Broadcom's closed driver knows
    Wl,
    /// no network hardware that works at all
    Nothing,
    /// an Android phone that shares its connection over USB
    Phone,
    /// no cable; an iPhone on a USB cable that has not been told to trust this PC yet
    Iphone,
}

#[derive(Clone, Debug)]
pub struct Scenario {
    /// what the firmware takes at the end: "" (an entry at the end of the boot order), "once" or "none"
    pub boot_entry: String,
    /// another system is in the PC: the loader goes to its own path
    pub other: bool,
    /// two Windows that the boot order cannot tell apart
    pub several: bool,
    /// one of the several is on a partition that isn't recognised
    pub odd: bool,
    pub net: SimNet,
    pub no_disks: bool,
    /// how many times faster than real the fake core runs
    pub speed: f64,
    /// the core stage that fails, if any
    pub fail: Option<String>,
    /// preparing the drive fails: "early" before anything is written, "late" after
    pub prepare: String,
    pub battery: bool,
    pub weak_pc: bool,
    /// an AX200 and an RTX 3070: two makers' firmware licences
    pub firmware: bool,
    /// what the USB drive holds of that firmware: "full" (the default), "none" or "damaged"
    pub stick: String,
    /// a PC whose Intel processor the macOS kernel does not know (12th generation and later)
    pub new_cpu: bool,
    /// a Celeron without AVX: the installer must not go on
    pub no_avx: bool,
    /// the fake core writes the account password into its log (to prove the scrubbing)
    pub leak: bool,
    /// where the drive's own copy of the log goes (tests)
    pub log_dir: Option<PathBuf>,
    /// the fake core sends a newer core's events: steps that end explicitly and overlap
    pub side_by_side: bool,
    /// the processor runs hot: the sensors say so, and cool down when the work is slowed
    pub hot: bool,
    /// the 802.1X network's certificate comes from a private authority
    pub private_ca: bool,
    /// the USB drive's Wi-Fi firmware pack is missing
    pub no_pack: bool,
    /// the Wi-Fi adapter is not there until the test says so (a driver that takes its time)
    pub late_wifi: bool,
    /// seconds until the page gives up waiting for an adapter
    pub patience: Option<u64>,
    /// the Wi-Fi scan takes several seconds, as a real one does (tests: what the installer does meanwhile)
    pub slow_scan: bool,
    /// the installer was started over the network, so no drive of its own is in the PC
    pub net_start: bool,
    /// the Windows drive has 220 GiB of free space after its Windows partition (installing beside it is offered)
    pub room: bool,
    pub ours: Option<String>,
    /// the second drive holds an unfinished installation of ours, and a blank USB drive is plugged in
    pub unfinished: bool,
    /// like `room`, but the free space is just too small
    pub tight: Option<String>,
    /// the second drive is the one a power cut leaves: a Debian, then our three half-made partitions. "full": nothing
    /// is free. "room": the drive is larger and has free space behind them. "twice": two half-made installations
    pub cut: Option<String>,
    /// the second drive holds a finished installation of ours whose boot partition cannot be read
    pub damaged: bool,
    pub blank_usb: bool,
    /// the second drive has no partitions, but is full of data that nothing recognises
    pub unrecognised: bool,
    /// this PC was not started from a USB drive (a netboot): there is no stick to keep the log on
    pub no_stick: bool,
    /// joining a Wi-Fi network takes several seconds, as a real one does with a wrong password
    pub slow_join: bool,
    /// the USB drive holds a copy of macOS
    pub media: bool,
    /// the second drive is the same model as the first
    pub twins: bool,
    /// Resize BAR is on, and the PC is a laptop
    pub rebar: bool,
    pub laptop: bool,
    /// the time zone another system on the PC is set to
    pub zone: Option<String>,
    /// minutes the simulated PC's clock is from UTC
    pub rtc: Option<i32>,
}

impl Default for Scenario {
    fn default() -> Self {
        Scenario { net_start: false, boot_entry: String::new(), other: false, several: false, odd: false, net: SimNet::Wired, no_disks: false, ours: None, speed: 60.0, fail: None, prepare: String::new(), battery: false, weak_pc: false, new_cpu: false, no_avx: false, leak: false, log_dir: None, side_by_side: false, hot: false, private_ca: false, no_pack: false, late_wifi: false, patience: None, slow_scan: false, room: false, unfinished: false, tight: None, cut: None, damaged: false, blank_usb: false, unrecognised: false, no_stick: false, slow_join: false, media: false, zone: None, rtc: None, twins: false, rebar: false, laptop: false, firmware: false, stick: String::new() }
    }
}

impl Scenario {
    /// "net=wifi,speed=200,fail=aot"
    pub fn parse(s: &str) -> Result<Scenario, String> {
        let mut sc = Scenario::default();
        for part in s.split(',').filter(|p| !p.is_empty()) {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            match k {
                "net" => {
                    sc.net = match v {
                        "wired" => SimNet::Wired,
                        "wifi" => SimNet::Wifi,
                        "nodhcp" => SimNet::NoDhcp,
                        "blocked" => SimNet::Blocked,
                        "nodns" => SimNet::NoDns,
                        "b43" => SimNet::B43,
                        "wl" => SimNet::Wl,
                        "none" => SimNet::Nothing,
                        "iphone" => SimNet::Iphone,
                        "phone" => SimNet::Phone,
                        _ => return Err(format!("unknown net scenario {v}")),
                    }
                }
                "disks" => sc.no_disks = v == "none",
                "speed" => sc.speed = v.parse().map_err(|_| format!("bad speed {v}"))?,
                "fail" => sc.fail = Some(v.to_string()),
                "prepare" => sc.prepare = v.to_string(),
                "battery" => sc.battery = true,
                "slowscan" => sc.slow_scan = true,
                "latewifi" => sc.late_wifi = true,
                "patience" => sc.patience = Some(v.parse().map_err(|_| format!("bad patience {v}"))?),
                "slowjoin" => sc.slow_join = true,
                "weak" => sc.weak_pc = true,
                "firmware" => sc.firmware = true,
                "stick" => sc.stick = v.to_string(),
                "newcpu" => sc.new_cpu = true,
                "noavx" => sc.no_avx = true,
                "leak" => sc.leak = true,
                "logdir" => sc.log_dir = Some(v.into()),
                "bootentry" => sc.boot_entry = v.to_string(),
                "other" => sc.other = true,
                "oddwindows" => (sc.other, sc.several, sc.odd) = (true, true, true),
                "twowindows" => (sc.other, sc.several) = (true, true),
                "sidebyside" => sc.side_by_side = true,
                "hot" => sc.hot = true,
                "privateca" => sc.private_ca = true,
                "nopack" => sc.no_pack = true,
                "room" => sc.room = true,
                "ours" => sc.ours = Some(v.to_string()),
                "unfinished" => sc.unfinished = true,
                "tight" => sc.tight = Some(v.to_string()),
                "cut" => sc.cut = Some(v.to_string()),
                "damaged" => sc.damaged = true,
                "unrecognised" => sc.unrecognised = true,
                "blankusb" => sc.blank_usb = true,
                "nostick" => sc.no_stick = true,
                "media" => sc.media = true,
                "netstart" => sc.net_start = true,
                "twins" => sc.twins = true,
                "rebar" => sc.rebar = true,
                "laptop" => sc.laptop = true,
                "zone" => sc.zone = Some(v.to_string()),
                "rtc" => sc.rtc = v.parse().ok(),
                _ => return Err(format!("unknown scenario key {k}")),
            }
        }
        Ok(sc)
    }
}

pub struct Sim {
    pub sc: Scenario,
    /// tests: the cable or the access point is gone, and the router does not hand out addresses (yet)
    pub no_link: AtomicBool,
    pub no_answer: AtomicBool,
    /// tests: a laptop without its power adapter
    pub unplugged: AtomicBool,
    /// tests: the installer's USB drive has been taken out
    keep_trying: AtomicBool,
    wifi_released: AtomicBool,
    pub drive_out: AtomicBool,
    /// tests: with `latewifi`, the adapter's driver has answered
    pub wifi_there: AtomicBool,
    /// tests: nothing beyond the router answers, so the core's downloads fail
    no_internet: PathBuf,
    /// the interfaces that are asked for an address and have none
    asking: Mutex<std::collections::HashSet<String>>,
    wifi_joined: AtomicBool,
    /// the phone (`SimNet::Phone`): how often it was plugged in, 0 while it is away; which of these times it was
    /// switched on, and asked for an address; whether it only charges; and a cable beside it
    phone_plugged: AtomicU32,
    phone_times: AtomicU32,
    phone_up: AtomicU32,
    phone_asked: AtomicU32,
    pub phone_charging: AtomicBool,
    pub cable_too: AtomicBool,
    b43_fetched: AtomicBool,
    static_ok: AtomicBool,
    dir: PathBuf,
    power: Mutex<Vec<bool>>,
    swapped: AtomicBool,
    /// how often a disk was erased (tests look at it)
    pub erased: std::sync::atomic::AtomicUsize,
    /// how often an installation went beside other systems, how often an unfinished one was erased, and the logs
    /// "saved to the stick" as (reason, text)
    pub beside: std::sync::atomic::AtomicUsize,
    pub unfinished_erased: std::sync::atomic::AtomicUsize,
    pub chosen: Mutex<crate::model::Start>,
    picked: Mutex<Option<usize>>,
    pub saved_logs: Mutex<Vec<(String, String)>>,
    /// every hardware report written to the stick
    pub saved_reports: Mutex<Vec<String>>,
    /// every copy the running installation wrote over the one before
    pub running_logs: Mutex<Vec<String>>,
    /// the share of its speed the processor was last allowed (percent)
    pub speed: std::sync::atomic::AtomicUsize,
    /// per write_system: the generated identity's file among the boot files, if there was one
    pub identity_files: Mutex<Vec<Option<String>>>,
}

impl Sim {
    /// Tests: whether anything beyond the router answers.
    pub fn set_internet(&self, there: bool) {
        if there {
            let _ = std::fs::remove_file(&self.no_internet);
        } else {
            std::fs::write(&self.no_internet, b"").expect("the simulated PC's folder");
            // the cut is there before the download goes on
            let _ = std::fs::remove_file(self.dir.join("hold-download"));
        }
    }

    /// Tests that cut the connection during the download: call before it starts. The pretend download stands still after
    /// its first progress until `set_internet(false)`, however slow or fast the machine is.
    pub fn hold_download(&self) {
        std::fs::write(self.dir.join("hold-download"), b"").expect("the simulated PC's folder");
    }

    /// Tests: lets the download go on that `hold_download` stopped.
    pub fn release_download(&self) {
        let _ = std::fs::remove_file(self.dir.join("hold-download"));
    }

    /// Tests that bring the connection back themselves: the installation does not give up meanwhile, however long the
    /// test takes over it on a busy PC.
    pub fn keep_trying(&self) {
        self.keep_trying.store(true, Ordering::SeqCst);
    }

    /// Ends the scans and joins of the "slowscan" and "slowjoin" scenarios.
    pub fn release_wifi(&self) {
        self.wifi_released.store(true, Ordering::SeqCst);
    }

    /// A slow scan or join stands until a test ends it, so that the test cannot be too late for it. Nobody ends it
    /// when the installer is only being shown: then it ends by itself.
    fn hold_wifi(&self) {
        let t = std::time::Instant::now();
        while !self.wifi_released.load(Ordering::SeqCst) && t.elapsed() < Duration::from_secs(120) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Tests: the phone is plugged in, or unplugged (and the internet with it, unless there is a cable).
    pub fn plug_phone(&self, there: bool) {
        let n = if there { self.phone_times.fetch_add(1, Ordering::SeqCst) + 1 } else { 0 };
        self.phone_plugged.store(n, Ordering::SeqCst);
    }

    pub fn new(sc: Scenario) -> Sim {
        // one folder for each simulated PC: tests run many of them in one process, at the same time
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("anathema-installer-sim-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::create_dir_all(&dir);
        Sim { keep_trying: AtomicBool::new(false), wifi_released: AtomicBool::new(false), drive_out: AtomicBool::new(false), wifi_there: AtomicBool::new(false), unplugged: AtomicBool::new(sc.battery), sc, no_link: AtomicBool::new(false), no_answer: AtomicBool::new(false), no_internet: dir.join("no-internet"), asking: Mutex::default(), wifi_joined: AtomicBool::new(false), phone_plugged: AtomicU32::new(1), phone_times: AtomicU32::new(1), phone_up: AtomicU32::new(0), phone_asked: AtomicU32::new(0), phone_charging: AtomicBool::new(false), cable_too: AtomicBool::new(false), b43_fetched: AtomicBool::new(false), static_ok: AtomicBool::new(false), dir, power: Mutex::default(), swapped: AtomicBool::new(false), erased: std::sync::atomic::AtomicUsize::new(0), beside: std::sync::atomic::AtomicUsize::new(0), unfinished_erased: std::sync::atomic::AtomicUsize::new(0), chosen: Default::default(), picked: Default::default(), saved_logs: Mutex::new(Vec::new()), saved_reports: Mutex::default(), running_logs: Mutex::new(Vec::new()), speed: std::sync::atomic::AtomicUsize::new(100), identity_files: Mutex::default() }
    }
    fn pause(&self, secs: f64) {
        // the UI's waiting states should be seen, but tests should not crawl
        std::thread::sleep(Duration::from_secs_f64(secs / self.sc.speed.clamp(1.0, 60.0) * 6.0));
    }
    /// Pretends the first disk was pulled and another put in its place: same name, another serial.
    pub fn swap_disk(&self) {
        self.swapped.store(true, Ordering::SeqCst);
    }
    /// What the last power request was (tests look at it).
    pub fn power_request(&self) -> Option<bool> {
        self.power.lock().unwrap().last().copied()
    }

    /// All of them, in order. They come from the backend's thread, some time after the click.
    pub fn power_requests(&self) -> Vec<bool> {
        self.power.lock().unwrap().clone()
    }
}

impl Sim {
    /// Removes the simulated PC's folder, unless `ANATHEMA_KEEP_TMP` is set (debugging).
    pub(crate) fn remove_dir(&self) {
        if std::env::var_os("ANATHEMA_KEEP_TMP").is_some() {
            return;
        }
        if std::fs::remove_dir_all(&self.dir).is_err() {
            allow_removal(&self.dir);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// Gives the owner back the write permission a test took from folders below `d`. Links are not followed.
fn allow_removal(d: &std::path::Path) {
    let Ok(m) = std::fs::symlink_metadata(d) else { return };
    if !m.is_dir() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = m.permissions();
        p.set_mode(p.mode() | 0o700);
        let _ = std::fs::set_permissions(d, p);
    }
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        allow_removal(&e.path());
    }
}

impl Drop for Sim {
    fn drop(&mut self) {
        self.remove_dir();
    }
}

fn part(number: u32, start_mib: u64, size_mib: u64, kind: &str, name: &str, fs: &str, label: &str) -> Part {
    Part { number, start: start_mib * MIB, size: size_mib * MIB, kind: kind.into(), name: name.into(), fs: fs.into(), label: label.into(), reserved: matches!(kind, "EFI system" | "Microsoft reserved" | "Windows recovery"), blank: false, pending: false, unique: [0; 16], our_boot: false }
}

pub fn demo_disks() -> Vec<Disk> {
    vec![
        Disk {
            id: "nvme0n1".into(),
            model: "Samsung SSD 970 EVO Plus 500GB".into(),
            serial: "S4EVNX0M512345".into(),
            size: 500_107_862_016,
            bus: Bus::Nvme,
            rotational: false,
            table: "GPT".into(),
            parts: vec![
                part(1, 1, 100, "EFI system", "EFI system partition", "FAT32", ""),
                part(2, 101, 16, "Microsoft reserved", "Microsoft reserved partition", "", ""),
                part(3, 117, 475_500, "Microsoft basic data", "Basic data partition", "NTFS", "Windows"),
                part(4, 475_617, 1_320, "Windows recovery", "", "NTFS", "Recovery"),
            ],
            systems: vec!["Windows".into()],
            refusal: None,
            generation: "11".into(),
            loader: false,
            unrecognised: false,
            guid: String::new(),
        },
        Disk {
            id: "sda".into(),
            model: "Crucial MX500 1TB".into(),
            serial: "2139E5D1A7C4".into(),
            size: 1_000_204_886_016,
            bus: Bus::Sata,
            rotational: false,
            table: "GPT".into(),
            parts: vec![part(1, 1, 512, "EFI system", "", "FAT32", ""), part(2, 513, 953_355, "Linux filesystem", "", "ext4", "ubuntu-root")],
            systems: vec!["Ubuntu".into()],
            refusal: None,
            generation: "12".into(),
            loader: false,
            unrecognised: false,
            guid: String::new(),
        },
        Disk {
            id: "sdb".into(),
            model: "WDC WD20EZAZ-00L9GB0".into(),
            serial: "WD-WXK2A80P1T6R".into(),
            size: 2_000_398_934_016,
            bus: Bus::Sata,
            rotational: true,
            table: String::new(),
            parts: vec![],
            systems: vec![],
            refusal: None,
            generation: "13".into(),
            loader: false,
            unrecognised: false,
            guid: String::new(),
        },
        Disk {
            id: "sdc".into(),
            model: "Kingston SA400S37 60GB".into(),
            serial: "50026B7783A1C2F0".into(),
            size: 60_022_480_896,
            bus: Bus::Sata,
            rotational: false,
            table: "MBR".into(),
            parts: vec![part(1, 1, 57_240, "Linux", "", "ext4", "data")],
            systems: vec![],
            refusal: Some(Refusal::TooSmall { need: DISK_MIN }),
            generation: "14".into(),
            loader: false,
            unrecognised: false,
            guid: String::new(),
        },
        Disk {
            id: "sdd".into(),
            model: "SanDisk Ultra Fit".into(),
            serial: "4C530001230512117483".into(),
            size: 30_752_636_928,
            bus: Bus::Usb,
            rotational: false,
            table: "GPT".into(),
            parts: vec![part(1, 1, 254, "EFI system", "ANATHEMA", "FAT32", "ANATHEMA")],
            systems: vec!["Anathema installer".into()],
            refusal: Some(Refusal::BootMedium),
            generation: "15".into(),
            loader: false,
            unrecognised: false,
            guid: String::new(),
        },
    ]
}

fn demo_wifi() -> Vec<WifiNet> {
    let n = |ssid: &str, signal, security| WifiNet { ssid: ssid.into(), signal, security };
    vec![
        n("Linden House", 88, WifiSecurity::Sae),
        n("Linden House Guest", 84, WifiSecurity::Open),
        n("FRITZ!Box 7590 KL", 61, WifiSecurity::Psk),
        n("Vodafone-2F3A", 47, WifiSecurity::Psk),
        n("eduroam", 40, WifiSecurity::Enterprise),
        n("Müller WLAN", 33, WifiSecurity::Psk),
        n("DIRECT-9c-HP OfficeJet", 21, WifiSecurity::Psk),
    ]
}

impl Platform for Sim {
    fn name(&self) -> &'static str {
        "sim"
    }
    fn time_scale(&self) -> f64 {
        self.sc.speed
    }
    fn keeps_trying(&self) -> bool {
        self.keep_trying.load(Ordering::SeqCst)
    }

    fn wifi_patience(&self) -> Duration {
        self.sc.patience.map_or(Duration::from_secs(60), Duration::from_secs)
    }
    fn ifaces(&self) -> Vec<Iface> {
        let wired = |carrier| Iface { name: "enp3s0".into(), kind: IfKind::Wired, carrier: carrier && !self.no_link.load(Ordering::SeqCst), driver: "r8169".into(), up: true, index: 2 };
        let wifi = || Iface { name: "wlan0".into(), kind: IfKind::Wifi, carrier: self.wifi_joined.load(Ordering::SeqCst) && !self.no_link.load(Ordering::SeqCst), driver: "iwlwifi".into(), up: true, index: 3 };
        let mut all = match self.sc.net {
            SimNet::Wired | SimNet::NoDhcp | SimNet::Blocked | SimNet::NoDns => vec![wired(true), wifi()],
            SimNet::Wifi => vec![wired(false), wifi()],
            SimNet::B43 if self.b43_fetched.load(Ordering::SeqCst) => vec![wired(false), Iface { driver: "b43".into(), ..wifi() }],
            SimNet::B43 | SimNet::Wl => vec![wired(false)],
            SimNet::Nothing => vec![],
            SimNet::Iphone => vec![Iface { name: "eth1".into(), kind: IfKind::Tether, carrier: false, driver: "ipheth".into(), up: true, index: 4 }],
            // each time it is plugged in it is another interface, switched off until somebody switches it on
            SimNet::Phone => {
                let (plugged, up) = (self.phone_plugged.load(Ordering::SeqCst), self.phone_up.load(Ordering::SeqCst));
                let mut v = vec![wired(self.cable_too.load(Ordering::SeqCst))];
                if plugged > 0 {
                    v.push(Iface { name: "usb0".into(), kind: IfKind::Tether, carrier: up == plugged, driver: "rndis_host".into(), up: up == plugged, index: 10 + plugged });
                }
                v
            }
        };
        if self.sc.late_wifi && !self.wifi_there.load(Ordering::SeqCst) {
            all.retain(|i| i.kind != IfKind::Wifi);
        }
        all
    }
    fn link_up(&self, iface: &str) {
        if iface == "usb0" {
            self.phone_up.store(self.phone_plugged.load(Ordering::SeqCst), Ordering::SeqCst);
        }
    }
    fn phone(&self) -> bool {
        self.sc.net == SimNet::Phone && (self.phone_plugged.load(Ordering::SeqCst) > 0 || self.phone_charging.load(Ordering::SeqCst))
    }
    fn dhcp(&self, iface: &str, _wait: Duration) -> Result<Ipv4, String> {
        self.pause(1.5);
        self.asking.lock().unwrap().insert(iface.to_string());
        if iface == "usb0" {
            self.phone_asked.store(self.phone_plugged.load(Ordering::SeqCst), Ordering::SeqCst);
        }
        self.lease(iface).ok_or_else(|| "no answer from a DHCP server yet".to_string())
    }
    fn lease(&self, iface: &str) -> Option<Ipv4> {
        // the address belongs to the interface that asked for it
        if iface == "usb0" && self.phone_asked.load(Ordering::SeqCst) != self.phone_plugged.load(Ordering::SeqCst) {
            return None;
        }
        if self.no_link.load(Ordering::SeqCst) || self.no_answer.load(Ordering::SeqCst) || !self.asking.lock().unwrap().contains(iface) {
            return None;
        }
        let lease = Ipv4 { address: "192.168.1.57".into(), mask: "255.255.255.0".into(), gateway: "192.168.1.1".into(), dns: "192.168.1.1".into() };
        match (self.sc.net, iface) {
            (SimNet::NoDhcp, _) => None,
            (_, "wlan0") if self.wifi_joined.load(Ordering::SeqCst) => Some(Ipv4 { address: "192.168.178.23".into(), gateway: "192.168.178.1".into(), dns: "192.168.178.1".into(), ..lease }),
            (SimNet::Wired | SimNet::Blocked | SimNet::NoDns, "enp3s0") => Some(lease),
            (SimNet::Phone, "enp3s0") if self.cable_too.load(Ordering::SeqCst) => Some(lease),
            (SimNet::Phone, "usb0") => Some(Ipv4 { address: "192.168.42.17".into(), gateway: "192.168.42.129".into(), dns: "192.168.42.129".into(), ..lease }),
            _ => None,
        }
    }
    fn apply_static(&self, iface: &str, ip: &Ipv4) -> Result<(), String> {
        self.pause(0.5);
        self.release(iface);
        if ip.address.parse::<std::net::Ipv4Addr>().is_err() {
            return Err(format!("{} is not an IPv4 address", ip.address));
        }
        self.static_ok.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn release(&self, iface: &str) {
        self.asking.lock().unwrap().remove(iface);
    }
    fn wifi_gaps(&self) -> Vec<WifiGap> {
        match self.sc.net {
            SimNet::B43 if !self.b43_fetched.load(Ordering::SeqCst) => vec![WifiGap::NeedsB43Firmware { chip: "Broadcom BCM4322 [14e4:432b]".into(), legacy: false }],
            SimNet::Wl => vec![WifiGap::NoDriver { chip: "Broadcom BCM4360 [14e4:43a0]".into() }],
            _ => vec![],
        }
    }
    fn wifi_scan(&self, _iface: &str) -> Result<Vec<WifiNet>, String> {
        if self.sc.slow_scan { self.hold_wifi() } else { self.pause(2.0) }
        Ok(demo_wifi())
    }
    fn wifi_join(&self, _iface: &str, net: &WifiNet, password: &str) -> Result<(), JoinError> {
        if self.sc.slow_join { self.hold_wifi() } else { self.pause(2.5) }
        match net.security {
            WifiSecurity::Enterprise => Err(JoinError::Other("this network asks for a user name and a certificate".into())),
            WifiSecurity::Open => Ok(()),
            // the pretend networks all share one password, so the wrong-password path can be shown
            _ if password == "correct horse" => Ok(()),
            _ => Err(JoinError::WrongPassword),
        }
        .map(|()| self.wifi_joined.store(true, Ordering::SeqCst))
    }
    fn wifi_sign_in(&self, _iface: &str, _net: &WifiNet, login: &Login) -> Result<(), JoinError> {
        if self.sc.slow_join { self.hold_wifi() } else { self.pause(2.5) }
        let domain = server_domain(&login.user, &login.server).ok_or(JoinError::Other("no server name to check".into()))?;
        // the pretend network's server is radius.example.edu
        if domain != "example.edu" && domain != "radius.example.edu" {
            return Err(JoinError::ServerName(domain));
        }
        if self.sc.private_ca && login.ca.as_ref().is_none_or(|c| c.file != "school-ca.pem") {
            return Err(JoinError::ServerUntrusted);
        }
        if login.password != "correct horse" {
            return Err(JoinError::SignInRefused);
        }
        self.wifi_joined.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn cert_files(&self) -> Vec<CertFile> {
        let file = |name: &str, pem: Result<String, CertError>| CertFile { name: name.into(), on: "the installer’s USB drive".into(), pem };
        vec![file("broken.cer", Err(CertError::Damaged)), file("school-ca.pem", Ok("pretend".into()))]
    }
    fn fetch_b43_firmware(&self, _legacy: bool, note: Note) -> Result<(), String> {
        note("Downloading Broadcom's driver package");
        self.pause(2.0);
        note("Extracting the firmware");
        self.pause(1.0);
        self.b43_fetched.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn reach_apple(&self) -> Reach {
        self.pause(0.8);
        if self.static_ok.load(Ordering::SeqCst) {
            return Reach::Ok;
        }
        match self.sc.net {
            SimNet::Blocked => Reach::Blocked,
            SimNet::NoDns => Reach::Dns,
            _ => Reach::Ok,
        }
    }
    fn sync_clock(&self) -> bool {
        false
    }

    fn disks(&self) -> Vec<Disk> {
        self.pause(0.4);
        let mut d = demo_disks();
        if self.swapped.load(Ordering::SeqCst) {
            d[0].serial = "S4EVNX0M999999".into();
            d[0].generation = "21".into();
        }
        if self.sc.twins {
            (d[1].model, d[1].size, d[1].bus) = (d[0].model.clone(), d[0].size, d[0].bus);
            d[1].serial = "S4EVNX0M777777".into();
            d[1].parts[1].size = 400_000 * MIB;
        }
        if self.sc.room {
            // Windows on a smaller partition, its recovery partition at the end, 220 GiB between
            d[0].parts[2].size = 250_000 * MIB;
        }
        match self.sc.tight.as_deref() {
            // the free space in two pieces, a Linux partition between them. "two": 54 and 60 GB, neither big enough.
            // "wide": 54 and 110 GB, the second one is
            Some(kind @ ("two" | "wide")) => {
                d[0].parts[2].size = 250_000 * MIB;
                let end = if kind == "two" { 418_397 } else { 370_713 };
                d[0].parts.push(part(5, 301_615, end - 301_615, "Linux filesystem", "", "ext4", ""));
            }
            // the same as "room", with 4 MiB less between than an installation needs
            Some(_) => d[0].parts[2].size = 392_048 * MIB,
            None => {}
        }
        if let Some(kind) = &self.sc.ours {
            // Windows, then one or two installations of ours, the first with free space behind it
            d[0].parts[2].size = 150_000 * MIB;
            let ours = |d: &mut Disk, n: u32, start: u64, size: u64| {
                for (i, (start, size, type_, name, fs)) in [(start, 512, "EFI system", "Anathema EFI", "FAT32"), (start + 512, size, "APFS", "Anathema macOS", "APFS")].into_iter().enumerate() {
                    let mut p = part(n + i as u32, start, size, type_, name, fs, "");
                    (p.our_boot, p.unique) = (i == 0, [(n + i as u32) as u8; 16]);
                    d.parts.push(p);
                }
            };
            ours(&mut d[0], 5, 150_117, if kind == "full" { 324_988 } else { 120_000 });
            if kind == "two" {
                ours(&mut d[0], 7, 340_000, 100_000);
            }
            d[0].systems = vec!["Windows".into(), "macOS (Anathema)".into()];
        }
        if self.sc.unfinished {
            let ours = |n, start_mib, size_mib, kind: &str, name: &str, fs: &str| part(n, start_mib, size_mib, kind, name, fs, "");
            d[2].table = "GPT".into();
            d[2].parts = vec![ours(1, 1, 200, "Linux filesystem", "Anathema EFI", "FAT32"), ours(2, 201, 61_440, "Linux filesystem", "Anathema macOS", ""), ours(3, 61_641, 1_800_000, "Encrypted Linux", "Anathema build", "")];
            d[2].systems = vec![UNFINISHED.to_string()];
            debug_assert!(d[2].is_unfinished());
        }
        if let Some(kind) = &self.sc.cut {
            let p = |n, start_mib, size_mib, kind: &str, name: &str, fs: &str| part(n, start_mib, size_mib, kind, name, fs, "");
            d[2].table = "GPT".into();
            d[2].size = if kind == "full" { 161_000_000_000 } else { 500_107_862_016 };
            let mut parts = vec![part(1, 1, 300, "EFI system", "", "FAT32", "OTHEROS"), p(2, 301, 16_384, "Linux filesystem", "", "ext2")];
            let mut ours = |first: u32, start: u64, build: u64| {
                parts.push(p(first, start, 512, "Linux filesystem", "Anathema EFI", "FAT32"));
                parts.push(p(first + 1, start + 512, 65_536, "Linux filesystem", "Anathema macOS", ""));
                parts.push(p(first + 2, start + 66_048, build, "Encrypted Linux", "Anathema build", ""));
            };
            ours(3, 16_685, 70_790);
            if kind == "twice" {
                // the second one's working space runs to the end of the drive
                ours(6, 153_523, 257_300);
            }
            d[2].parts = parts;
            d[2].systems = if kind == "twice" { vec!["Debian".into()] } else { vec!["Debian".into(), UNFINISHED.to_string()] };
            // "Start over" took ours off again
            if self.unfinished_erased.load(Ordering::SeqCst) > 0 {
                d[2].parts.truncate(2);
                d[2].systems = vec!["Debian".into()];
            }
        }
        if self.sc.damaged {
            d[2].table = "GPT".into();
            d[2].parts = vec![part(1, 1, 200, "EFI system", "Anathema EFI", "", ""), part(2, 201, 61_440, "APFS", "Anathema macOS", "APFS", "")];
            d[2].systems = vec!["macOS".into()];
        }
        d[2].unrecognised = self.sc.unrecognised;
        if self.sc.blank_usb {
            d.push(Disk { id: "sde".into(), model: "Kingston DataTraveler".into(), serial: "0019E06B4A2C".into(), size: 128_043_712_512, bus: Bus::Usb, rotational: false, table: String::new(), parts: vec![], systems: vec![], refusal: None, generation: "16".into(), loader: false, unrecognised: false, guid: String::new() });
        }
        if self.sc.no_disks {
            d.retain(|d| d.refusal.is_some());
        }
        d
    }
    fn machine(&self) -> (u64, usize, Option<bool>) {
        if self.sc.weak_pc {
            (3_900, 2, self.unplugged.load(Ordering::SeqCst).then_some(true))
        } else {
            (16_000, 8, self.unplugged.load(Ordering::SeqCst).then_some(true))
        }
    }
    fn resize_bar_on(&self) -> bool {
        self.sc.rebar
    }
    fn laptop(&self) -> bool {
        self.sc.laptop
    }
    fn cpu_id(&self) -> Option<(u32, u32)> {
        // an i5-13400 (Raptor Lake) or the sample PC's i5-4570 (Haswell)
        Some((6, if self.sc.new_cpu { 0xbf } else { 0x3c }))
    }
    fn mem_used_mib(&self) -> u64 {
        1_850
    }
    fn core(&self) -> CoreCmd {
        let me = std::env::current_exe().unwrap_or_default();
        let mut env = vec![("FAKE_CORE_SPEED".to_string(), self.sc.speed.to_string())];
        env.push(("FAKE_CORE_HOLD".into(), self.dir.join("hold-download").display().to_string()));
        env.push(("FAKE_CORE_NO_INTERNET".into(), self.no_internet.display().to_string()));
        if let Some(f) = &self.sc.fail {
            env.push(("FAKE_CORE_FAIL".into(), f.clone()));
        }
        if self.sc.weak_pc {
            env.push(("FAKE_CORE_PC".into(), "weak".into()));
        }
        if self.sc.firmware {
            env.push(("FAKE_CORE_FIRMWARE".into(), "1".into()));
        }
        if !self.sc.stick.is_empty() {
            env.push(("FAKE_CORE_STICK".into(), self.sc.stick.clone()));
        }
        if self.sc.no_avx {
            env.push(("FAKE_CORE_PC".into(), "noavx".into()));
        }
        if self.sc.new_cpu {
            env.push(("FAKE_CORE_PC".into(), "newcpu".into()));
        }
        if self.sc.side_by_side {
            env.push(("FAKE_CORE_SIDE_BY_SIDE".into(), "1".into()));
        }
        if self.sc.leak {
            env.push(("FAKE_CORE_LEAK".into(), "1".into()));
        }
        // with no network at all, a download without the drive's copy fails as the real one does
        if self.sc.net == SimNet::Nothing {
            env.push(("FAKE_CORE_OFFLINE".into(), "1".into()));
        }
        // beside this program; under `cargo test` the test binary sits one folder below the fake core
        let program = std::env::var_os("ANATHEMA_FAKE_CORE").map(PathBuf::from).unwrap_or_else(|| {
            let beside = me.with_file_name("anathema-fake-core");
            if beside.exists() {
                beside
            } else {
                me.parent().and_then(|d| d.parent()).map(|d| d.join("anathema-fake-core")).unwrap_or(beside)
            }
        });
        CoreCmd { program, assets: None, env, build_flags: Vec::new() }
    }
    fn translator(&self) -> Translator {
        Translator { backend: "cranelift".into(), glue: "cranelift".into(), available: vec!["c".into(), "cranelift".into()], clang: None, confirmed: false, problem: None }
    }
    fn wifi_pack(&self) -> WifiPack {
        if self.sc.no_pack { WifiPack::Missing } else { WifiPack::Present }
    }
    fn sensors(&self) -> crate::cooling::Sensors {
        use crate::cooling::{Reading, Sensors};
        // a hot PC: 96 degrees at full speed, cooler by what the installer takes off
        let speed = self.speed.load(Ordering::SeqCst) as f32;
        let c = if self.sc.hot { 96.0 - (100.0 - speed) * 0.4 } else { 61.0 };
        Sensors { temps: vec![Reading { name: "coretemp Package id 0".into(), celsius: c, limit: Some(100.0) }], fans: vec![("fan 1".into(), 1180)], mhz: Some(3900), throttle_events: 0, load: 7.6 }
    }
    fn set_speed(&self, percent: u8) -> bool {
        self.speed.store(percent as usize, Ordering::SeqCst);
        true
    }
    fn jobs_limit(&self) -> Option<usize> {
        None
    }
    fn log_dir(&self, _target: &Target) -> Option<PathBuf> {
        self.sc.log_dir.clone()
    }
    fn previous_log(&self) -> Option<String> {
        None
    }
    fn volume_target(&self, _target: &Target) -> Result<Option<PathBuf>, String> {
        Ok(None)
    }
    fn versions(&self) -> Versions {
        Versions { release: "beta1".into(), bundle: "v6.3".into(), engine_commit: "8bfd9b3a1c44".into(), engine_contains: "main 8714498c + #342 #347 #341 #355".into(), image_id: "a1b2c3d4e5f60718".into(), ..Versions::of_this_program() }
    }
    fn temp_dir(&self) -> PathBuf {
        self.dir.clone()
    }
    fn start_drive(&self) -> StartDrive {
        match (self.sc.net_start, self.drive_out.load(Ordering::SeqCst)) {
            (true, _) => StartDrive::Network,
            (false, false) => StartDrive::In,
            (false, true) => StartDrive::Out,
        }
    }
    fn media(&self) -> Option<PathBuf> {
        self.sc.media.then(|| "/dev/sim-usb".into())
    }
    fn firmware_file(&self) -> Option<PathBuf> {
        (self.sc.stick != "absent").then(|| "/run/sim/macos.firmware".into())
    }
    fn firmware_texts(&self) -> Option<String> {
        self.firmware_file().map(|_| "The made-up firmware licences.\n\n===== LICENSES/LICENCE.made_up =====\n\nRedistribution and use in binary form, without modification, are permitted.".into())
    }

    fn prepare_target(&self, disk: &Disk, layout: Layout, place: &Place, note: Note) -> Result<Target, DriveError> {
        let now = self.disks();
        let cur = now.iter().find(|d| d.id == disk.id).ok_or(DriveError::nothing_written("the disk is no longer there"))?;
        if !cur.same_as(disk) || self.sc.prepare == "early" {
            return Err(DriveError::nothing_written("the disk is not the one that was chosen any more. Nothing was written to it"));
        }
        match place {
            Place::Whole => {
                self.erased.fetch_add(1, Ordering::SeqCst);
                note(&format!("erasing {} ({} partitions)", disk.model, disk.parts.len()));
            }
            Place::Beside(r) => {
                if !cur.regions().contains(r) {
                    return Err(DriveError::nothing_written("the free space is not what was offered"));
                }
                self.beside.fetch_add(1, Ordering::SeqCst);
                note(&format!("adding three partitions in {} of free room; the other {} are not touched", human_size(r.size), disk.parts.len()));
            }
        }
        self.pause(1.5);
        if self.sc.prepare == "late" {
            return Err("a new partition did not appear".into());
        }
        note("creating the partitions");
        self.pause(1.0);
        let work = self.dir.join("work");
        match std::fs::create_dir(&work) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.to_string().into()),
            _ => {}
        }
        Ok(Target { disk: disk.clone(), layout, work, esp_dev: "/dev/sim-esp".into(), macos_dev: "/dev/sim-macos".into(), place: place.clone(), numbers: [1, 2, 3], unique: [[1; 16], [2; 16], [3; 16]] })
    }
    fn scratch_used(&self, _target: &Target) -> u64 {
        41 * GIB
    }
    fn write_system(&self, _target: &Target, out: &Path, progress: &(dyn Fn(u64, u64) + Sync), note: Note) -> Result<(), String> {
        let used: u64 = std::fs::read_to_string(out.join("apfs.used")).ok().and_then(|s| s.trim().parse().ok()).ok_or("the core left no volume size (apfs.used)")?;
        note(&format!("copying {} to the disk", human_size(used)));
        self.identity_files.lock().unwrap().push(std::fs::read_to_string(out.join("esp/anathema/xmacid")).ok());
        // 280 s of a real PC, replayed at the scenario's speed
        let steps = 140;
        for i in 1..=steps {
            std::thread::sleep(Duration::from_secs_f64(280.0 / steps as f64 / self.sc.speed));
            progress(used / steps * i, used);
        }
        progress(used, used);
        Ok(())
    }
    fn pick_other(&self, index: Option<usize>) {
        *self.picked.lock().unwrap() = index;
    }
    fn pc_clock(&self) -> (Option<i32>, bool) {
        (self.sc.rtc, true)
    }
    fn other_time_zone(&self, _disks: &[Disk]) -> Option<String> {
        self.sc.zone.clone()
    }
    fn other_system(&self, _disk: &Disk, _place: &Place) -> crate::model::OtherSystem {
        if self.sc.several && self.picked.lock().unwrap().is_none() {
            crate::model::OtherSystem::Several(vec!["Windows on 250 GB Samsung drive".into(), crate::model::system_line("Windows on 1 TB Samsung drive", self.sc.odd.then_some("2 TB WDC drive"), self.sc.odd)])
        } else if self.sc.other && self.sc.twins {
            let all = self.disks();
            let on = crate::model::drive_name(&all, &all[1]);
            crate::model::OtherSystem::Named { name: format!("Ubuntu on {on}"), on }
        } else if self.sc.other {
            crate::model::OtherSystem::Named { name: "Windows on Samsung SSD 870".into(), on: "Samsung SSD 870".into() }
        } else {
            crate::model::OtherSystem::None
        }
    }
    fn vendor(&self) -> String {
        "HP".into()
    }
    fn choose_start(&self, start: crate::model::Start) {
        *self.chosen.lock().unwrap() = start;
    }
    fn outcome(&self) -> Option<crate::model::Outcome> {
        self.sc.other.then(|| crate::model::Outcome { other: "Windows on Samsung SSD 870".into(), asked: *self.chosen.lock().unwrap(), kept: self.sc.boot_entry != "none", unread: false, old: false, earlier: false })
    }
    fn start_macos_once(&self, _disk: &Disk, note: Note) -> Result<(), String> {
        note("macOS starts once");
        Ok(())
    }
    fn boot_move_plan(&self, disk: &Disk) -> Result<crate::model::BootMovePlan, String> {
        Ok(crate::model::BootMovePlan { list: vec!["1. UEFI OS (added by your PC)".into(), "2. Windows Boot Manager".into()], can_go_back: false, several: vec![], other: Some("Windows on Samsung SSD 870".into()), earlier: false, unclear: None, found: vec![format!("Anathema on {}.", disk.friendly()), "Also found: Windows on Samsung SSD 870.".into()] })
    }
    fn boot_move(&self, _disk: &Disk, start: Option<crate::model::Start>, note: Note) -> Result<String, String> {
        note("the boot order was changed");
        Ok(match start {
            Some(asked) => crate::model::start_text(&crate::model::Outcome { other: "Windows on Samsung SSD 870".into(), asked, kept: true, unread: false, old: false, earlier: false }, "HP"),
            None => "Done.".into(),
        })
    }
    fn erase_unfinished(&self, disk: &Disk, note: Note) -> Result<(), DriveError> {
        let now = self.disks();
        let cur = now.iter().find(|d| d.id == disk.id).ok_or(DriveError::nothing_written("the disk is no longer there"))?;
        if !cur.same_as(disk) || !(cur.is_unfinished() || cur.stopped_beside()) {
            return Err(DriveError::nothing_written("the drive no longer holds an unfinished installation"));
        }
        note("erasing the unfinished installation");
        self.pause(1.0);
        self.unfinished_erased.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn save_running_log(&self, text: &str) -> Result<(), String> {
        if self.sc.no_stick {
            return Err("this PC was not started from the installer's USB drive".into());
        }
        self.running_logs.lock().unwrap().push(text.to_string());
        Ok(())
    }
    fn save_report(&self, text: &str) -> Result<String, String> {
        if self.sc.no_stick {
            return Err("this PC was not started from the installer's USB drive".into());
        }
        self.saved_reports.lock().unwrap().push(text.to_string());
        Ok(crate::model::report_file_name(1_797_000_000))
    }
    fn inventory(&self) -> crate::report::Inventory {
        use crate::report::{Inventory, Pci, Usb};
        let pci = |vendor, device, class, net| Pci { vendor, device, class, net, sub_vendor: 0x1028, sub_device: 0x087c, rev: 4, ..Default::default() };
        let mut inv = Inventory { pci: vec![pci(0x8086, 0x153a, 0x020000, self.sc.net != SimNet::Nothing), pci(0x8086, 0x2723, 0x028000, true)], ..Default::default() };
        if self.sc.net == SimNet::Nothing {
            inv.pci = vec![pci(0x10ec, 0x8125, 0x020000, false), pci(0x14c3, 0x7922, 0x028000, false)];
            inv.usb = vec![Usb { vendor: 0x0bda, device: 0x8812, interfaces: vec![0xff], ..Default::default() }];
        }
        inv
    }
    fn save_log(&self, reason: &str, text: &str) -> Result<String, String> {
        if self.sc.no_stick {
            return Err("this PC was not started from the installer's USB drive".into());
        }
        self.saved_logs.lock().unwrap().push((reason.to_string(), text.to_string()));
        Ok(log_file_name(1_797_000_000, reason))
    }
    fn boot_entry(&self) -> Option<BootEntry> {
        Some(match self.sc.boot_entry.as_str() {
            "once" => BootEntry::OnceOnly { number: 4, why: "the firmware refused the new boot order".into() },
            "none" => BootEntry::None { why: "this PC did not start in UEFI mode".into() },
            _ => BootEntry::Listed { number: 4 },
        })
    }
    fn finish_target(&self, target: &Target, _ok: bool, note: Note) -> Result<(), String> {
        note("removing the build area");
        self.pause(0.6);
        let _ = std::fs::remove_dir_all(&target.work);
        Ok(())
    }

    fn power(&self, off: bool) {
        self.power.lock().unwrap().push(off);
    }
    fn kernel_log(&self, after: u64) -> (Vec<String>, u64) {
        if after == 0 {
            (vec!["[    0.000000] Linux version 6.18.66-anathema (simulated)".into(), "[    0.412345] simple-framebuffer: format=x8r8g8b8, mode=1024x768x32".into(), "[    2.236947] usb 1-1: SerialNumber: 4C530001230512117483".into(), "[    2.300000] nvme0n1: Samsung S4EVNX0M512345, 500 GB".into()], 4)
        } else {
            (vec![], after)
        }
    }
    fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "platform": "sim",
            "scenario": format!("{:?}", self.sc),
            "memory": {"total_mib": self.machine().0, "used_mib": self.mem_used_mib()},
            "cpus": self.machine().1,
            "interfaces": self.ifaces(),
            "disks": self.disks(),
        })
    }
}
