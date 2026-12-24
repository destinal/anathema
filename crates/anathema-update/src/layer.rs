//! The Metal layer and its drivers, which an update of the whole system brings. AnathemaAccel in the kext collection uses
//! only the folders with its own build's mark in their names, so the folders of two builds lie side by side: the new
//! ones are whole and on the drive before the first boot file changes, and going back, by whoever, needs only the
//! boot files. A mark's folders go away once no collection on the boot partition has it any more.
//!
//! The installer lays the same folders out (anathema-rootapply, `metal_folders` and `metal_check`).

use crate::state::log_line;
use crate::system::{swap, System};
use crate::updater::{fe, open_fs, Updater, PENDING};
use crate::{programs::sync_dir, system::Stage};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{chown, symlink, DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

const VULKAN: &str = "/Library/Anathema/Vulkan-";
const METAL: &str = "/Library/Anathema/Metal-";
/// what the shader job makes; new ones start empty
const SHADERS: &str = "/Library/Anathema/Shaders-";
const BUNDLE: &str = "/System/Library/Extensions/AnathemaMetal-";
/// launchd's file for the shader job. There is one, which names a mark, so it changes places like a system file.
pub(crate) const JOB: &str = "/Library/LaunchDaemons/net.summyt.anathema.metalshaders.plist";
const FILES_MAX: usize = 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub mark: String,
    pub files: Vec<LayerFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerFile {
    pub path: String,
    /// of a file; none for a link
    #[serde(default)]
    pub sha256: Option<String>,
    /// the name of a file or link beside it
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub mode: u32,
}

fn mark_ok(m: &str) -> bool {
    m.len() == 16 && m.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn folders(mark: &str) -> [String; 4] {
    [format!("{VULKAN}{mark}"), format!("{METAL}{mark}"), format!("{SHADERS}{mark}"), format!("{BUNDLE}{mark}.bundle")]
}

/// The marks a kext collection asks for: AnathemaAccel names its drivers' folder.
pub fn marks_in(b: &[u8], out: &mut BTreeSet<String>) {
    let name = VULKAN.as_bytes();
    // a rare letter first: a collection has over 100 MB
    for i in b.iter().enumerate().filter(|(_, c)| **c == b'V').map(|x| x.0) {
        let Some(from) = i.checked_sub(VULKAN.len() - "Vulkan-".len()) else { continue };
        if b[from..].starts_with(name) {
            let m = b.get(from + name.len()..from + name.len() + 16).and_then(|m| std::str::from_utf8(m).ok());
            out.extend(m.filter(|m| mark_ok(m)).map(String::from));
        }
    }
}

impl Layer {
    pub(crate) fn check(&self) -> Result<(), String> {
        if !mark_ok(&self.mark) || self.files.len() > FILES_MAX {
            return Err("the Metal layer has no mark".into());
        }
        let ours = folders(&self.mark);
        let mut seen = BTreeSet::new();
        for f in &self.files {
            let inside = ours.iter().any(|d| *d != ours[2] && f.path.strip_prefix(d.as_str()).is_some_and(|r| r.starts_with('/')));
            let plain = f.path.split('/').skip(1).all(|c| !c.is_empty() && c != "." && c != "..") && !f.path.chars().any(char::is_control);
            // APFS ignores case
            if !inside || !plain || !seen.insert(f.path.to_lowercase()) {
                return Err(format!("{} is not a place in the Metal layer, or there twice", f.path));
            }
            let ok = match (&f.sha256, &f.link) {
                (Some(h), None) => h.len() == 64 && f.mode & !0o755 == 0 && f.mode & 0o400 != 0,
                (None, Some(l)) => !l.contains('/') && self.files.iter().any(|x| x.path != f.path && Some(x.path.as_str()) == f.path.rsplit_once('/').map(|d| format!("{}/{l}", d.0)).as_deref()),
                _ => false,
            };
            if !ok {
                return Err(format!("{}: bad entry", f.path));
            }
        }
        // without one of these AnathemaAccel draws in software
        let [vulkan, metal, _, bundle] = &ours;
        for want in [format!("{vulkan}/lib/libvulkan_virtio.dylib"), format!("{vulkan}/lib/libvulkan_lvp.dylib"), format!("{metal}/metalshaders"), format!("{metal}/pipelines.txt"), format!("{bundle}/Contents/MacOS/AnathemaMetalGate"), format!("{bundle}/Contents/Frameworks/libanametal.dylib")] {
            if !self.files.iter().any(|f| f.path == want && f.sha256.is_some()) {
                return Err(format!("the Metal layer is not whole: {want} is missing"));
            }
        }
        Ok(())
    }

    /// The folder `top` and what belongs into it, by path.
    fn tree(&self, top: &str) -> BTreeMap<PathBuf, Option<&LayerFile>> {
        let mut t = BTreeMap::from([(PathBuf::new(), None)]);
        for f in &self.files {
            let Ok(r) = Path::new(&f.path).strip_prefix(top) else { continue };
            for d in r.ancestors().skip(1) {
                t.insert(d.into(), None);
            }
            t.insert(r.into(), Some(f));
        }
        t
    }
}

fn me() -> u32 {
    // SAFETY: no arguments; the helper is root
    unsafe { libc::geteuid() }
}

fn own(p: &Path) -> Result<(), String> {
    chown(p, Some(me()), (me() == 0).then_some(0)).map_err(fe)
}

/// Only root can change it, and it is no link: the layer takes a driver from no other place.
fn safe(p: &Path) -> Result<fs::Metadata, String> {
    let m = fs::symlink_metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
    if m.uid() != me() || !m.is_symlink() && m.mode() & 0o022 != 0 {
        return Err(format!("{} can be changed by others than root", p.display()));
    }
    Ok(m)
}

/// Everything below `p`, `p` itself as "".
fn below(p: &Path, r: &Path, out: &mut BTreeMap<PathBuf, fs::Metadata>) -> Result<(), String> {
    let at = if r.as_os_str().is_empty() { p.into() } else { p.join(r) };
    let m = safe(&at)?;
    let dir = m.is_dir();
    out.insert(r.into(), m);
    if dir {
        for e in fs::read_dir(&at).map_err(fe)? {
            below(p, &r.join(e.map_err(fe)?.file_name()), out)?;
        }
    }
    Ok(())
}

impl System<'_> {
    /// `at` holds exactly what `layer` has for the folder `top`. The shaders' folder is the shader job's: only whose it is.
    fn folder_right(&self, layer: &Layer, top: &str, at: &Path) -> Result<(), String> {
        let (mut there, want) = (BTreeMap::new(), layer.tree(top));
        below(at, Path::new(""), &mut there)?;
        if !there[Path::new("")].is_dir() {
            return Err(format!("{} is no folder", at.display()));
        }
        if top.starts_with(SHADERS) {
            return Ok(());
        }
        if !there.keys().eq(want.keys()) {
            return Err(format!("{top} has other files than it should"));
        }
        for (r, f) in want {
            let (m, p) = (&there[&r], at.join(&r));
            let right = match f {
                None => m.is_dir() && m.mode() & 0o7777 == 0o755,
                Some(LayerFile { link: Some(l), .. }) => m.is_symlink() && fs::read_link(&p).map_err(fe)? == Path::new(l),
                Some(f) => m.is_file() && m.nlink() == 1 && m.mode() & 0o7777 == f.mode && f.sha256.as_ref() == Some(&crate::system::sha256(File::open(&p).map_err(fe)?).map_err(fe)?),
            };
            if !right {
                return Err(format!("{} is not as it should be", p.display()));
            }
        }
        Ok(())
    }

    /// The folders of the new layer, from the unpacked kit (`from`) under temporary names, then in one step to their own.
    /// One that is there already and not exactly right is replaced, never added to: its files could be anybody's.
    pub(crate) fn place_layer(&self, layer: &Layer, from: &Path) -> Result<(), String> {
        let step = || (self.before_write)();
        for top in folders(&layer.mark) {
            let at = self.paths.system(&top);
            let dir = at.parent().unwrap();
            let root = self.paths.system("/");
            for d in dir.ancestors().take_while(|d| d.starts_with(&root)) {
                if !safe(d)?.is_dir() {
                    return Err(format!("{} is no folder", d.display()));
                }
            }
            if self.folder_right(layer, &top, &at).is_ok() {
                continue;
            }
            let new = dir.join(format!(".{}.new", at.file_name().unwrap().to_str().unwrap()));
            step();
            discard(&new)?;
            let tree = layer.tree(&top);
            for (r, f) in &tree {
                let p = if r.as_os_str().is_empty() { new.clone() } else { new.join(r) };
                step();
                match f {
                    None => {
                        fs::DirBuilder::new().mode(0o700).create(&p).map_err(fe)?;
                        own(&p)?;
                    }
                    Some(LayerFile { link: Some(l), .. }) => symlink(l, &p).map_err(fe)?,
                    Some(f) => {
                        // where only root can write, checked below
                        fs::copy(from.join(&f.path[1..]), &p).map_err(|e| format!("{}: {e}", f.path))?;
                        own(&p)?;
                        fs::set_permissions(&p, fs::Permissions::from_mode(f.mode)).map_err(fe)?;
                        File::open(&p).and_then(|f| f.sync_all()).map_err(fe)?;
                    }
                }
            }
            for (r, _) in tree.iter().rev().filter(|(_, f)| f.is_none()) {
                let p = if r.as_os_str().is_empty() { new.clone() } else { new.join(r) };
                fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).map_err(fe)?;
                sync_dir(&p)?;
            }
            self.folder_right(layer, &top, &new)?;
            step();
            if fs::symlink_metadata(&at).is_ok() {
                swap(&new, &at)?;
                sync_dir(dir)?;
                step();
                discard(&new)?;
            } else {
                fs::rename(&new, &at).map_err(fe)?;
            }
            sync_dir(dir)?;
            self.folder_right(layer, &top, &at)?;
        }
        Ok(())
    }

    /// Whether all folders with `mark` are here: what is in them was checked when they came.
    fn has_layer(&self, mark: &str) -> bool {
        folders(mark).iter().all(|d| safe(&self.paths.system(d)).is_ok_and(|m| m.is_dir()))
    }

    /// The layers' folders here, and what a cut left of making or deleting one.
    fn layer_names(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for start in [VULKAN, BUNDLE] {
            let (dir, _) = start.rsplit_once('/').unwrap();
            for e in fs::read_dir(self.paths.system(dir)).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                let bare = n.strip_prefix('.').unwrap_or(&n);
                if [VULKAN, METAL, SHADERS, BUNDLE].iter().any(|s| bare.starts_with(s.rsplit_once('/').unwrap().1)) {
                    out.insert(n);
                }
            }
        }
        out
    }

    /// Folders whose mark is not in `keep`, and what a cut left under temporary names.
    fn drop_layers(&self, keep: &BTreeSet<String>) -> Result<(), String> {
        for start in [VULKAN, METAL, SHADERS, BUNDLE] {
            let (dir, name) = start.rsplit_once('/').unwrap();
            let dir = self.paths.system(dir);
            let mut gone = false;
            for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                let end = if start == BUNDLE { ".bundle" } else { "" };
                let mark = |n: &str| n.strip_prefix(name).and_then(|n| n.strip_suffix(end)).filter(|m| mark_ok(m)).map(String::from);
                let left = n.strip_prefix('.').and_then(|n| n.strip_suffix(".new")).and_then(mark).is_some();
                if left || mark(&n).is_some_and(|m| !keep.contains(&m)) {
                    (self.before_write)();
                    if !left {
                        // half a folder must not carry a name that means a whole one
                        let away = dir.join(format!(".{n}.new"));
                        discard(&away)?;
                        fs::rename(e.path(), &away).map_err(fe)?;
                        log_line(&self.paths, &format!("Metal layer: {n} belongs to no installed version any more and is deleted"));
                        (self.before_write)();
                        discard(&away)?;
                    } else {
                        discard(&e.path())?;
                    }
                    gone = true;
                }
            }
            if gone {
                sync_dir(&dir)?;
            }
        }
        Ok(())
    }
}

/// A folder with all in it, or whatever has that name; a link is not followed.
fn discard(p: &Path) -> Result<(), String> {
    debug_assert!(p.components().next_back().is_some_and(|c| matches!(c, Component::Normal(n) if n.to_string_lossy().starts_with('.'))));
    let r = match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(p),
        Ok(_) => fs::remove_file(p),
        Err(e) => Err(e),
    };
    match r {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("{}: {e}", p.display())),
        _ => Ok(()),
    }
}

impl Updater<'_> {
    /// Before anything changes: a collection whose layer is missing would start, and draw everything in software.
    pub(crate) fn layer_fits(&self, layer: Option<&Layer>, collection: &[u8]) -> Result<(), String> {
        let mut marks = BTreeSet::new();
        marks_in(collection, &mut marks);
        if layer.is_some_and(|l| !marks.contains(&l.mark)) {
            return Err("its Metal layer does not belong to its kext collection".into());
        }
        let s = self.system();
        match marks.iter().find(|m| layer.map(|l| &l.mark) != Some(*m) && !s.has_layer(m)) {
            Some(m) => Err(format!("the Metal layer {m} of its kext collection is missing")),
            None => Ok(()),
        }
    }

    /// Folders that nothing on the boot partition can start with any more. Not in a start that changed the boot
    /// files: the kext in use can still be the other one. Nothing is deleted unless every file there could be read.
    pub(crate) fn tidy_layers(&self) -> Result<(), String> {
        let s = self.system();
        let stage = s.stage()?;
        if !matches!(stage, Some((_, Stage::Ready | Stage::Confirmed | Stage::Old))) || s.touched_here()? {
            return Ok(());
        }
        // looking takes reading hundreds of MB, so only when something is another way than after the last look
        let now = || Ok::<_, String>(format!("{stage:?} {} {:?}", crate::state::read_install(&self.paths)?["system"], s.layer_names()));
        let looked = self.paths.whole_system().join("layers");
        if s.layer_names().is_empty() || fs::read(&looked).is_ok_and(|b| now().is_ok_and(|n| n.as_bytes() == b)) {
            return Ok(());
        }
        let fs = open_fs(self.esp)?;
        let root = fs.root_dir();
        if crate::updater::exists(&root, PENDING)? {
            return Ok(());
        }
        let mut keep = BTreeSet::new();
        let mut dirs = vec![root.open_dir("anathema").map_err(fe)?];
        // whatever its name: the one in use, the last one, one on trial, the installer's spare
        while let Some(d) = dirs.pop() {
            for e in d.iter() {
                let e = e.map_err(fe)?;
                if e.is_dir() {
                    if !matches!(e.file_name().as_str(), "." | "..") {
                        dirs.push(e.to_dir());
                    }
                    continue;
                }
                let mut b = Vec::new();
                e.to_file().read_to_end(&mut b).map_err(fe)?;
                marks_in(&b, &mut keep);
            }
        }
        s.drop_layers(&keep)?;
        crate::state::write_atomic(&looked, now()?.as_bytes(), 0o600).map_err(fe)
    }
}
