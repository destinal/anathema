//! Network cards may not transfer when the kernel starts. A card that the firmware used (network boot, HTTP boot) holds
//! the firmware's receive ring, and as long as its bus mastering is on it writes every broadcast on the wire into that
//! memory, which belongs to macOS once the boot services are gone: until our driver resets the card, or for ever when no
//! driver takes it. So after exit_boot_services, when nothing reads over the network any more, the loader clears the
//! command register's Bus Master Enable bit of every network function. The driver sets it again when it wants it.
//!
//! Only PCI class 02 (Ethernet 02/00, Wi-Fi 02/80 and the rest of the class) with a normal header is touched. Drives,
//! USB controllers (keyboards and USB network adapters hang on them), display cards and bridges stay as they are: a
//! bridge without the bit cuts off everything behind it.
//!
//! It does not help the I219: its driver has to switch bus mastering on before the reset, with the old ring still in.
//!
//! Off unless the boot line has `anxnetdma=0`, until it has started on real PCs.

/// The boot argument: no transfers by network cards at the hand-over
pub const ARG: &str = "anxnetdma=0";
/// Bus Master Enable in the command register
pub const MASTER: u32 = 4;

pub fn wanted(args: &str) -> bool {
    args.split_whitespace().any(|a| a == ARG)
}

/// Configuration space of PCI segment 0 by dword: (bus, device, function, offset)
pub trait Config {
    fn read32(&mut self, at: (u8, u8, u8), off: u8) -> u32;
    fn write32(&mut self, at: (u8, u8, u8), off: u8, v: u32);
}

/// One network function: its address, id dword and command register before and after
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Card {
    pub at: (u8, u8, u8),
    pub id: u32,
    pub before: u16,
    pub after: u16,
}

/// Clears bus mastering of every network function and tells `seen` about each. No allocation: it runs after
/// exit_boot_services, where nobody else uses the configuration ports either.
pub fn quiet(c: &mut dyn Config, seen: &mut dyn FnMut(Card)) {
    for bus in 0..=255u8 {
        for dev in 0..32u8 {
            for func in 0..8u8 {
                let at = (bus, dev, func);
                let id = c.read32(at, 0);
                if id & 0xffff == 0xffff || id & 0xffff == 0 {
                    // without a function 0 there is no device
                    if func == 0 {
                        break;
                    }
                    continue;
                }
                let header = c.read32(at, 0x0c) >> 16 & 0xff;
                if c.read32(at, 8) >> 24 == 2 && header & 0x7f == 0 {
                    let before = c.read32(at, 4) as u16;
                    if before as u32 & MASTER != 0 {
                        // the upper half is the status register, whose bits are cleared by writing 1: zeros leave it
                        c.write32(at, 4, before as u32 & !MASTER);
                    }
                    // read back: the write has reached the card, and transfers sent before it are in memory
                    seen(Card { at, id, before, after: c.read32(at, 4) as u16 });
                }
                if func == 0 && header & 0x80 == 0 {
                    break;
                }
            }
        }
    }
}
