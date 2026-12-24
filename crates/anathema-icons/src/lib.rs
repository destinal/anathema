//! Icons at the first login. macOS draws an app's icon the first time an account needs it. On a PC without a graphics card
//! that keeps the processor busy for minutes, and the icons appear one by one. This crate has macOS draw the icons of its
//! own apps once, before anybody logs in (on the installer stick, else at the login window), and gives every account that
//! never had an index one that names those pictures.
pub mod ident;
pub mod index;
#[cfg(target_os = "macos")]
pub mod job;
pub mod plan;
