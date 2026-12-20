//! A UEFI boot entry for the new installation, as the firmware's own variables. Add an entry for the new boot
//! partition, make it the next boot only (BootNext), and put it at the END of BootOrder so that it is listed in the
//! PC's boot menu afterwards. Nothing that was in BootOrder is moved or removed and ours is never first, so the PC
//! keeps starting what it always started. Other systems' entries are only read, to find ours again (same label, same
//! partition id), and never written. The removable path on the boot partition stays the fallback when the firmware
//! forgets the entry.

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

pub fn order_file() -> String {
    format!("BootOrder-{GLOBAL_VARIABLE}")
}

/// The numbers in a BootOrder variable as read from its efivarfs file (four bytes of attributes, then 16-bit numbers).
pub fn parse_order(file: &[u8]) -> Option<Vec<u16>> {
    let v = file.get(4..)?;
    (v.len() % 2 == 0).then(|| v.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
}

pub fn order_bytes(order: &[u16]) -> Vec<u8> {
    order.iter().flat_map(|n| n.to_le_bytes()).collect()
}

/// The order with our entry added at the end: everything that was there stays where it was, in its place, and our
/// number is added only if it is not listed already.
pub fn order_with(existing: &[u16], number: u16) -> Vec<u16> {
    let mut o = existing.to_vec();
    if !o.contains(&number) {
        o.push(number);
    }
    o
}

/// True when an efivarfs file (attributes first) is the entry this installer made for that partition: our label and
/// the partition's unique id in its hard drive node.
pub fn is_ours(file: &[u8], label: &str, unique: [u8; 16]) -> bool {
    let Some(o) = file.get(4..) else { return false };
    if o.len() < 6 {
        return false;
    }
    let want: Vec<u8> = label.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    let rest = &o[6..];
    if rest.len() < want.len() || rest[..want.len()] != want[..] {
        return false;
    }
    let list = &rest[want.len()..];
    list.len() >= 40 && list[..4] == [4, 1, 42, 0] && list[24..40] == unique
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
    fn our_entry_goes_to_the_end_of_the_order_and_nothing_else_moves() {
        // Windows first, then a Linux entry: ours is added last
        assert_eq!(order_with(&[3, 0, 7], 5), vec![3, 0, 7, 5]);
        // an order that already lists ours is not changed
        assert_eq!(order_with(&[3, 5, 0], 5), vec![3, 5, 0]);
        // read from and written to the variable's own format
        let file = variable(&order_bytes(&[3, 0, 7]));
        assert_eq!(parse_order(&file), Some(vec![3, 0, 7]));
        assert_eq!(parse_order(&[7, 0, 0, 0, 1]), None, "an odd length is not an order");
        assert_eq!(order_bytes(&order_with(&parse_order(&file).unwrap(), 5)), vec![3, 0, 0, 0, 7, 0, 5, 0]);
        let first = order_with(&[], 5);
        assert_eq!(first, vec![5]);
    }

    #[test]
    fn our_own_entry_is_found_again_by_label_and_partition_id_only() {
        let uniq = [9u8; 16];
        let ours = variable(&load_option("Anathema", 3, 2048, 1024, uniq, LOADER_PATH));
        assert!(is_ours(&ours, "Anathema", uniq));
        assert!(!is_ours(&ours, "Anathema", [8u8; 16]), "another partition");
        assert!(!is_ours(&variable(&load_option("Windows Boot Manager", 3, 2048, 1024, uniq, LOADER_PATH)), "Anathema", uniq), "another label");
        assert!(!is_ours(&[7, 0, 0], "Anathema", uniq) && !is_ours(&[], "Anathema", uniq));
    }

    #[test]
    fn a_variable_starts_with_its_attributes() {
        assert_eq!(variable(&[5, 0]), vec![7, 0, 0, 0, 5, 0]);
    }
}
