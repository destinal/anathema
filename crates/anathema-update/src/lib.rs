//! The privileged updater behind Anathema.app. It applies signed system updates (loader, kext
//! collection, kernel files) to the FAT32 EFI system partition of the running install. macOS 27
//! cannot mount FAT here, so everything goes through the `fatfs` crate on the raw partition.
//! An update can also replace system programs on the volume (`programs`).
//! It also replaces Anathema.app itself (`app`), and leaves signed drivers and the wanted macOS build on the ESP
//! for the installer (`drivers`). At the first start it brings the first account's
//! home to what a new account has on macOS 27.3 (`home`). Data that apps kept outside their containers up to 0.1.2 is
//! copied into them (`boxes`).

pub mod app;
pub mod blockdev;
#[cfg(unix)]
pub mod boxes;
pub mod drivers;
pub mod esp;
#[cfg(unix)]
pub mod home;
#[cfg(unix)]
pub mod layer;
pub mod macho;
pub mod manifest;
#[cfg(unix)]
pub mod prepare;
pub mod programs;
pub mod revoked;
#[cfg(unix)]
pub mod settings;
pub mod state;
#[cfg(unix)]
pub mod system;
pub mod trial;
pub mod trustlist;
pub mod updater;
#[cfg(unix)]
pub mod whole;

#[cfg(target_os = "macos")]
pub mod mac;

/// The project's Ed25519 release key (raw 32 bytes, base64). The helper binary only ever uses this.
pub const PUBLIC_KEY_B64: &str = "bo++Osqea+ROdaIokT0764V8K63te7v+SF35kVCUTZw=";

pub fn embedded_key() -> ed25519_dalek::VerifyingKey {
    manifest::parse_key(PUBLIC_KEY_B64).expect("embedded public key is valid")
}
