//! What the Terminal tool and the window after a trial say. Plain sentences: many who read them never typed a command.

use serde_json::Value;

pub const AFTER_RETRY: &str = "Restart this PC to try it. If the screen stays black, hold the power button until the PC turns off, then turn it on again: that start is without the driver.";

pub const WARNING: &str = "This driver is not from Anathema. It will have full control of this PC, including your files and passwords.\nAdd it only if you trust its maker.";

fn names(v: &Value) -> String {
    let n: Vec<&str> = v["names"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let more = v["count"].as_u64().unwrap_or(0).saturating_sub(n.len() as u64);
    if more > 0 { format!("{} and {more} more", n.join(", ")) } else { n.join(", ") }
}

/// Said at the check: `other` is a driver that is already there under this name, with another id.
pub fn same_name(other: &Value) -> String {
    let name = other["name"].as_str().unwrap_or("?");
    let whose = if other["builtin"] == true { "Anathema has its own driver" } else { "You have already added a driver" };
    format!("Note:     {whose} called {name} ({}). This is a different one.", other["id"].as_str().unwrap_or("?"))
}

/// Why a file can't be added.
pub fn refused(v: &Value) -> String {
    let n = names(v);
    match v["code"].as_str().unwrap_or("") {
        "arm64-only" => "It is made for Apple silicon only. This PC needs a version for Intel Macs (x86_64).".into(),
        "not-a-driver" => "This is not a driver (a kernel extension, .kext).".into(),
        "several" => format!("There is more than one driver in this file: {n}. Unpack it and choose one."),
        "none" => "There is no driver (.kext) in this file.".into(),
        // what exactly is wrong stays in the answer's `names`: it means nothing to most people
        "damaged" => "This file is damaged. Download it again.".into(),
        "too-big" => "This driver is too big to add. Nothing was changed.".into(),
        "apple" => "Apple's own drivers come only with macOS 27.3.".into(),
        "protected" => "This driver protects macOS and only comes with Anathema.".into(),
        "patcher" => "It changes macOS while it runs (Lilu and its plug-ins). Anathema doesn't support that.".into(),
        "missing-functions" if v["count"] == 1 => format!("It doesn't fit macOS 27.3: a function is missing ({n})."),
        "missing-functions" => format!("It doesn't fit macOS 27.3: {} functions are missing ({n}).", v["count"]),
        "needs-other" => format!("It needs another driver that isn't here: {n}."),
        "class-clash" => format!("It uses a name that another driver already has: {n}."),
        "already-added" => "Exactly this driver is already in use.".into(),
        "descriptions-full" => "There is no room for another driver's description. Remove an added driver first.".into(),
        _ => format!("It can't be joined with macOS 27.3's kernel ({n})."),
    }
}

/// An answer with `ok: false`.
pub fn fault(v: &Value) -> String {
    match v["code"].as_str().unwrap_or("") {
        "cancelled" => "Cancelled. Nothing was changed.".into(),
        "password" => "The password wasn't accepted. Nothing was changed.".into(),
        "sandboxed" => "A program in a sandbox can't use the driver manager.".into(),
        "not-admin" => "Only an administrator of this PC can add or remove drivers.".into(),
        "check-first" => "Check the file again first.".into(),
        "refused" => refused(&v["refused"]),
        "no-parts" => "This installation can't add drivers yet. Update Anathema to 0.1.3 or newer first.".into(),
        "parts-other" => "This version of Anathema came without the files for adding drivers. In the Anathema app, open General, then Software Update, and choose Go Back. Then add the driver again.".into(),
        "no-room" => format!("There is not enough room on the boot partition: {} MB needed, {} MB free.", v["needed_mb"], v["free_mb"]),
        "disk-full" => "The macOS drive is full. Free some space and try again. Nothing was changed.".into(),
        "update-waiting" => "An update is waiting for a restart. Restart first, then try again.".into(),
        "boot-partition-open" => "Anathema's boot partition is open. Eject the drive called EFI and try again.".into(),
        "boot-partition-read-only" => "Anathema's boot partition is open and can't be written to. Eject the drive called EFI and try again.".into(),
        "no-boot-partition" => "Anathema's boot partition wasn't found.".into(),
        "not-in-trial" => "\"keep\" works only while the driver is being tried, after the restart.".into(),
        "trial-running" => "Another driver is being tried right now. Keep or remove it first.".into(),
        "nothing-left-out" => "No new driver of this PC is turned off. To use drivers again that were left out after bad starts, type: anathema-driver use-all".into(),
        "unknown-driver" => "There is no added driver with this name. This shows them all: anathema-driver list".into(),
        "several-named" => format!("More than one driver has this name. Say which one by its id: {}", v["ids"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
        "all-in-use" => "No drivers are left out of this start.".into(),
        "busy" => "Another change is being made right now. Try again in a minute.".into(),
        "too-big" => refused(v),
        c => format!("Something went wrong ({c} {}). Nothing was changed.", v["detail"].as_str().unwrap_or("")),
    }
}

/// Said behind the state of a driver that runs. Without it people would call a driver good that did nothing.
pub fn unused(d: &Value) -> String {
    match d["device_has"]["name"].as_str() {
        // one that is being removed needs no advice any more
        _ if d["running"] != true || d["in_use"] != false || d["state"] == "removing" => String::new(),
        Some(ours) => format!(" (but it didn't take its device: {ours} runs it)"),
        None => " (but no device of this PC uses it)".into(),
    }
}

/// One line for a driver of the list.
pub fn state(d: &Value) -> &'static str {
    match d["state"].as_str().unwrap_or("") {
        "waiting-for-restart" => "will be tried after the next restart",
        "set-aside" => "not in use: Anathema has its own, as new or newer",
        "on-trial" => "being tried now; without \"keep\" the next restart is without it",
        "trial-over" => "was tried, not kept; not in use",
        "trial-failed" => "the start with it didn't work or ended suddenly; not in use",
        "kept" if d["running"] == true => "in use",
        "kept" => "in use after the next restart",
        "off-after-update" if d["reason"] == "parts-other" => "switched off by an update; once drivers can be added again, add it again from its file",
        "off-after-update" => "switched off by an update that it doesn't fit; look for a newer version of it",
        "off-bad-starts" if d["running"] == true => "the PC went down suddenly three times with it; off after the next restart",
        "off-bad-starts" if d["reason"] == "ended-suddenly" => "switched off: the PC went down suddenly three times with it",
        "off-bad-starts" => "switched off: the PC failed to start with it twice",
        "removing" => "removed; gone after the next restart",
        _ => "unknown",
    }
}

/// Said before [`after_try`] when `new` took the place of one that still waited for its restart.
pub fn replaced_waiting(old: &str, new: &str) -> String {
    format!("{old} was waiting to be tried. {new} replaces it.")
}

/// What to say after `try`.
pub fn after_try(name: &str) -> String {
    format!("{name} is ready. Restart now to try it.\n\nAfter the restart: if it works, open Terminal and type\n    anathema-driver keep {}\nIf you do nothing, the next restart is without it. If the PC hangs or doesn't start, hold the power button until it is off, then switch it on again: it then starts without it.", quoted(name))
}

pub fn quoted(name: &str) -> String {
    if name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) { name.into() } else { format!("'{}'", name.replace('\'', "'\\''")) }
}

/// Title and text of the window after login, if there is something to say, and whether something went wrong.
pub fn window(state: &Value) -> Option<(String, String, bool)> {
    let all = state["drivers"].as_array()?;
    if let Some(d) = all.iter().find(|d| d["state"] == "on-trial") {
        let n = d["name"].as_str().unwrap_or("");
        let so_far = match d["device_has"]["name"].as_str() {
            _ if d["in_use"] != false => String::new(),
            Some(ours) => format!("It didn't take its device so far: {ours} runs it.\n\n"),
            None => "No device of this PC uses it so far.\n\n".into(),
        };
        return Some((format!("You are trying the driver {n}"), format!("{so_far}Does it work? Then open Terminal and type:\n\nanathema-driver keep {}\n\nIf you do nothing, the next restart is without it.", quoted(n)), false));
    }
    if state["left_out"]["new"] == true {
        return left_out(&state["left_out"]);
    }
    let n = &state["notice"];
    let name = n["name"].as_str().filter(|_| state["notice_new"] == true)?;
    let code = n["code"].as_str()?;
    let more: Vec<&str> = n["more"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let one = more.is_empty();
    let text = match code {
        "trial-failed" => "The start with this driver didn't work or ended suddenly, so the driver is off again. Nothing else was changed.",
        "set-aside" if one => "This version of Anathema has its own driver that is as new or newer, so the one you added was set aside.",
        "set-aside" => "This version of Anathema has its own drivers that are as new or newer, so the ones you added were set aside.",
        "trial-over" => "You tried this driver and didn't keep it. It is not in use any more. To use it, add it again from its file.",
        // the driver may be fine: another version of it would be refused too
        "off-after-update" if all.iter().any(|d| d["id"] == n["id"] && d["reason"] == "parts-other") => {
            "The update came without the files for adding drivers, so what you added was switched off. To use it again, open General, then Software Update, in the Anathema app and choose Go Back."
        }
        "off-after-update" if one => "It doesn't fit the updated system and was switched off. Look for a newer version of it.",
        "off-after-update" => "Together they don't fit the updated system and were switched off. Look for newer versions of them.",
        "off-bad-starts" if all.iter().any(|d| d["id"] == n["id"] && d["reason"] == "ended-suddenly") => match one {
            true => "The PC went down suddenly three times in a row while it was in use. It is off after the next restart.",
            false => "The PC went down suddenly three times in a row while they were in use. They are off after the next restart.",
        },
        "off-bad-starts" if one => "The PC failed to start with it twice, so it was switched off.",
        "off-bad-starts" => "The PC failed to start with them twice, so they were all switched off. One of them may still be good: add them again one at a time.",
        "rejoined" => "Your added drivers were fitted to the updated system. They are in use after the next restart.",
        _ => return None,
    };
    let title = match more.split_last() {
        None => format!("Driver {name}"),
        Some((last, [])) => format!("Drivers {name} and {last}"),
        Some((last, rest)) => format!("Drivers {name}, {} and {last}", rest.join(", ")),
    };
    Some((title, text.into(), !matches!(code, "trial-over" | "rejoined" | "set-aside")))
}

/// While the start that couldn't be noted as a good one still runs.
pub fn untold(code: &str) -> String {
    let how = if code == "boot-partition-read-only" { "is mounted, and nothing can be written to it" } else { "is in use by another program" };
    format!("Anathema couldn't note that this start went well: its boot partition {how}. Eject the drive called EFI before you restart. Otherwise the next start is without the drivers Anathema added, and there may be no network in it.")
}

pub fn listed(all: &[&str]) -> String {
    match all.split_last() {
        None => String::new(),
        Some((one, [])) => one.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// Why this start is without some drivers. There may be no network in it: all that is to be done stands here.
pub fn left_out(l: &Value) -> Option<(String, String, bool)> {
    let names = |k: &str| listed(&l[k].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>());
    let off = names("off");
    // those come back by themselves, the ones in `off` don't
    let back: Vec<&str> = l["drivers"].as_array().into_iter().flatten().filter_map(Value::as_str)
        .filter(|d| l["why"] == "stay" || !l["off"].as_array().is_some_and(|o| o.iter().any(|o| o == d))).collect();
    let (mut what, added) = (listed(&back), names("added"));
    if !added.is_empty() {
        what += &format!(". It is also without {added}, which you added");
    }
    let by_hand = "open Terminal and type:\n\nanathema-driver use-all\n\nThen restart. Or open Anathema in Applications and click Turn On.";
    let untold = l["untold"].as_str().map(|_| "The last start got as far as the desktop, but Anathema couldn't note that: its boot partition was mounted, and nothing could be written to it.");
    let (title, text, wrong) = match l["why"].as_str()? {
        "once" if untold.is_some() => (
            "This start is without some drivers".into(),
            format!("{} So this one leaves out the drivers for {what}. There may be no network and no sound.\n\nThe next restart uses them again. If a drive called EFI is open, eject it before: otherwise they stay off after that until you turn them on.", untold?),
            true,
        ),
        "stay" if untold.is_some() => (
            "Some drivers are off".into(),
            format!("{} It was the second start in a row that didn't count, so the drivers for {what} are off until you turn them on. There may be no network and no sound.\n\nIf a drive called EFI is open, eject it first. To turn the drivers on, {by_hand}", untold?),
            true,
        ),
        "twice" => return Some((
            "Some drivers are off".into(),
            format!("macOS stopped more than once while it was starting, and the drivers for {off} are the likely cause. They are off until you turn them on. Everything else is in use.\n\nTo turn them on, {by_hand} If macOS then stops twice in a row again, they are off again."),
            true,
        )),
        "once" => (
            "This start is without some drivers".into(),
            format!("The last start didn't get as far as the desktop, or the PC lost its power in it. This one leaves out the drivers for {what}. There may be no network and no sound.\n\nYou don't have to do anything: the next restart uses them again. If that one goes wrong too, they stay off until you turn them on."),
            true,
        ),
        "was" => (
            "All drivers are in use again".into(),
            "The last start left some drivers out, because the one before it didn't get as far as the desktop, or the PC lost its power in it.\n\nYou don't have to do anything. If this start goes wrong too, they stay off until you turn them on.".into(),
            false,
        ),
        "stay" => (
            "Some drivers are off".into(),
            format!("Twice this PC didn't get as far as the desktop with all drivers, or it was turned off or lost its power before that. The drivers for {what} are off until you turn them on. There may be no network and no sound.\n\nTo turn them on, {by_hand}"),
            true,
        ),
        _ => (
            "This start is without some drivers".into(),
            format!("macOS stopped several times in a row while it was starting. This start leaves out the drivers for {what}.\n\nYou don't have to do anything: the next restart uses them again."),
            true,
        ),
    };
    let more = if off.is_empty() || l["why"] == "stay" { String::new() } else { format!("\n\nThe drivers for {off} stay off after that. To turn them on, {by_hand}") };
    Some((title, text + &more, wrong))
}

#[cfg(test)]
mod tests {
    use super::window;
    use serde_json::json;

    #[test]
    fn a_damaged_file_is_said_without_the_parsers_words() {
        let v = json!({"code": "damaged", "count": 1, "names": ["no zip end of central directory"]});
        assert_eq!(super::refused(&v), "This file is damaged. Download it again.");
    }

    #[test]
    fn only_a_driver_that_was_switched_off_gets_a_warning() {
        let trial = json!({"drivers": [{"id": "x", "name": "X", "state": "on-trial", "in_use": true}]});
        assert!(!window(&trial).unwrap().2);
        for (code, wrong) in [("trial-failed", true), ("off-bad-starts", true), ("off-after-update", true), ("trial-over", false), ("rejoined", false), ("set-aside", false)] {
            let state = json!({"drivers": [], "notice_new": true, "notice": {"id": "x", "name": "X", "code": code}});
            assert_eq!(window(&state).unwrap().2, wrong, "{code}");
        }
    }

    #[test]
    fn an_update_without_the_files_blames_no_driver() {
        let said = |reason: &str| {
            let d = json!({"id": "x", "name": "X", "state": "off-after-update", "reason": reason});
            let state = json!({"drivers": [d], "notice_new": true, "notice": {"id": "x", "name": "X", "code": "off-after-update"}});
            (window(&state).unwrap().1, super::state(&d))
        };
        let (long, short) = said("parts-other");
        assert!(long.contains("Go Back") && !long.contains("newer version") && !short.contains("newer version"), "{long} {short}");
        let (long, short) = said("missing-functions");
        assert!(long.contains("newer version") && short.contains("newer version"), "{long} {short}");
    }

    #[test]
    fn a_window_names_every_driver_it_is_about() {
        let window = |more: &[&str]| {
            let state = json!({"drivers": [], "notice_new": true, "notice": {"id": "x", "name": "X", "more": more, "code": "set-aside"}});
            super::window(&state).unwrap()
        };
        assert_eq!(window(&[]).0, "Driver X");
        let two = window(&["Y"]);
        assert!(two.0 == "Drivers X and Y" && two.1.contains("the ones you added were set aside"), "{two:?}");
        assert_eq!(window(&["Y", "Z"]).0, "Drivers X, Y and Z");
    }
}
