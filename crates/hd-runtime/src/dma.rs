//! Copies that the hardware makes on its own. Source: GBATEK, "DS DMA
//! Transfers" and "GBA DMA Transfers".

use crate::Memory;

/// How far a channel has come.
#[derive(Default, Clone, Copy)]
pub struct Position {
    from : u32,
    to : u32,
}

// Values of the start field in the control register
const IMMEDIATELY : u32 = 0;
const CARD : u32 = 5;
const GEOMETRY : u32 = 7;

fn start_mode(control : u32) -> u32 {
    control >> 27 & 7
}

/// A channel was just switched on.
pub fn start(mem : &mut Memory, channel : u32) {
    let [source, target, control] = mem.io.dma_registers(channel);
    mem.dma[channel as usize] = Position { from : source, to : target };
    match start_mode(control) {
        // The CPU waits meanwhile on the DS too, so the game cannot tell the
        // difference except by the time it takes
        //
        // The 3D engine always has room for more commands
        IMMEDIATELY | GEOMETRY => {
            transfer(mem, channel);
            mem.io.dma_done(channel, true);
        }
        CARD => {} // waits for `card_ready`
        other => {
            let when = ["", "VBlank", "HBlank", "ekran başı", "ekrana görüntü", "", "GBA yuvası", "3D komutları"];
            panic!(
                "DMA {channel}: \"{}\" ile başlama henüz yok ({source:#010x} -> {target:#010x}, {control:#010x})",
                when[other as usize]
            );
        }
    }
}

/// The card has data: a channel that waits for it takes all of it. Each word
/// starts a transfer, usually of just that word.
pub fn card_ready(mem : &mut Memory) {
    while mem.io.card.has_data() {
        let waiting = (0..4).find(|&channel| {
            let [_, _, control] = mem.io.dma_registers(channel);
            control >> 31 == 1 && start_mode(control) == CARD
        });
        let Some(channel) = waiting else {
            return;
        };
        let [source, target, control] = mem.io.dma_registers(channel);
        // Not a card read: without this check the loop would never end
        assert_eq!(source, 0x0410_0010, "DMA {channel} kartı bekliyor ama karttan okumuyor");
        transfer(mem, channel);
        let repeat = control >> 25 & 1 == 1;
        if repeat && control >> 21 & 3 == 3 {
            mem.dma[channel as usize].to = target;
        }
        mem.io.dma_done(channel, !repeat);
    }
}

/// Copies as many units as the control register says.
fn transfer(mem : &mut Memory, channel : u32) {
    let [_, _, control] = mem.io.dma_registers(channel);
    let words = control >> 26 & 1 == 1;
    let size : u32 = if words { 4 } else { 2 };
    let count = match control & 0x1F_FFFF {
        0 => 0x20_0000,
        count => count,
    };
    let step = |direction : u32| match direction & 3 {
        1 => size.wrapping_neg(),
        2 => 0,
        _ => size,
    };
    let (source_step, target_step) = (step(control >> 23), step(control >> 21));

    // The memory inside the CPU is not on the bus: DTCM does not hide what
    // lies below it, and ITCM cannot be reached
    let dtcm = mem.dtcm_base.take();
    let reachable = |addr : u32| addr >> 24 >= 2;
    let Position { mut from, mut to } = mem.dma[channel as usize];
    from &= 0x0FFF_FFFF & !(size - 1);
    to &= 0x0FFF_FFFF & !(size - 1);
    for _ in 0..count {
        let value = match (reachable(from), words) {
            (false, _) => 0,
            (true, true) => mem.read32(from),
            (true, false) => mem.read16(from) as u32,
        };
        match (reachable(to), words) {
            (false, _) => {}
            (true, true) => mem.write32(to, value),
            (true, false) => mem.write16(to, value as u16),
        }
        from = from.wrapping_add(source_step);
        to = to.wrapping_add(target_step);
    }
    mem.dtcm_base = dtcm;
    mem.dma[channel as usize] = Position { from, to };
}

#[cfg(test)]
mod tests {
    use super::*;

    const DMA3 : u32 = 0x0400_00D4;
    const A : u32 = 0x0200_0000;
    const B : u32 = 0x0200_0100;

    fn transfer(mem : &mut Memory, source : u32, target : u32, control : u32) {
        mem.write32(DMA3, source);
        mem.write32(DMA3 + 4, target);
        mem.write32(DMA3 + 8, control);
        assert_eq!(mem.read32(DMA3 + 8), control & 0x7FFF_FFFF);
    }

    /// Both sizes and all directions; the target is only written as far as
    /// the count says.
    #[test]
    fn copies_and_fills() {
        let mut mem = Memory::default();
        mem.load(A, &[1, 2, 3, 4, 5, 6, 7, 8]);
        transfer(&mut mem, A, B, 0x8400_0002);
        assert_eq!(mem.dump(B, 9), [1, 2, 3, 4, 5, 6, 7, 8, 0]);
        transfer(&mut mem, A, B, 0x8100_0003); // fixed source
        assert_eq!(mem.dump(B, 8), [1, 2, 1, 2, 1, 2, 7, 8]);
        transfer(&mut mem, A + 6, B, 0x8080_0004); // backwards
        assert_eq!(mem.dump(B, 8), [7, 8, 5, 6, 3, 4, 1, 2]);
        transfer(&mut mem, A, B, 0x8440_0002); // fixed target
        assert_eq!(mem.dump(B, 8), [5, 6, 7, 8, 3, 4, 1, 2]);
    }

    /// The transfer starts when only the upper half of the control register is
    /// written, but not again while the channel is already on.
    #[test]
    fn starts_once_and_interrupts() {
        let mut mem = Memory::default();
        mem.write32(A, 7);
        mem.write32(DMA3, A);
        mem.write32(DMA3 + 4, B);
        mem.write16(DMA3 + 8, 1);
        assert_eq!(mem.read32(B), 0);
        mem.write16(DMA3 + 10, 0xC400);
        assert_eq!((mem.read32(B), mem.read32(0x0400_0214)), (7, 1 << 11));
    }

    /// A channel that waits for the card stores the whole answer, whether it
    /// was switched on before the command or after it, and stays on.
    #[test]
    fn stores_what_the_card_sends() {
        for channel_first in [true, false] {
            let mut mem = Memory::default();
            mem.io.card = crate::Card::new((0..0x4000u32).flat_map(|n| (n * 4).to_le_bytes()).collect());
            let channel = |mem : &mut Memory| {
                mem.write32(DMA3, 0x0410_0010);
                mem.write32(DMA3 + 4, B);
                mem.write32(DMA3 + 8, 0xAF00_0001);
            };
            mem.write8(0x0400_01A1, 0xC0);
            mem.load(0x0400_01A8, &[0xB7, 0, 0, 0x90, 0, 0, 0, 0]);
            if channel_first {
                channel(&mut mem);
            }
            mem.write32(0x0400_01A4, 0xA100_0000);
            if !channel_first {
                channel(&mut mem);
            }
            assert_eq!((mem.read32(B), mem.read32(B + 0x1FC), mem.read32(B + 0x200)), (0x9000, 0x91FC, 0));
            assert_eq!((mem.read32(0x0400_01A4) >> 31, mem.read32(DMA3 + 8) >> 31), (0, 1));
            assert_eq!(mem.read32(0x0400_0214), 1 << 19);
        }
    }

    /// DMA sees main memory below DTCM.
    #[test]
    fn does_not_see_dtcm() {
        let mut mem = Memory::default();
        mem.write32(0x027E_0000, 1);
        mem.dtcm_base = Some(0x027E_0000);
        mem.write32(0x027E_0000, 2);
        transfer(&mut mem, 0x027E_0000, B, 0x8400_0001);
        assert_eq!((mem.read32(B), mem.read32(0x027E_0000)), (1, 2));
    }
}
