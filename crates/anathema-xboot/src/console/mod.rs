//! The loader's remote console: m1n1 1.9.9's proxy protocol over COM1 and USB serial adapters, plus a typed
//! console, while the loader runs (until boot services end). Everything here is plain code tested on the host;
//! the channels and the hardware access live in the UEFI part of main.rs.

pub mod cmd;
pub mod config;
pub mod gz;
pub mod human;
pub mod proto;
pub mod usbser;
pub mod wake;
