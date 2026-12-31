# Working on the graphics

How the graphics of Anathema fit together, how to build every part on Linux from the public repositories, and how to test it.
You don't need a Mac. For most of the work you don't need a special graphics card either.

## The parts

A picture goes this way:

1. **A program, or WindowServer** (it puts all windows together), asks Apple's Metal for a device.
2. **The Metal layer**, `AnathemaMetal.bundle` ([tools/m27/metal](../tools/m27/metal/README.md)), is what Metal gets. `air2spv`
   turns Metal's compiled shaders into SPIR-V, the runtime turns Metal calls into Vulkan calls.
3. **A Vulkan driver** from Mesa, with small patches of ours: one for each kind of card.
4. **A kernel driver** gives that Vulkan driver the card: memory, address spaces, command queues. It also sets the screen's mode.
5. **AnathemaAccel** tells macOS which Metal plugin to load and gives WindowServer its display pipe (the way finished
   pictures get to the screen).

If one of them is missing or fails, the desktop is drawn by the processor. That has to stay so: a graphics fault must never cost
someone their desktop. AnathemaAccel and the Metal layer must come from the same checkout. `tools/m27/metal/mark.sh` prints the
mark that ties them together, and with two different marks the processor draws.

## Which driver for which card

| Card | Kernel driver | Vulkan driver | On by itself? |
|---|---|---|---|
| NVIDIA RTX 30 (GA104, GA107) and RTX 50 | [NVClean](https://github.com/summythq/anathema-drivers/blob/main/NVClean/README.md) | NVK | Yes, once the user has let the installer fetch NVIDIA's firmware |
| NVIDIA GTX 16, RTX 20 (Turing) | NVClean | NVK | The screen, yes. 3D only with `nvc_accel=1` |
| AMD Ryzen 5000 graphics (Cezanne, 1002:1638) | [AnathemaRadeon](https://github.com/summythq/anathema-drivers/blob/main/AnathemaRadeon/README.md) | RADV | Yes. `radeon=off` turns it off |
| Intel HD 4600 (Haswell) | [AnathemaHSW](https://github.com/summythq/anathema-drivers/blob/main/AnathemaHSW/README.md) | hasvk | Yes, on desktop processors (8086:0412). `anhsw=0` turns it off |
| Intel HD 6000 (Broadwell) | [AnathemaBDW](https://github.com/summythq/anathema-drivers/blob/main/AnathemaBDW/README.md) | hasvk | Yes, on 8086:1626 only. `anbdw3d=0` turns it off |
| QEMU's virtio-gpu | AnathemaFB | Venus (the host's card) | Yes. `anvgpu3d=0` turns 3D off, `anfb=0` the driver |
| Everything else | none | lavapipe (the processor), for tests only | The processor draws the desktop |

What ships is decided in one place, [kexts.json](../crates/anathema-core/data/kexts.json). How well each card was tested is in
[hardware.md](hardware.md). Which programs get Metal, and the boot arguments `anametal` and `anaiop`, are explained in the
[Metal layer's README](../tools/m27/metal/README.md#who-gets-the-device).

## What you can build today

Everything except one program: `Anathema.app`, the companion app, needs a Mac. The installer image has to contain it, so on Linux
you take the finished one out of a published image (see below). Two kinds of test data can't be published because they are
Apple's or made by Apple's compiler: macOS itself, which the installer downloads from Apple, and compiled test shaders, which you
make in a running guest with `tools/m27/metal/fixtures/regen.sh`.

## Build

You need a Linux PC with about 100 GB free, git, curl, rustup, clang, lld and LLVM (23.1 for the Metal layer), ninja, cmake,
pkg-config, glslc, glslangValidator, the SPIR-V tools, bubblewrap, and Python 3.12 or newer. The installer image also needs gcc,
make, patch, perl, bc, cpio, file, rsync, unzip, wget, which, zstd, mtools and squashfs-tools. The scripts look for their programs first and name
those that are missing. `WORK` is where downloads and builds go. Don't put it in `/tmp`.

```sh
git clone --recurse-submodules https://github.com/summythq/anathema
cd anathema
export WORK=$PWD/../work
python3 -m venv "$WORK/venv" && . "$WORK/venv/bin/activate" && pip install meson mako pyyaml packaging numpy cryptography
```

> **Note, December 2026 (to be removed):** the graphics work described here is waiting to be merged. Until `main` has it, the plain clone
> gets older code. Take the branch it's published on:
> ```sh
> git clone -b agent/020-tree https://github.com/destinal/anathema
> cd anathema
> git config submodule.tools/m27/kext.url https://github.com/destinal/anathema-drivers.git
> git submodule update --init
> ```

Apple's headers come from Apple, under Apple's licence. The first command only fetches the text, so that you can read it. The second
one says that you have read it and accept it.

```sh
python3 tools/m27/kext/fetch_kernel_headers.py --license-only
python3 tools/m27/kext/fetch_kernel_headers.py --full --accept-license
```

All parts at once, into an empty folder (73 minutes with 6 jobs on a PC with 20 threads, longer on a small one, the next run is short; the checkout must have no uncommitted changes):

```sh
cargo build --locked --release -p anathema-kc --bin anathema-kextld
NVC_SPEED=warn tools/release/parts.sh "$PWD/../parts"
```

NVClean's build also runs `clientcheck`, which measures times. `NVC_SPEED=warn` makes a time that is too long a warning, because a busy
PC is slow without anything being wrong. For parts you give to others use `NVC_SPEED=strict`, on a PC with little else to do. After a
build that stopped, delete the `parts` folder first; downloads and finished drivers in `WORK` are used again.

Or one part at a time:

| Part | Command |
|---|---|
| One kernel driver | `tools/m27/kext/portable/build.sh tools/m27/kext/AnathemaFB` |
| All kernel drivers | `tools/m27/kext/build-all.sh DIR` |
| Metal layer, Venus and lavapipe | `tools/m27/metal/assets.sh DIR` |
| NVK | `tools/m27/kext/NVClean/tools/nvk/build.sh DIR` |
| hasvk | `tools/m27/hasvk/build.sh DIR` |
| RADV | `SDK=$WORK/sdk/MacOSX.sdk OUT=DIR tools/m27/kext/AnathemaRadeon/user/build-radv.sh` |

## Test without macOS

Start here: this finds most mistakes. The kernel drivers' logic runs against simulated cards, with sanitizers. While you work, run the
tests of the driver you change, for example:

```sh
tools/m27/kext/AnathemaDriveGuard/tests/run.sh
bash tools/m27/metal/tests/mark.sh
```

`tools/ci/kext-host-tests.sh` runs the tests of all drivers. That takes more than an hour, most of it for the Wi-Fi drivers.

The shader translator, on your PC's own Vulkan. It needs the Vulkan loader with its headers, and lavapipe, Mesa's driver for the processor. This makes 260 small Metal functions, translates them, runs them on lavapipe
and compares with what a real Mac computed:

```sh
git clone --depth 1 https://github.com/KhronosGroup/SPIRV-Headers "$WORK/spirv-headers"
T=$WORK/air2spv; M=tools/m27/metal
OUT=$T SPIRV_HEADERS=$WORK/spirv-headers/include $M/air2spv/build-linux.sh
$M/tests/bool_varying.sh $T/air2spv
$M/tests/sincos_cube.sh $T/air2spv
clang -O2 $M/harness/vkrun.c -o $T/vkrun -lvulkan -lm
python3 $M/tests/optable.py $T/cases $T/air
VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json \
  python3 $M/tests/run.py $T/cases $T/air $T/air2spv $T/vkrun llvmpipe 8
```

The last line should say `FAIL 0`. The name of lavapipe's file differs between distributions; look in `/usr/share/vulkan/icd.d`.

## Check the XTX memory window in a loader log

The optional boot argument `anxbar32log=1` asks the loader to sample PCI segment 0 before its PCI survey and
again after the usual Resizable BAR handling. It adds the results to the serial output and `boot.log`.
The diagnostic reads configuration registers only. It leaves the boot decision and the ordinary resizing
policy alone. A card that the loader shrinks to 256 MiB will therefore fail the 32 GiB comparison.
The existing `anxrebar=0` switch disables shrinking for **all** display cards. The diagnostic never sets it.

The reference board is a single 1002:744c revision C8 with subsystem 1eae:7901. The success records require
an unchanged 32 GiB BAR0, enabled memory decoding, matching upstream bridge windows and a known boot
framebuffer range outside BAR0. They do not identify the display owner or verify GPU execution.
A missing record is inconclusive. A `BAR32 failed` line gives the reason the comparison failed.

Run `cargo test -p anathema-xboot --test bar32` for synthetic cases. To compare a saved log with a registry
report from the same boot, use the [driver checker](https://github.com/destinal/anathema-drivers/tree/agent/drivers-020/AnathemaRadeon/tests/bar32)
in report mode. The OS may move a 32 GiB window while keeping its size. Keep full boot logs private.

## One-boot XTX preservation experiment

This is for a separate test image with a PCI stack that accepts a 32 GiB window. The loader cannot
verify that OS support. A stock kernel collection can lose the device or fail to boot. This change
does not install a loader, patch the OS or change the boot menu. Keep the normal boot files intact.

The default build omits the preservation path. Even a test build ignores preservation requests in
the stable arguments. The loader must have consumed the one-shot `xargs-try.txt` and that trial's
argument line must contain exactly one each of `anxbar32keep=1`, `anxpci64=1` and `npci=0x1000`.
Omit `anxrebar`. The logging switch alone never enables preservation. The trial includes logging.

The firmware must already have assigned the reference XTX a 32 GiB BAR0. The trial checks its
doorbell window and bridge route and excludes that function from sizing writes and shrinking.
The selected GOP must resolve to the single 610M and start at its enabled BAR0, above 4 GiB.
The loader checks the GOP buffer and upstream route. These do not measure total shared memory.

The trial runs the usual resizing policy for other display cards before USB handoff. It checks the
XTX and the selected picture on both sides of that step. A mismatch stops the trial before USB
handoff. A peer may already have changed size. The later BAR32 readback is diagnostic only.
The OS may still move the assignment. Neither the aperture size nor the readback proves GPU execution.

Build and test without booting or installing anything.

```sh
cargo test --locked -p anathema-xboot --test bar32
cargo test --locked -p anathema-xboot --features xtx-bar32 --test bar32
CARGO_TARGET_DIR=target/xtx-trial tools/build-loader.sh --locked --features xtx-bar32
```

## Test in QEMU, without a card of its own

Make an installer image with your parts. `Anathema.app` comes from the newest image on the
[releases page](https://github.com/summythq/anathema/releases). Download the `.img.zst` file and `SHA256SUMS`, then check and unpack it
(`VERSION` stands for the number in its name). `sha256sum` should say `OK`; its warning about one line is only the version number in that file.
`build.sh` also fetches LLVM's libc++ headers from GitHub, for the runtime of the translated programs; `--libcxx DIR` takes ones you have.

```sh
rustup target add x86_64-unknown-linux-musl x86_64-unknown-uefi
sha256sum --ignore-missing -c SHA256SUMS
zstd -d anathema-online-installer-VERSION-x86_64.img.zst
tools/release/bundle-from-image.py anathema-online-installer-VERSION-x86_64.img "$WORK/bundle.tar.gz"
mkdir -p "$WORK/image"
tools/m27/gui/image/build.sh "$WORK/image" --bundle "$WORK/bundle.tar.gz" --parts "$PWD/../parts" --dev-rt
```

The first build of an image takes about 80 minutes and 12 GB, later ones a few minutes.

Then let the test install macOS in QEMU and start it. It needs KVM, OVMF, mtools, about 50 GB and 8 GB of memory for the guest; macOS is
a download of 10 GB, and the installation and its two starts took 35 minutes on a PC with 20 threads, not counting the download. The installer shows Apple's
licence; `--license-sha256` is the checksum of the text you have read and accepted.

```sh
tools/m27/gui/e2e.py "$WORK/image/dist/anathema-installer.img" "$WORK/target.raw" --license-sha256 HEX --out "$WORK/e2e"
tools/m27/gui/e2e.py "$WORK/image/dist/anathema-installer.img" "$WORK/target.raw" --out "$WORK/e2e" --boot-only --card-only --card venus
```

The second line starts the same disk with Venus (keep `--out`: the account's password lies there): the guest's Metal is drawn by
an AMD or Intel card of your PC, which goes on drawing your own desktop. The test fails if the processor drew the guest's
desktop. QEMU has to be built with virglrenderer and Venus ([how](../tools/m27/virtio3d/README.md#host-side)).

In the guest, the programs built next to the Metal layer test the layer itself (`mtltest`, `rttest`, `r2test`, `mtlref`). The list is in
the [Metal layer's README](../tools/m27/metal/README.md#tests).

## Test on a real card in QEMU

A card of its own (not the one your desktop is on) can be handed to the guest with vfio-pci. NVClean's
[test plan](https://github.com/summythq/anathema-drivers/blob/main/NVClean/docs/VFIO-TESTPLAN.md) describes the host's set-up, the
QEMU arguments and the runs, step by step. It applies to other cards as well, but for the names and the firmware.
A driver under development can hang the card and sometimes the whole PC: save your work first.

Say in your report which card (`lspci -nn`), which commit, which boot arguments, and what you saw. "It should work" isn't a result.

## Rules

- Our code is MIT. You may port from MIT, BSD and ISC sources: keep their notices and add an entry to
  [THIRD_PARTY.md](../THIRD_PARTY.md). Look at every file's own header, not only the folder's.
- Nothing from GPL-only or non-commercial sources, and several graphics projects for macOS are one or the other. If you have read
  such code for a part, say so and let someone else write that part.
- Don't disassemble Apple's graphics code and then write ours. Apple's headers, documentation, logs, and what you can measure
  from outside are fine.
- No Apple files, no compiled shaders from Apple's compiler and no vendor firmware in commits, pull requests or uploads.
- Our changes to Mesa are patch files beside the scripts that apply them. Mesa has its own rules for what it accepts; they are the
  sender's business.
- If a change relaxes a security check, say so in the commit and in [PROGRESS.md](../PROGRESS.md).

## Where to start

- **No card needed:** a Metal function the translator refuses (`mlscan` lists them for a compiled library), or a difference between
  our layer and a real Mac in `mtlref`.
- **An RTX 30 or RTX 50 card:** try it and report. Few cards have been tested.
- **A Turing card:** 3D isn't on by default because too little of it was tested.
- **An HD 4600:** the driver is on by default, but has run in virtual machines only. We need reports from real PCs: the first start, a second screen, sleep and waking.
- **An HD 6000 (8086:1626):** the driver is on by default and has run on one MacBook Air 7,2. We need reports about long use, a second screen and PCs that aren't Macs.
- **Another AMD chip:** AnathemaRadeon contains amdgpu, but is only offered the one chip it was tested with. Its README says how to try another.

- **NVClean:** sleep. With the driver running, the card keeps the PC awake (`nvc_sleep=1` was only tested on a simulated card).
- **AnathemaRadeon:** other screens than the laptop's own, and video decoding.

Drivers have their own repository, [anathema-drivers](https://github.com/summythq/anathema-drivers). Fork it, push your branch to the
fork and open the pull request there. How the change then gets into this repository is in [CONTRIBUTING.md](../CONTRIBUTING.md#quick-start).
