//! For trying the firmware step alone against real firmware variables (a QEMU with OVMF), without an installation:
//!   boot_entry show   VARS
//!   boot_entry add    VARS NUMBER FIRST SECTORS GUIDHEX      (what the end of an installation does)
//!   boot_entry remove VARS GUIDHEX                           (what Start over and erasing a drive do)
//!   boot_entry named  VARS LABEL NUMBER FIRST SECTORS GUIDHEX PATH   (test set-up: another system's entry, put FIRST in the order)
use anathema_installer::efi;
use std::path::Path;

fn guid(hex: &str) -> [u8; 16] {
    let b: Vec<u8> = (0..32).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
    b.try_into().unwrap()
}

fn show(vars: &Path) {
    let read = |n: &str| std::fs::read(vars.join(n)).ok();
    let order = read(&efi::order_file()).map(|f| efi::parse_order(&f));
    println!("BootOrder: {order:04X?}");
    println!("BootNext: {:04X?}", read(&efi::next_file()).map(|f| efi::parse_order(&f)));
    for n in 0..64u16 {
        if let Some(f) = read(&efi::entry_file(n)) {
            let label = efi::parse_option(&f[4..]).map(|(l, nodes)| format!("{l:?} partition {:02x?}", efi::partition_of(&nodes).map(|p| p[0]))).unwrap_or_default();
            println!("Boot{n:04X}: {label}{}", if efi::names_a_loader(&f[4..]) { "  [names a loader file]" } else { "" });
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let vars = Path::new(&a[2]);
    let n = |i: usize| a[i].parse::<u64>().unwrap();
    match a[1].as_str() {
        "show" => show(vars),
        "add" => {
            let option = efi::load_option(efi::LABEL, n(3) as u32, n(4), n(5), guid(&a[6]), efi::LOADER_PATH);
            println!("add: {:?}", efi::add_entry(vars, &option, guid(&a[6])));
        }
        "remove" => println!("removed: {:04X?}", efi::remove_ours(vars, &[guid(&a[3])])),
        "named" => {
            let option = efi::load_option(&a[3], n(4) as u32, n(5), n(6), guid(&a[7]), &a[8]);
            let names: Vec<String> = std::fs::read_dir(vars).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            let number = efi::free_number(&names).unwrap();
            std::fs::write(vars.join(efi::entry_file(number)), efi::variable(&option)).unwrap();
            let file = std::fs::read(vars.join(efi::order_file())).unwrap();
            let mut order = vec![number];
            order.extend(efi::parse_order(&file));
            let mut v = file[..4].to_vec();
            v.extend(order.iter().flat_map(|x| x.to_le_bytes()));
            // an existing variable: opened as it is, one write, no truncation
            use std::io::Write;
            std::fs::OpenOptions::new().write(true).open(vars.join(efi::order_file())).unwrap().write_all(&v).unwrap();
            println!("named: Boot{number:04X} {:?} put first", a[3]);
        }
        _ => panic!("show | add | remove | named"),
    }
}
