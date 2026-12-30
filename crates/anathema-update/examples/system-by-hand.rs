//! For tests in macOS only, never shipped: one step of the system update at a time (tools/m27/test uses it in a VM).
//! usage: system-by-hand ready LIST.json VERSION | begin | exchange | confirm | undo | settle new|old | record new|old | stage | boxes-in first|again | boxes-out VERSION
//! ROOT: another root than /; SESSION: this start's id; SLOW_MS: wait before each change, so that a power cut can hit any of them.

use anathema_update::state::Paths;
use anathema_update::system::{AppSide, BootFiles, Parts, System};
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let var = |k: &str| std::env::var(k).ok();
    let slow = var("SLOW_MS").and_then(|s| s.parse().ok()).unwrap_or(0);
    let writes = std::cell::Cell::new(0u32);
    let pause = || {
        writes.set(writes.get() + 1);
        std::thread::sleep(Duration::from_millis(slow));
    };
    let s = System {
        paths: Paths::new(var("ROOT").unwrap_or_else(|| "/".into())),
        session: var("SESSION").unwrap_or_default(),
        first_uid: anathema_update::home::FIRST_UID,
        before_write: &pause,
        forget_items: &|_, _| (),
        login_list: &|| (),
        pmset: &|_| None,
        apps: AppSide { boxed: &anathema_update::boxes::in_use, folders: &anathema_update::boxes::folders, running: &anathema_update::boxes::running, ..anathema_update::system::NO_BOXES },
        cards: anathema_update::firmware::NO_CARDS,
    };
    let t = Instant::now();
    let r = match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["ready", list, version] => std::fs::read(list).map_err(|e| e.to_string()).and_then(|b| s.ready(&Parts::parse(&b, version)?)),
        ["exchange"] => s.begin(false).and_then(|_| s.exchange()),
        ["begin"] => s.begin(false),
        ["confirm"] => s.confirm(),
        ["undo"] => s.undo(),
        ["settle", boot @ ("new" | "old")] => s.settle(if boot == "new" { BootFiles::New } else { BootFiles::Old }).map(|x| println!("settled {x:?}")),
        // what the updater writes down once the new boot files are in place, and after its way back
        ["record", way @ ("new" | "old")] => anathema_update::state::read_install(&s.paths).and_then(|i| {
            use anathema_update::state::{install_after_apply, install_after_rollback, write_install};
            let v = s.stage()?.ok_or("no update")?.0;
            write_install(&s.paths, &if way == "new" { install_after_apply(&i, &v, &[]) } else { install_after_rollback(&i)? })
        }),
        // apps' data alone, without an update around it
        ["boxes-in", how] => {
            println!("containers in use: {}", anathema_update::boxes::in_use());
            s.boxes_in(&var("VERSION").unwrap_or("0.1.3".into()), how == "first");
            Ok(())
        }
        ["boxes-out", version] => s.boxes_out(version).then_some(()).ok_or("not all of it".into()),
        ["stage"] => Ok(()),
        _ => Err("see the top of the source for the usage".into()),
    };
    println!("{} {:?} in {:.2} s, {} writes, stage {:?}", a.join(" "), r, t.elapsed().as_secs_f64(), writes.get(), s.stage());
    std::process::exit(r.is_err() as i32);
}
