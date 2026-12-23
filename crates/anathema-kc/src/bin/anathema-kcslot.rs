//! anathema-kcslot XKC NAMES BUNDLE-ID EXE OUT: another build of one kext in its slot of a test collection (tools/m27/test/kextswap).

use anyhow::{bail, Context, Result};

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [xkc, names, bid, exe, out] = &a[..] else { bail!("usage: anathema-kcslot XKC NAMES BUNDLE-ID EXE OUT") };
    let read = |p: &String| std::fs::read(p).with_context(|| format!("reading {p}"));
    let new = anathema_kc::link::relink(&read(xkc)?, &String::from_utf8(read(names)?)?, bid, read(exe)?)?;
    std::fs::write(out, new).with_context(|| format!("writing {out}"))
}
