//! anathema-kextld: link clang's x86_64 kernel objects into a kext executable (what `ld -kext` does on a Mac).
//!
//! usage: anathema-kextld -o OUT [--map] [--slot SEG=SIZE,...] OBJ.o [OBJ.o ...]
//!   --map   print the exports, imports and relocation counts to stdout
//!   --slot  test builds: segments of exactly these sizes (hex) and kmod_info first, so that one build can take the place
//!           of another in a running test VM; also from ANATHEMA_KEXTLD_SLOT, as a kext's build.sh passes no options on

use anyhow::{bail, Result};

fn main() -> Result<()> {
    let mut out = None;
    let mut map = false;
    let mut slot = std::env::var("ANATHEMA_KEXTLD_SLOT").ok().filter(|s| !s.is_empty());
    let mut objs = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-o" => out = args.next(),
            "--map" => map = true,
            "--slot" => slot = args.next(),
            "-h" | "--help" => {
                println!("usage: anathema-kextld -o OUT [--map] [--slot SEG=SIZE,...] OBJ.o [OBJ.o ...]");
                return Ok(());
            }
            s if s.starts_with('-') => bail!("unknown option {s}"),
            _ => objs.push(a),
        }
    }
    let Some(out) = out else { bail!("no -o OUT") };
    if objs.is_empty() {
        bail!("no input objects");
    }
    let (img, r) = anathema_kc::kextld::link_files_slot(&objs, slot.as_deref().map(anathema_kc::kextld::parse_slot).transpose()?.as_ref())?;
    std::fs::write(&out, &img)?;
    if map {
        for (n, v) in &r.exports {
            println!("export {v:#010x} {n}");
        }
        for n in &r.imports {
            println!("import {n}");
        }
    }
    eprintln!(
        "anathema-kextld: {out}: {} bytes, {} exports, {} imports, {} locals, {} GOT slots ({} loads relaxed to lea), {} external and {} local relocations, {} duplicate strings merged{}",
        img.len(),
        r.exports.len(),
        r.imports.len(),
        r.locals,
        r.got_slots,
        r.got_relaxed,
        r.ext_relocs,
        r.local_relocs,
        r.strings_merged,
        if r.lea_to_got > 0 { format!(", {} lea rewritten to GOT loads", r.lea_to_got) } else { String::new() }
    );
    Ok(())
}
