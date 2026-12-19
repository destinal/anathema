//! Which drives may be written. Every front end goes through `check`, and `write` runs it again right before the
//! first byte, on a fresh listing, so a drive that changed after the person looked (unplugged, swapped, now the
//! system disk) is refused.

use crate::disks::Disk;
use crate::MIN_DRIVE_BYTES;

#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// the disk holding the running system (or one that could not be shown not to)
    System,
    /// a disk inside the machine: only USB drives and cards are offered
    Internal,
    TooSmall { need: u64 },
    /// the drive is not in the listing any more
    Gone,
    /// same name, other model or size than the person confirmed
    Changed,
    /// the confirmation typed does not match the drive's name
    NotConfirmed,
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::System => "system-disk",
            Refusal::Internal => "internal-disk",
            Refusal::TooSmall { .. } => "too-small",
            Refusal::Gone => "disk-gone",
            Refusal::Changed => "disk-changed",
            Refusal::NotConfirmed => "not-confirmed",
        }
    }

    /// In plain words, for the person.
    pub fn text(&self) -> String {
        match self {
            Refusal::System => "That drive is the one this computer runs from, so it was not touched.".into(),
            Refusal::Internal => "That drive is inside this computer. Only USB drives and cards can be used.".into(),
            Refusal::TooSmall { need } => format!("That drive is too small: it needs at least {:.1} GB.", *need as f64 / 1e9),
            Refusal::Gone => "That drive is not plugged in any more.".into(),
            Refusal::Changed => "That drive changed since you picked it. Pick it again.".into(),
            Refusal::NotConfirmed => "The name typed does not match the drive, so nothing was erased.".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Policy {
    /// Let a drive that is not USB or a card through (CLI only, never an app). The system disk is still refused.
    pub allow_fixed: bool,
    /// bytes the image needs
    pub image_len: u64,
}

pub fn check(d: &Disk, p: &Policy) -> Result<(), Refusal> {
    if d.system {
        return Err(Refusal::System);
    }
    if !d.removable && !p.allow_fixed {
        return Err(Refusal::Internal);
    }
    let need = MIN_DRIVE_BYTES.max(p.image_len);
    if d.size < need {
        return Err(Refusal::TooSmall { need });
    }
    Ok(())
}

/// What the person saw when they picked the drive.
#[derive(Debug, Clone, PartialEq)]
pub struct Picked {
    pub id: String,
    pub model: String,
    pub size: u64,
}

impl Picked {
    pub fn of(d: &Disk) -> Picked {
        Picked { id: d.id.clone(), model: d.model.clone(), size: d.size }
    }
}

/// The last gate. `confirm` is what the person typed to agree to the erase; `fresh` is a listing made just now.
pub fn gate<'a>(fresh: &'a [Disk], picked: &Picked, confirm: &str, p: &Policy) -> Result<&'a Disk, Refusal> {
    let d = fresh.iter().find(|d| d.id == picked.id).ok_or(Refusal::Gone)?;
    // the system check comes before everything else: a disk that turned into the system disk is refused as that
    if d.system {
        return Err(Refusal::System);
    }
    if d.size != picked.size || d.model != picked.model {
        return Err(Refusal::Changed);
    }
    check(d, p)?;
    // the name, or the id as a fallback: typed exactly
    if confirm != d.display_name() && confirm != d.id {
        return Err(Refusal::NotConfirmed);
    }
    Ok(d)
}
