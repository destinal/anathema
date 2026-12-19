//! A UEFI boot entry for the new installation, as the firmware's own variables. The rule is the text installer's
//! (installer.py, boot_entry): add an entry for the new boot partition and make it the next boot only (BootNext).
//! BootOrder and every other system's entries are never read for their contents and never written. The removable
//! path on the boot partition stays the fallback when the firmware forgets the entry.

use crate::gpt::SECTOR;

pub const GLOBAL_VARIABLE: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";
/// non-volatile, boot service and runtime access: what the firmware keeps across restarts
pub const ATTRIBUTES: u32 = 0x07;
pub const LOADER_PATH: &str = "\\EFI\\BOOT\\BOOTX64.EFI";

/// The file name of the variable `Boot0003` in the efivarfs folder.
pub fn entry_file(number: u16) -> String {
    format!("Boot{number:04X}-{GLOBAL_VARIABLE}")
}

pub fn next_file() -> String {
    format!("BootNext-{GLOBAL_VARIABLE}")
}

/// The lowest entry number no existing `Boot####` variable uses, from the names in the efivarfs folder.
pub fn free_number<S: AsRef<str>>(names: &[S]) -> Option<u16> {
    let used: Vec<u16> = names
        .iter()
        .filter_map(|n| {
            let n = n.as_ref();
            let (num, guid) = n.strip_prefix("Boot")?.split_once('-')?;
            (num.len() == 4 && guid.eq_ignore_ascii_case(GLOBAL_VARIABLE)).then(|| u16::from_str_radix(num, 16).ok()).flatten()
        })
        .collect();
    (0..=u16::MAX).find(|n| !used.contains(n))
}

/// An EFI_LOAD_OPTION for a file on a GPT partition: active, the label, then a hard drive device path (the partition
/// by number, place, size and unique id) and the file's path.
pub fn load_option(label: &str, partition: u32, first_lba: u64, sectors: u64, unique: [u8; 16], path: &str) -> Vec<u8> {
    let mut list = Vec::new();
    // media, hard drive: number, start, size, signature, MBR type 2 (GPT), signature type 2 (a GUID)
    list.extend([4u8, 1, 42, 0]);
    list.extend(partition.to_le_bytes());
    list.extend(first_lba.to_le_bytes());
    list.extend(sectors.to_le_bytes());
    list.extend(unique);
    list.extend([2u8, 2]);
    // media, file path
    let file: Vec<u8> = path.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    list.extend([4u8, 4]);
    list.extend(((file.len() + 4) as u16).to_le_bytes());
    list.extend(&file);
    // end of the device path
    list.extend([0x7f, 0xff, 4, 0]);
    let mut v = Vec::new();
    v.extend(1u32.to_le_bytes());
    v.extend((list.len() as u16).to_le_bytes());
    v.extend(label.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()));
    v.extend(list);
    v
}

/// What is written to an efivarfs file: the attributes, then the value.
pub fn variable(value: &[u8]) -> Vec<u8> {
    let mut v = ATTRIBUTES.to_le_bytes().to_vec();
    v.extend(value);
    v
}

/// The partition's place in sectors from its byte range.
pub fn sectors_of(start: u64, size: u64) -> (u64, u64) {
    (start / SECTOR, size / SECTOR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_firmware_convention() {
        assert_eq!(entry_file(3), "Boot0003-8be4df61-93ca-11d2-aa0d-00e098032b8c");
        assert_eq!(entry_file(0x1A2B), "Boot1A2B-8be4df61-93ca-11d2-aa0d-00e098032b8c");
        assert_eq!(next_file(), "BootNext-8be4df61-93ca-11d2-aa0d-00e098032b8c");
    }

    #[test]
    fn the_lowest_free_number_is_taken_and_only_boot_entries_count() {
        let names = vec!["Boot0000-8be4df61-93ca-11d2-aa0d-00e098032b8c", "Boot0001-8be4df61-93ca-11d2-aa0d-00e098032b8c", "BootOrder-8be4df61-93ca-11d2-aa0d-00e098032b8c", "Boot0002-12345678-0000-0000-0000-000000000000", "BootCurrent-8be4df61-93ca-11d2-aa0d-00e098032b8c", "Boot0003"];
        assert_eq!(free_number(&names), Some(2));
        assert_eq!(free_number::<&str>(&[]), Some(0));
    }

    #[test]
    fn a_load_option_has_the_shape_the_specification_says() {
        let uniq = [7u8; 16];
        let o = load_option("Anathema", 4, 1_000_000, 409_600, uniq, LOADER_PATH);
        assert_eq!(&o[..4], &1u32.to_le_bytes(), "active");
        let len = u16::from_le_bytes([o[4], o[5]]) as usize;
        // the label, UTF-16 with its terminator
        let label_len = ("Anathema".len() + 1) * 2;
        assert_eq!(&o[6..6 + 4], &[b'A', 0, b'n', 0]);
        let list = &o[6 + label_len..];
        assert_eq!(list.len(), len, "the path list is exactly as long as it says");
        assert_eq!(&list[..4], &[4, 1, 42, 0]);
        assert_eq!(u32::from_le_bytes(list[4..8].try_into().unwrap()), 4);
        assert_eq!(u64::from_le_bytes(list[8..16].try_into().unwrap()), 1_000_000);
        assert_eq!(u64::from_le_bytes(list[16..24].try_into().unwrap()), 409_600);
        assert_eq!(&list[24..40], &uniq);
        assert_eq!(&list[40..42], &[2, 2]);
        assert_eq!(&list[42..44], &[4, 4]);
        assert_eq!(&list[list.len() - 4..], &[0x7f, 0xff, 4, 0], "ends with the end node");
        let file_len = u16::from_le_bytes([list[44], list[45]]) as usize;
        assert_eq!(file_len, 4 + (LOADER_PATH.len() + 1) * 2);
        let path: Vec<u16> = list[46..42 + file_len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16(&path[..path.len() - 1]).unwrap(), LOADER_PATH);
        assert_eq!(*path.last().unwrap(), 0);
    }

    #[test]
    fn a_variable_starts_with_its_attributes() {
        assert_eq!(variable(&[5, 0]), vec![7, 0, 0, 0, 5, 0]);
    }
}
