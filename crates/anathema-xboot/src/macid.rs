//! The optional generated hardware identity (`\anathema\xmacid`): a serial number, a logic board serial (MLB), a ROM
//! value and the model they belong to. Off unless the graphical installer was asked for it, behind a warning the user
//! confirmed (tools/m27/gui/README.md); without the file the system keeps its honest values (no serial, model
//! Anathema1,1, no MLB or ROM).
//!
//! The values are random, made once per installation and kept on the ESP, so they stay the same on every start. They
//! are never taken from a real machine. They only follow the public field layout of Intel Mac serials and MLBs
//! (OpenCorePkg's Utilities/macserial/FORMAT.md, and its AppleModels data for the model, board-id and product codes),
//! so a collision with a real device cannot be ruled out. Nothing here checks a value against any server.
//!
//! The loader hands them to macOS as an Intel Mac's firmware does: `serial-number`, `model` and `board-id` on the
//! device tree root (the IOPlatformExpertDevice; AnathemaACPIPlatform turns `serial-number` into
//! IOPlatformSerialNumber), and MLB and ROM in /chosen, which AnathemaACPIPlatform stores as the NVRAM variables
//! 4D1EDE05-38C7-4A6A-9CC6-4BCCA8B38C14:MLB and :ROM (the names are longer than a device tree property name).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// The NVRAM GUID of the MLB and ROM variables.
pub const NVRAM_GUID: &str = "4D1EDE05-38C7-4A6A-9CC6-4BCCA8B38C14";

/// Apple's base 34: digits and capitals without I and O.
const BASE34: &[u8; 34] = b"0123456789ABCDEFGHJKLMNPQRSTUVWXYZ";
/// Serial year characters, two per year (first and second half), for years ending in 0..9.
const YEAR_PAIRS: [&[u8; 2]; 10] = [b"CD", b"FG", b"HJ", b"KL", b"MN", b"PQ", b"RS", b"TV", b"WX", b"YZ"];
/// Serial week characters for weeks 1..26 of a half year.
const WEEKS: &[u8; 26] = b"123456789CDFGHJKLMNPQRTVWX";

/// One model the generator can make an identity for.
pub struct Model {
    pub id: &'static str,
    pub board_id: &'static str,
    /// manufacturing locations used in serials and MLBs of this kind of Mac
    locations: &'static [&'static str],
    /// the serial's last four characters (product code)
    products: &'static [&'static str],
    /// the MLB's board code (EEEE)
    boards: &'static [&'static str],
    years: (u32, u32),
    /// the first week of the first year (the model's release)
    first_week: u32,
}

/// The 2020 27-inch iMac: the last Intel iMac, a desktop like the PCs this runs on.
pub const IMAC20_1: Model = Model {
    id: "iMac20,1",
    board_id: "Mac-CFF7D910A743CAAF",
    locations: &["C02", "C07", "D25"],
    products: &["PN5T", "PN5Y", "PN5X", "PN5W", "PN5V", "PN78", "PN7D", "PN77", "PN7C"],
    boards: &["PHC1", "PHCD"],
    years: (2020, 2022),
    first_week: 31,
};

pub const MODELS: &[&Model] = &[&IMAC20_1];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacId {
    pub model: &'static Model,
    pub serial: String,
    pub mlb: String,
    pub rom: [u8; 6],
}

impl core::fmt::Debug for Model {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.id)
    }
}
impl PartialEq for Model {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id
    }
}
impl Eq for Model {}

fn pick<'a, T>(next: &mut dyn FnMut() -> u64, from: &'a [T]) -> &'a T {
    &from[(next() % from.len() as u64) as usize]
}

fn b34(c: u8) -> Option<usize> {
    BASE34.iter().position(|&b| b == c)
}

/// The 17-character MLB checksum (FORMAT.md): odd places count three times, even ones once, the sum of the base 34
/// values is a multiple of 34.
fn mlb_sum(mlb: &[u8]) -> Option<usize> {
    let mut sum = 0;
    for (i, &c) in mlb.iter().enumerate() {
        sum += if i & 1 == mlb.len() & 1 { 3 } else { 1 } * b34(c)?;
    }
    Some(sum)
}

/// Makes a new identity for `model` from a random source (the installer passes the OS's random numbers).
pub fn generate(model: &'static Model, next: &mut dyn FnMut() -> u64) -> MacId {
    let years = model.years.1 - model.years.0 + 1;
    let year = model.years.0 + (next() % years as u64) as u32;
    let first = if year == model.years.0 { model.first_week } else { 1 };
    let week = first + (next() % (53 - first) as u64) as u32; // 1..=52
    let half = (week > 26) as usize;

    let mut serial = String::new();
    serial.push_str(pick(next, model.locations));
    serial.push(YEAR_PAIRS[(year % 10) as usize][half] as char);
    serial.push(WEEKS[(week - 1 - 26 * half as u32) as usize] as char);
    for _ in 0..3 {
        serial.push(*pick(next, BASE34) as char);
    }
    serial.push_str(pick(next, model.products));

    // the board is made a few weeks before the Mac
    let mlb_week = week.saturating_sub(1 + (next() % 4) as u32).max(1);
    let mut mlb = String::new();
    mlb.push_str(pick(next, model.locations));
    mlb.push_str(&format!("{}{:02}", year % 10, mlb_week));
    for _ in 0..3 {
        mlb.push((b'0' + (next() % 10) as u8) as char);
    }
    for _ in 0..2 {
        mlb.push(*pick(next, BASE34) as char);
    }
    mlb.push_str(pick(next, model.boards));
    let c15 = (next() % 34) as usize;
    mlb.push(BASE34[c15] as char);
    // the last place (16, even, counted once in a 17-long MLB) makes the sum a multiple of 34
    let partial: usize = mlb.bytes().enumerate().map(|(i, c)| if i & 1 == 1 { 3 } else { 1 } * b34(c).unwrap_or(0)).sum();
    mlb.push(BASE34[(34 - partial % 34) % 34] as char);

    let mut rom = [0u8; 6];
    let r = next().to_le_bytes();
    rom.copy_from_slice(&r[..6]);
    // a unicast, globally administered address, as a Mac's ROM value (its first network port's address) is
    rom[0] &= 0xfc;
    MacId { model, serial, mlb, rom }
}

/// Year and week a serial says, if it is a well formed 12-character serial of `model`.
fn serial_date(model: &Model, s: &[u8]) -> Option<(u32, u32)> {
    if s.len() != 12 || !model.locations.iter().any(|l| l.as_bytes() == &s[..3]) {
        return None;
    }
    if !model.products.iter().any(|p| p.as_bytes() == &s[8..]) || s[5..8].iter().any(|&c| b34(c).is_none()) {
        return None;
    }
    let (digit, half) = YEAR_PAIRS.iter().enumerate().find_map(|(d, p)| p.iter().position(|&c| c == s[3]).map(|h| (d as u32, h as u32)))?;
    let year = (model.years.0..=model.years.1).find(|y| y % 10 == digit)?;
    let week = WEEKS.iter().position(|&c| c == s[4])? as u32 + 1 + 26 * half;
    let first = if year == model.years.0 { model.first_week } else { 1 };
    (week >= first).then_some((year, week))
}

fn mlb_ok(model: &Model, m: &[u8]) -> bool {
    m.len() == 17
        && model.locations.iter().any(|l| l.as_bytes() == &m[..3])
        && m[3..9].iter().all(u8::is_ascii_digit)
        && model.boards.iter().any(|b| b.as_bytes() == &m[11..15])
        && mlb_sum(m).is_some_and(|s| s % 34 == 0)
}

impl MacId {
    /// Whether every value has the form `generate` gives it.
    pub fn valid(&self) -> bool {
        serial_date(self.model, self.serial.as_bytes()).is_some() && mlb_ok(self.model, self.mlb.as_bytes()) && self.rom[0] & 1 == 0
    }

    /// The file's text.
    pub fn render(&self) -> String {
        let rom: String = self.rom.iter().map(|b| format!("{b:02x}")).collect();
        format!(
            "# A generated hardware identity, for software testing only (made by the installer once; see\n\
             # tools/m27/gui/README.md). Delete this file to go back to the system's own values.\n\
             model={}\nboard-id={}\nserial={}\nmlb={}\nrom={rom}\n",
            self.model.id, self.model.board_id, self.serial, self.mlb
        )
    }

    /// Reads the file. None unless every field is there, belongs to a known model and is well formed: a damaged
    /// or hand-edited file means no identity at all, not half of one.
    pub fn parse(text: &str) -> Option<MacId> {
        let field = |k: &str| {
            text.lines().map(str::trim).find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).map(str::trim)
        };
        let model = *MODELS.iter().find(|m| Some(m.id) == field("model"))?;
        if field("board-id")? != model.board_id {
            return None;
        }
        let hex = field("rom")?;
        if hex.len() != 12 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let mut rom = [0u8; 6];
        for (i, b) in rom.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
        }
        let id = MacId { model, serial: field("serial")?.into(), mlb: field("mlb")?.into(), rom };
        id.valid().then_some(id)
    }

    /// Properties for the device tree root (they replace `model`).
    pub fn root_props(&self) -> Vec<(&'static str, Vec<u8>)> {
        let z = |s: &str| {
            let mut v = s.as_bytes().to_vec();
            v.push(0);
            v
        };
        alloc::vec![("model", z(self.model.id)), ("board-id", z(self.model.board_id)), ("serial-number", z(&self.serial))]
    }

    /// Properties for /chosen, which AnathemaACPIPlatform moves into NVRAM.
    pub fn chosen_props(&self) -> Vec<(&'static str, Vec<u8>)> {
        alloc::vec![("anathema-mlb", self.mlb.as_bytes().to_vec()), ("anathema-rom", self.rom.to_vec())]
    }
}
