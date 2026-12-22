//! I/O registers. Only a few behave like hardware so far; the others just
//! remember what was written, and their first use is reported.

use crate::report::current_function;
use std::collections::BTreeSet;

const BASE : u32 = 0x0400_0000;
const SIZE : usize = 0x2000;

const DISPSTAT : u32 = BASE + 0x04;
const VCOUNT : u32 = BASE + 0x06;
const IME : u32 = BASE + 0x208;
const IE : u32 = BASE + 0x210;
const IF : u32 = BASE + 0x214;

const LINES : u16 = 263;
const VBLANK_START : u16 = 192;

pub struct Io {
    registers : Vec<u8>,
    /// Registers that were already reported, with whether it was a write.
    seen : BTreeSet<(u32, bool)>,
    /// Report the first use of unknown registers.
    pub verbose : bool,
    pub frame : u32,
    /// Stop when this many frames have passed.
    pub frame_limit : Option<u32>,
}

impl Default for Io {
    fn default() -> Io {
        Io { registers : vec![0; SIZE], seen : BTreeSet::new(), verbose : false, frame : 0, frame_limit : None }
    }
}

impl Io {
    fn get(&self, addr : u32) -> u16 {
        let at = (addr - BASE) as usize;
        u16::from_le_bytes([self.registers[at], self.registers[at + 1]])
    }

    fn set(&mut self, addr : u32, value : u16) {
        let at = (addr - BASE) as usize;
        self.registers[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn request_interrupt(&mut self, bit : u32) {
        let at = IF + bit / 16 * 2;
        self.set(at, self.get(at) | 1 << (bit % 16));
    }

    /// `size` is 1, 2 or 4 bytes and `addr` a multiple of it.
    pub fn read(&mut self, addr : u32, size : u32) -> u32 {
        let at = (addr - BASE) as usize;
        let bytes = self.registers.get(at..at + size as usize).unwrap_or(&[]);
        let value = bytes.iter().rev().fold(0, |value, &byte| value << 8 | byte as u32);
        self.report(addr, size, false, value);
        value
    }

    pub fn write(&mut self, addr : u32, size : u32, value : u32) {
        self.report(addr, size, true, value);
        for (at, byte) in (addr..).zip(value.to_le_bytes()).take(size as usize) {
            let Some(old) = self.registers.get_mut((at - BASE) as usize) else {
                continue;
            };
            *old = match at & !1 {
                VCOUNT => *old,
                DISPSTAT if at == DISPSTAT => *old & 7 | byte & !7, // status bits
                _ if at & !3 == IF => *old & !byte, // writing 1 acknowledges
                _ => byte,
            };
        }
    }

    /// One more line of the screen is done. GBATEK, "LCD I/O Interrupts and
    /// Status" and "DS Video Stuff".
    pub fn next_line(&mut self) {
        let line = (self.get(VCOUNT) + 1) % LINES;
        self.set(VCOUNT, line);
        let status = self.get(DISPSTAT);
        // The line to compare with has its top bit in bit 7
        let matches = line == status >> 8 | (status & 0x80) << 1;
        let vblank = (VBLANK_START..LINES - 1).contains(&line);
        self.set(DISPSTAT, status & !5 | vblank as u16 | (matches as u16) << 2);

        if line == VBLANK_START {
            self.frame += 1;
            if status & 8 != 0 {
                self.request_interrupt(0);
            }
            if self.frame_limit.is_some_and(|limit| self.frame >= limit) {
                panic!("{} kare geçti, süre doldu", self.frame);
            }
        }
        if matches && status & 0x20 != 0 {
            self.request_interrupt(2);
        }
    }

    fn report(&mut self, addr : u32, size : u32, write : bool, value : u32) {
        let known = matches!(addr & !3, DISPSTAT | IME | IE | IF);
        if known || !self.verbose || !self.seen.insert((addr, write)) {
            return;
        }
        let arrow = if write { "<-" } else { "->" };
        let bits = size * 8;
        eprintln!("io  {addr:#010x} {arrow} {value:#x} ({bits} bit)  {:#010x} içinde", current_function());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines advance, VBlank sets its status bit and requests an interrupt
    /// only if enabled; a request stays until it is acknowledged.
    #[test]
    fn vblank_status_and_interrupt() {
        let mut io = Io::default();
        (0..192).for_each(|_| io.next_line());
        assert_eq!((io.read(VCOUNT, 2), io.read(DISPSTAT, 2) & 1, io.read(IF, 4)), (192, 1, 0));

        io.write(DISPSTAT, 2, 8);
        (0..LINES).for_each(|_| io.next_line());
        assert_eq!((io.frame, io.read(IF, 4)), (2, 1));
        io.write(IF, 4, 2);
        assert_eq!(io.read(IF, 4), 1);
        io.write(IF, 4, 1);
        assert_eq!(io.read(IF, 4), 0);
    }

    /// The compare line has 9 bits, split over DISPSTAT.
    #[test]
    fn line_match_uses_all_bits() {
        let mut io = Io::default();
        io.write(DISPSTAT, 2, 0x04A0); // line 0x104, interrupt enabled
        (0..0x104).for_each(|_| io.next_line());
        assert_eq!((io.read(DISPSTAT, 2) >> 2 & 1, io.read(IF, 4)), (1, 4));
        io.next_line();
        assert_eq!(io.read(DISPSTAT, 2) >> 2 & 1, 0);
    }
}
