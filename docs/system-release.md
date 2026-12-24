# Publishing an update of the whole system

For installed 0.1.2 and later. The background is in [Companion app](companion-app.md#updates). Such an update holds no Apple files: each Mac makes the new ones from Apple's own download.

**The order of the releases.** `revoked` first (nothing installs without it), then the app (`app-vX.Y.Z`, [app-release.md](app-release.md)), then the system (`system-update-vX.Y.Z`). The helper of 0.1.2 cannot install a system update of this kind, the one that comes with the new app can. The tag is not `system-vX.Y.Z`: the app of 0.1.2 looks for that name and can install none of these.

**One installation.** Everything in the update is read from one installation of the new version that has been started. A set put together from two builds (the programs of one, the cache and boot files of another) passed every check of single files and restarted at every start. The scripts refuse it.

**The list of system programs.** The update's list holds the programs of the new version, and for 0.1.2 also the ones that are replaced, because 0.1.2 has no list of its own. On a Mac that has one the helper joins the two: the new collection and the one before it get the same list, so that either can start whatever the power does. Programs that the update before replaced, and that are on the disk no more, leave the list.

**What apps saved.** Up to 0.1.2 no app ran in its container, so apps wrote into the person's own Library (Books even into Documents). Since 0.1.3 they look into `~/Library/Containers` instead. A real Mac never had these files outside, so macOS moves only the few that an app's own list names; without help the notes in Stickies, open Safari tabs and websites' sign-ins would seem to be lost. At the first start of the new version, before anybody logs in, the helper clones them into the containers ([`boxes.rs`](../crates/anathema-update/src/boxes.rs) has the list and the rules). The originals stay where they are. Nothing in a container is written over: if an app has data of its own there already, it keeps that, and the log names the place of the older. Going back brings what the apps saved last out again and keeps the state from before the update in `~/Library/Anathema/Kept`. The helper never deletes that folder.

**Settings.** Some of what the installer writes are single keys in files that macOS and people use as well. [`settings.txt`](../tools/release/settings.txt) lists every one of them and says what an update does; the installer's tests fail for a key that is not there. Those marked `bring` are read from both installations. On a Mac such a key is changed only where it is still as the version before left it, a person's own value stays, and the undo puts back what was there.

`0.1.3` stands for the new version.

**1. Install the new version** from the image that will be published, on an empty disk (a raw file). Start it once, log in, shut it down.

**2. Make the update.** One command reads the disks, writes the lists, makes every file and the kext collection the way a Mac makes them, and compares each with the installation. A run that is stopped goes on where it was; about an hour and 25 GB.

    tools/release/make-kit.py --version 0.1.3 --new NEW.qcow2 --old OLD.raw [--also OLDER.raw] \
      --assets ASSETS --rt RT --bin MAC-PROGRAMS --tools PROGRAMS-FOR-THIS-MACHINE --kdk KDK/26C60 \
      --source URL-AT-APPLE --package InstallAssistant.pkg --notes notes.txt --sums SUMS --key KEY.pem --out OUT

- `--new` is the disk of step 1, `--old` a fresh installation of the version before. `--also` names one of a version before that: the update then fits both. Only our own files and translated programs may differ between them.
- `--assets` and `--rt` are the folders the image was built with, `m27aot` in `--bin` and `--tools` comes from the same tree; `anathema-core` and `anathema-media` come from this checkout.
- `SUMS` holds the hashes of our files, written where they were built. `--test` instead takes them from the kit, for our own machines only.
- Without `--key` the run ends with `OUT/to-sign`. Copy that folder to the computer with the key: `bash sign.sh CHECKOUT KEY.pem RELEASE`. `OUT` and `to-sign` hold Apple's kexts and stay here; only what is in the release folder goes out. `xkc.bin` is not in it, and the script leaves only its hash in the manifest.

It stops and names the reason when the installation calls itself another version, never started, has a changed file nobody can make, a kext or own file that is not in [`kit-files.txt`](../tools/release/kit-files.txt), a program that is not on its list, or when anything made here is not the installation's. A program that differs means another `m27aot` or `rt`, or a library that Apple has for arm64 only and that a program imports weakly: those are listed in [`absent.txt`](../tools/release/absent.txt).

**3. Try the kit's own tools on a Mac.** Unpack `OUT/mac.tar` there and run `sh try.sh`: every program is made once more, with the `m27aot` people get.

**4. Try the finished release** on an installed 0.1.2, by clicks: app update, system update, restart, login, saved passwords, undo.

Then install a second update on top of it, a small one made for the test: a version that can't be updated again would be the last one.

**5. Upload everything in `OUT`** to a release with the tag `system-update-v0.1.3` and `--latest=false`.
