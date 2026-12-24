# Publishing an update of the whole system

For installed 0.1.2 and later. The background is in [Companion app](companion-app.md#updates). Such an update holds no Apple files: each Mac makes the new ones from Apple's own download.

**The order of the releases.** `revoked` first (nothing installs without it), then the app (`app-vX.Y.Z`, [app-release.md](app-release.md)), then the system (`system-update-vX.Y.Z`). The helper of 0.1.2 cannot install a system update of this kind, the one that comes with the new app can. The tag is not `system-vX.Y.Z`: the app of 0.1.2 looks for that name and can install none of these.

**One installation.** Everything in the update is read from one installation of the new version that has been started. A set put together from two builds (the programs of one, the cache and boot files of another) passed every check of single files and restarted at every start. The scripts refuse it.

**The list of system programs.** The update's list holds the programs of the new version, and for 0.1.2 also the ones that are replaced, because 0.1.2 has no list of its own. On a Mac that has one the helper joins the two: the new collection and the one before it get the same list, so that either can start whatever the power does. Programs that the update before replaced, and that are on the disk no more, leave the list.

**Settings.** Some of what the installer writes are single keys in files that macOS and people use as well. [`settings.txt`](../tools/release/settings.txt) lists every one of them and says what an update does; the installer's tests fail for a key that is not there. Those marked `bring` are read from both installations. On a Mac such a key is changed only where it is still as the version before left it, a person's own value stays, and the undo puts back what was there.

`0.1.3` stands for the new version.

**1. Install the new version** from the image that will be published, on an empty disk (a raw file). Start it once, log in, shut it down.

**2. Read what is new.** Lists of both disks, the version before and the new one; each takes some minutes. The view is the disk's macOS partition.

    anathema-media fsmanifest VIEW --volume 0 > new.tsv
    tools/release/started-set.py --media anathema-media --old OLD.raw old.tsv --new NEW.raw new.tsv \
      --version 0.1.3 --absent LIBRARY ... --out set

`--absent` names a library that Apple has for arm64 only and that a program imports weakly. Without it such a program comes out with another hash than in the installation, and step 4 fails.

**3. Make the kit.** `m27aot` and `rt` have to come from the tree the image was built from, for macOS on Intel; `anathema-core` from this checkout; the kexts from the image's assets folder.

    anathema-core kit-index --source InstallAssistant.pkg --build 26C62 --recipe set/recipe-part.json --out files.txt
The last line says how many bytes each Mac downloads for it; `--download` is that and 60 MB for the App image. The index also holds places inside the deflated parts of Apple's package where reading can start: without them a Mac fetches 3.5 GB instead of 0.9.

    tools/release/make-kit.py --set set --bin BIN --rt RT --assets ASSETS --index files.txt \
      --source URL-AT-APPLE --download BYTES --minutes 45 --out kit

**4. Try it before signing.** `anathema-core prepare` with that kit has to make every file with the hash in `parts.json`, and the kext collection.

**5. Sign.**

    tools/release/system-update.sh --notes notes.txt --macos-version 27.3 --macos-build 26C62 \
      --started set/started.json --system kit/parts.json --kit kit/kit.tar --sums SUMS 0.1.3 OUT KEY.pem \
      xkc.bin=esp:anathema/xkc.bin:kexts set/boot/BOOTX64.EFI=esp:EFI/BOOT/BOOTX64.EFI:loader \
      set/boot/xcp3.bin=esp:anathema/xcp3.bin:other

Name each boot file that differs from the version before; the script says which one is missing. `SUMS` holds the hashes of our files, written where they were built. `xkc.bin` is not copied to `OUT` and must not be uploaded: it holds Apple's kexts, and the script leaves only its hash in the manifest.

**6. Try the finished release** on an installed 0.1.2, by clicks: app update, system update, restart, login, saved passwords, undo.

Then install a second update on top of it, a small one made for the test: a version that can't be updated again would be the last one.

**7. Upload everything in `OUT`** to a release with the tag `system-update-v0.1.3` and `--latest=false`.
