# Which places on a drive may be offered

One set of rules for every Anathema installer that can go next to another system. The graphical installer has them in
`installer/src/offer.rs`, with tests; a change there is a change here. "Section" is what the screens call a partition.

Status: 1 to 4 and 7 are built. 5 and 6 (deleting or replacing a section that isn't empty) come with the partition
screen and are written down first so that other installers can follow the same ones.

## 1. The drive

Nothing is offered next to what is on a drive unless all of this holds:

- It is inside the PC: NVMe or SATA. Not USB, not a card reader, not a hot-plug bay marked removable.
- It isn't the drive the running installer, or the system it runs in, was started from.
- It can be written to, has 512-byte logical sectors, and has a serial number no other attached drive has.
- Nothing on it is mounted, used as swap, or held by another device (LUKS, LVM, RAID). Judged by what a program sees
  now. An installer that runs inside Linux or Windows has the running system on such a drive: it needs an exception of
  its own for that (named in its own document), and then judges each section by "in use" instead of the whole drive.
- It has a GPT: both copies whole and equal, 128 entries of 128 bytes, a protective MBR and no other MBR entry (no
  hybrid MBR), every entry inside the usable range, no two overlapping. A table that fails is refused, never repaired.
  One exception: two valid copies that differ only in Anathema's own entries, left by a power cut.

## 2. Never offered, whatever is in it

- By type: EFI system `C12A7328-…`, Microsoft reserved `E3C9E316-…`, Windows recovery `DE94BBA4-…`, BIOS boot
  `21686148-…`. Even when it looks empty.
- By mark (with the partition screen): any section with the GPT attribute "required by the platform" (bit 0). PC makers
  set it on their own recovery and diagnostic sections.
- By content (with the partition screen): a FAT file system with an `EFI` folder, whatever its type says.
- By type (with the partition screen): extended boot loader `BC13C2FF-…`, Windows dynamic disk `5808C8AA-…` and
  `AF9B60A0-…`, Storage Spaces `E75CAF8F-…`: parts of something bigger than themselves.
- The section the installer itself runs from.

## 3. The room

The minimum comes from one place, `offer::need_beside()` (`installer/src/model.rs` has the sizes behind it). Don't write
the number down anywhere else: it is going down. A place is cut to whole MiB on both sides before it is measured.

## 4. Offered as it is

- Free space of the minimum size or more. Nothing is deleted.
- A section of the minimum size or more, not named in 2, that is empty: no known signature, and the first MiB, the last
  MiB and sixteen places between read as zeros. A read that fails means "not empty".

What may be chosen before the person has chosen anything: free space, and the whole of a drive that holds nothing at all
(no table, no sections, zeros where it was looked at). Erasing a drive that holds anything, and replacing a section, even
one that looks empty, start out unticked, and the installation can't go on until the person ticks something. A choice is
dropped, not carried over, when the drive it was made for is another one or changed since.

## 5. Offered after a warning: deleting or replacing a section that isn't empty

Any section not named in 2 may be marked for deletion. Free space and marked sections that touch become one place, and 3
applies to the place that results.

- The question names the drive (size, maker, end of the serial number), every section that goes (name, what is on it,
  size) and every section that stays.
- The person types a word to confirm. A click or Return is not enough.
- One more warning, in its own words, when a section to be deleted is locked (BitLocker, LUKS) or holds something that
  isn't recognised: nobody can say what is lost.
- Marking changes nothing on the drive. The plan is shown first, and nothing is written before the confirmation.

## 6. Writing

- Straight before the first write, the drive is opened and identified again (serial number, size, the kernel's sequence
  number) and the table is read again. If a byte of it differs from the table the plan was made from, stop: nothing is
  written and the person sees the new state.
- Only the entries that go and Anathema's own entries change. Sector 0, the disk GUID, the usable range and all other
  entries stay byte for byte the same, in the same slots.
- Old signatures are wiped only inside the bounds of a deleted section.
- Afterwards the installer reads both copies of the table back and compares: everything not in the plan is identical, or
  the installation stops there.

## 7. Everything else gets a reason

What isn't offered is still shown, with the reason and, where there is one, the way to make room (`installer/src/say.rs`):
Windows' Disk Management with the number of MB to type, BitLocker switched off first, GParted for Linux, `mbr2gpt` for an
old table.
