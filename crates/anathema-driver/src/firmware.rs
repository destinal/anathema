//! `firmware`: puts a card's firmware onto an installed system that could not fetch it when macOS was installed.
//! Whoever asks sends bytes, and only bytes count: each file is known by its SHA-256 in the list built into this program.
//! Its name and folder come from that list, never from the caller; one file the list doesn't have, and nothing is written.

use crate::engine::{Answer, Bad, Engine, Peer, Proof, World};
use crate::files::Files;
use anathema_firmware::{complete, sha256, write, Item};
pub use anathema_firmware::List;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::Path;

/// `sent` in its folders below `root`, after the password.
pub fn add<W: World>(e: &Engine<W>, list: &List, root: &Path, owner: (u32, u32), peer: &Peer, sent: &Files, proof: &Proof, tell: &mut dyn FnMut(&str)) -> Answer {
    e.admin(peer)?;
    let no = |why: &str| Err(Bad("not-firmware", json!({"detail": why})));
    let mut all: Vec<Item> = Vec::new();
    let mut seen = BTreeSet::new();
    for (_, bytes) in sent.iter() {
        let sha = sha256(bytes);
        let Some((sha, places)) = list.get(&sha) else { return no("a file that is not in the list") };
        if seen.insert(sha) {
            all.extend(places.iter().map(|p| (p, sha, bytes.as_slice())));
        }
    }
    let parts: BTreeSet<&str> = all.iter().filter_map(|(p, ..)| p.part).collect();
    if parts.is_empty() {
        return no("no firmware in it");
    }
    if !complete(&all) {
        return no("without its licence");
    }
    let _work = e.work.lock().unwrap_or_else(|e| e.into_inner());
    tell("password");
    let parts = parts.into_iter().collect::<Vec<_>>().join(" and the ");
    e.world.password(peer, proof, &format!("Anathema wants to add the firmware for the {parts}.")).map_err(|c| Bad(c, json!({})))?;
    tell("writing");
    let _changes = e.changing();
    write(root, owner, &all, &|| ()).map_err(crate::engine::internal)?;
    Ok(json!({"files": all.len()}))
}
