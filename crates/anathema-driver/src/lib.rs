//! The driver manager's engine. Whoever is asked for a password sees which driver it is for; whoever adds one gets a start
//! on trial first; and a PC with an added driver that doesn't work starts without it the next time. What a driver does
//! once it runs nobody here can say: it is part of the kernel then.
//!
//! The way of a driver: [`unpack`] finds it in what was sent, in a child without rights; anathema-kc's `add` says whether
//! it fits; [`engine`] keeps the checked bytes, asks for the password, joins the collection; [`boot`] puts it beside
//! xkc.bin. The interface for the app and the Terminal tool is docs/driver-manager.md.

pub mod boot;
#[cfg(unix)]
pub mod cli;
pub mod engine;
pub mod files;
#[cfg(unix)]
pub mod firmware;
#[cfg(unix)]
pub mod later;
pub mod listed;
pub mod login;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod reached;
#[cfg(unix)]
pub mod serve;
pub mod store;
pub mod unpack;
pub mod words;
