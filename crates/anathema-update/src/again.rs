//! One more start on trial for drivers that were left out after failed starts, when a person asks for it. The same
//! record the loader counts for the first trial, marked as the second try: a bad start leaves them out for good again.
use super::*;

/// The collection with the drivers, until it takes the place of the one without. Not 13 or 26 characters long:
/// anathema-fat misreads such a name when a power cut left parts of another long name before it (tests/again.rs).
const WAITING: &str = "anathema/xkc.bin.try";

/// Puts `with` in the place of the installed collection for one start. `session`: this boot's, nothing is judged until
/// the next one. Every write leaves a PC that starts: the way back is whole before the collection changes.
pub fn arm_retry(esp: &dyn EspOpener, session: &str, names: &str, with: &[u8]) -> Result<(), String> {
    let settle = || esp.settle();
    let fs = open_fs(esp)?;
    let root = fs.root_dir();
    if exists(&root, PENDING)? || exists(&root, ROLLED_BACK)? {
        return Err("another start on trial is waiting".into());
    }
    drop(root);
    fs.unmount().map_err(fe)?;
    // the folder grows before the new names are written, in an order that a cut may stop anywhere
    let prev = format!("{KEXT_COLLECTION}.prev");
    let places = [WAITING, &prev, PENDING].iter().map(|p| anathema_fat::places(p)).sum();
    anathema_fat::Fat::open(esp.open()?)?.room("anathema", places, &mut || esp.settle())?;
    let fs = open_fs(esp)?;
    let root = fs.root_dir();
    let without = whole(&root, KEXT_COLLECTION).ok_or("the installed collection cannot be read")?;
    write_checked(&root, with, WAITING)?;
    write_checked(&root, &without, &prev)?;
    drop_record(&root, [KEXT_COLLECTION].into_iter())?;
    let version = anathema_rootapply::SYSTEM_VERSION;
    let sha = hex(&Sha256::digest(with));
    let mut f = root.create_file(PENDING).map_err(fe)?;
    f.truncate().map_err(fe)?;
    // `collection=`: a cut before the swap below leaves a record for a collection that is not there (`finish_cut`)
    f.write_all(format!("version={version}\nprevious={version}\ntries=2\nsession={session}\ncollection={sha}\ntarget={KEXT_COLLECTION}\n{NEW_DRIVERS}{names}{SECOND_TRY}\nend\n").as_bytes()).map_err(fe)?;
    f.flush().map_err(fe)?;
    drop((f, root));
    fs.unmount().map_err(fe)?;
    settle()?;
    let swapped = anathema_fat::Fat::open(esp.open()?).and_then(|mut fat| fat.take_over(KEXT_COLLECTION, WAITING, &mut || esp.settle()));
    let fs = open_fs(esp)?;
    let root = fs.root_dir();
    if let Err(e) = swapped {
        // the record must stay if the collection did change
        if whole(&root, KEXT_COLLECTION).as_deref() == Some(&without[..]) {
            remove_if(&root, PENDING)?;
        }
        return Err(e);
    }
    // it holds the collection without the drivers now, which `.prev` has too
    remove_if(&root, WAITING)?;
    drop(root);
    fs.unmount().map_err(fe)?;
    settle()
}

impl Updater<'_> {
    /// For `finish_cut`: the record names a collection that never came to be installed. The start went without the
    /// drivers, so nothing was tried: the record goes, and the button is there again.
    pub(crate) fn drop_unswapped(&self, root: &Root, text: &str) -> Result<bool, String> {
        let Some(want) = text.lines().find_map(|l| l.strip_prefix("collection=")) else { return Ok(false) };
        if sha_of_esp_file(root, KEXT_COLLECTION)? == want {
            return Ok(false);
        }
        for f in [PENDING, WAITING, &format!("{KEXT_COLLECTION}.prev")] {
            remove_if(root, f)?;
        }
        self.log("the power went while a driver was being set up for one more start: nothing was changed");
        Ok(true)
    }
}
