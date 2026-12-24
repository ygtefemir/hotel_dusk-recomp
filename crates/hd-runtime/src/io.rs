//! I/O registers. Only a few behave like hardware so far; the others just
//! remember what was written, and their first use is reported.

use crate::card::Card;
use crate::geometry::Geometry;
use crate::math;
use crate::raster::Rules;
use crate::report::current_function;
use crate::timers::{CLOCKS_PER_LINE, Timers};
use std::collections::{BTreeSet, VecDeque};

const BASE : u32 = 0x0400_0000;
const SIZE : usize = 0x2000;

const DISPSTAT : u32 = BASE + 0x04;
const VCOUNT : u32 = BASE + 0x06;
/// Source, target and control of four channels, 12 bytes each.
const DMA : u32 = BASE + 0xB0;
const DMA_END : u32 = BASE + 0xE0;
const DMA_ENABLE : u16 = 1 << 15; // in the upper half of the control register
const TIMERS : u32 = BASE + 0x100;
const TIMERS_END : u32 = BASE + 0x110;
/// Interrupt of the first timer, the others follow.
const TIMER_INTERRUPT : u32 = 3;
/// Buttons, 0 while pressed. GBATEK, "GBA Keypad Input".
const KEYINPUT : u32 = BASE + 0x130;
pub const DISPCAPCNT : u32 = BASE + 0x64;
const IPCSYNC : u32 = BASE + 0x180;
const IPCFIFOCNT : u32 = BASE + 0x184;
const IPCFIFOSEND : u32 = BASE + 0x188;
const AUXSPICNT : u32 = BASE + 0x1A0;
const ROMCTRL : u32 = BASE + 0x1A4;
const CARD_COMMAND : u32 = BASE + 0x1A8;
pub const VRAMCNT : u32 = BASE + 0x240;
pub const VRAMCNT_END : u32 = BASE + 0x24A;
pub const POWCNT1 : u32 = BASE + 0x304;
const EXMEMCNT : u32 = BASE + 0x204;
const IME : u32 = BASE + 0x208;
const IE : u32 = BASE + 0x210;
const IF : u32 = BASE + 0x214;

// Control, inputs (64 bits each) and results of the unit in math.rs
const DIVCNT : u32 = BASE + 0x280;
const DIV_NUMER : u32 = BASE + 0x290;
const DIV_DENOM : u32 = BASE + 0x298;
const DIV_RESULT : u32 = BASE + 0x2A0;
const DIVREM_RESULT : u32 = BASE + 0x2A8;
const SQRTCNT : u32 = BASE + 0x2B0;
const SQRT_RESULT : u32 = BASE + 0x2B4;
const SQRT_PARAM : u32 = BASE + 0x2B8;
const MATH_END : u32 = BASE + 0x2C0;

// The 3D engine, see geometry.rs
const GXFIFO : u32 = BASE + 0x400;
const GX_PORTS : u32 = BASE + 0x440;
const GXSTAT : u32 = BASE + 0x600;
const DISP_1DOT_DEPTH : u32 = BASE + 0x610;
const GX_END : u32 = BASE + 0x6A4;
const GXFIFO_INTERRUPT : u32 = 21;

const IPCFIFORECV : u32 = BASE + 0x10_0000;
const CARD_DATA : u32 = BASE + 0x10_0010;

const LINES : u16 = 263;
const VBLANK_START : u16 = 192;

/// Words that fit into each message queue.
const FIFO_SIZE : usize = 16;
// Bits of IPCFIFOCNT
const SEND_EMPTY : u16 = 1;
const SEND_FULL : u16 = 1 << 1;
const SEND_EMPTY_IRQ : u16 = 1 << 2;
const SEND_CLEAR : u32 = 1 << 3;
const RECV_EMPTY : u16 = 1 << 8;
const RECV_FULL : u16 = 1 << 9;
const RECV_IRQ : u16 = 1 << 10;
const FIFO_ERROR : u16 = 1 << 14;
const FIFO_ENABLE : u16 = 1 << 15;

pub struct Io {
    registers : Vec<u8>,
    /// Messages between the CPUs that were not read yet.
    to_arm7 : VecDeque<u32>,
    to_arm9 : VecDeque<u32>,
    /// What the ARM9 reads again when `to_arm9` is empty.
    last_received : u32,
    pub card : Card,
    pub geometry : Geometry,
    /// For the scene that `geometry` has ready.
    pub rules : Rules,
    timers : Timers,
    /// A DMA channel that was just switched on; its transfer needs all memory,
    /// so `Memory` runs it.
    pub dma_start : Option<u32>,
    /// Where the transformed backgrounds 2 and 3 of both engines start in the
    /// next line: x and y, with 8 bits after the point.
    pub references : [[[i32; 2]; 2]; 2],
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
        let mut io = Io {
            registers : vec![0; SIZE],
            to_arm7 : VecDeque::new(),
            to_arm9 : VecDeque::new(),
            last_received : 0,
            card : Card::default(),
            geometry : Geometry::default(),
            rules : Rules::default(),
            timers : Timers::default(),
            dma_start : None,
            references : Default::default(),
            seen : BTreeSet::new(),
            verbose : false,
            frame : 0,
            frame_limit : None,
        };
        io.set(KEYINPUT, 0x3FF);
        io.update_fifo(|_| {});
        io
    }
}

impl Io {
    pub fn get(&self, addr : u32) -> u16 {
        let at = (addr - BASE) as usize;
        u16::from_le_bytes([self.registers[at], self.registers[at + 1]])
    }

    fn set(&mut self, addr : u32, value : u16) {
        let at = (addr - BASE) as usize;
        self.registers[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn get32(&self, addr : u32) -> u32 {
        (self.get(addr + 2) as u32) << 16 | self.get(addr) as u32
    }

    fn set32(&mut self, addr : u32, value : u32) {
        self.set(addr, value as u16);
        self.set(addr + 2, (value >> 16) as u16);
    }

    pub fn request_interrupt(&mut self, bit : u32) {
        let at = IF + bit / 16 * 2;
        self.set(at, self.get(at) | 1 << (bit % 16));
    }

    /// Whether an interrupt is requested and nothing but the CPU itself can
    /// hold it back. GBATEK, "DS Interrupts".
    pub fn interrupt_pending(&self) -> bool {
        let both = |half : u32| self.get(IE + half) & self.get(IF + half) != 0;
        self.get(IME) & 1 == 1 && (both(0) || both(2))
    }

    /// `size` is 1, 2 or 4 bytes and `addr` a multiple of it.
    pub fn read(&mut self, addr : u32, size : u32) -> u32 {
        if addr == IPCFIFORECV {
            return self.receive();
        }
        if addr == CARD_DATA {
            let word = self.card.next_word();
            self.update_card(word.is_some());
            return word.unwrap_or(0);
        }
        if (GXSTAT..GX_END).contains(&addr) {
            let word = self.geometry.read(addr - BASE);
            return word >> (addr % 4 * 8) & u32::MAX >> (32 - size * 8);
        }
        if (TIMERS..TIMERS_END).contains(&addr) {
            return self.timers.read(addr - TIMERS, size);
        }
        let at = (addr - BASE) as usize;
        let bytes = self.registers.get(at..at + size as usize).unwrap_or(&[]);
        let value = bytes.iter().rev().fold(0, |value, &byte| value << 8 | byte as u32);
        self.report(addr, size, false, value);
        value
    }

    pub fn write(&mut self, addr : u32, size : u32, value : u32) {
        self.report(addr, size, true, value);
        match addr & !3 {
            IPCSYNC | IPCFIFOCNT => return self.write_ipc(addr, size, value),
            IPCFIFOSEND => return self.send(value),
            GXFIFO..GX_END => return self.write_geometry(addr, size, value),
            TIMERS..TIMERS_END => return self.timers.write(addr - TIMERS, size, value),
            _ => {}
        }
        let channel = (DMA..DMA_END).contains(&addr).then(|| (addr - DMA) / 12);
        let was_enabled = channel.is_some_and(|channel| self.dma_enabled(channel));
        for (at, byte) in (addr..).zip(value.to_le_bytes()).take(size as usize) {
            let Some(old) = self.registers.get_mut((at - BASE) as usize) else {
                continue;
            };
            *old = match at & !1 {
                VCOUNT | KEYINPUT => *old,
                DISPSTAT if at == DISPSTAT => *old & 7 | byte & !7, // status bits
                _ if at & !3 == IF => *old & !byte, // writing 1 acknowledges
                _ => byte,
            };
        }
        if let Some((register, place)) = reference_registers().find(|(register, _)| *register == addr & !3) {
            self.load_reference(register, place);
        }
        if (DIVCNT..MATH_END).contains(&addr) {
            self.calculate();
        }
        if addr & !3 == IF {
            self.request_geometry_interrupt();
        }
        self.dma_start = channel.filter(|&channel| !was_enabled && self.dma_enabled(channel));
        if addr & !3 == ROMCTRL {
            self.write_romctrl(addr % 4 + size == 4 && value >> (size * 8 - 1) == 1);
        }
    }

    fn write_geometry(&mut self, addr : u32, size : u32, value : u32) {
        match addr & !3 {
            GXFIFO..GX_PORTS => self.geometry.write_fifo(value),
            GX_PORTS..GXSTAT => self.geometry.write_port((addr >> 2) as u8, value),
            GXSTAT => {
                // Only the bytes that are written change
                let shift = addr % 4 * 8;
                let written = u32::MAX >> (32 - size * 8) << shift;
                let old = self.geometry.status() & !(1 << 15);
                self.geometry.write_status(old & !written | value << shift);
            }
            DISP_1DOT_DEPTH => self.geometry.one_dot_depth = value & 0x7FFF,
            _ => {}
        }
        self.request_geometry_interrupt();
    }

    /// This request comes back at once if its reason is still there.
    fn request_geometry_interrupt(&mut self) {
        if self.geometry.wants_interrupt() {
            self.request_interrupt(GXFIFO_INTERRUPT);
        }
    }

    /// Shows which buttons are pressed; the bits after the first ten are not
    /// in this register.
    pub fn show_buttons(&mut self, pressed : u16) {
        self.set(KEYINPUT, !pressed & 0x3FF);
    }

    /// The display capture is over.
    pub fn capture_done(&mut self) {
        self.set(DISPCAPCNT + 2, self.get(DISPCAPCNT + 2) & 0x7FFF);
    }

    /// Backgrounds 2 and 3 start again from their registers. GBATEK, "LCD I/O
    /// BG Rotation/Scaling".
    pub fn reload_references(&mut self) {
        reference_registers().for_each(|(register, place)| self.load_reference(register, place));
    }

    fn load_reference(&mut self, register : u32, [engine, bg, axis] : [usize; 3]) {
        self.references[engine][bg][axis] = (self.get32(register) << 4) as i32 >> 4; // 28 bits
    }

    /// Moves on to the next line, by the matrix fields for one step down.
    pub fn advance_references(&mut self) {
        for (register, [engine, bg, axis]) in reference_registers() {
            let step = self.get((register & !0xF) + 2 + 4 * axis as u32) as i16;
            let place = &mut self.references[engine][bg][axis];
            *place = place.wrapping_add(step as i32);
        }
    }

    /// The control registers of video memory banks A-I; WRAMCNT is in between.
    pub fn vram_controls(&self) -> [u8; 9] {
        [0, 1, 2, 3, 4, 5, 6, 8, 9].map(|n| self.registers[(VRAMCNT - BASE) as usize + n])
    }

    /// Results are there at once, so the busy bits are never set.
    fn calculate(&mut self) {
        let get64 = |addr| (self.get32(addr + 4) as u64) << 32 | self.get32(addr) as u64;
        let (numerator, denominator, square) = (get64(DIV_NUMER), get64(DIV_DENOM), get64(SQRT_PARAM));
        let (mode, wide_root) = (self.get(DIVCNT) & 3, self.get(SQRTCNT) & 1);
        let (quotient, remainder) = math::divide(mode, numerator as i64, denominator as i64);
        let root = if wide_root == 1 { square } else { square & 0xFFFF_FFFF }.isqrt();
        for (addr, value) in [(DIV_RESULT, quotient as u64), (DIVREM_RESULT, remainder as u64)] {
            self.set32(addr, value as u32);
            self.set32(addr + 4, (value >> 32) as u32);
        }
        self.set32(SQRT_RESULT, root as u32);
        self.set(DIVCNT, mode | ((denominator == 0) as u16) << 14);
        self.set(SQRTCNT, wide_root);
    }

    fn dma_enabled(&self, channel : u32) -> bool {
        self.get(DMA + channel * 12 + 10) & DMA_ENABLE != 0
    }

    /// Source, target and control register of a DMA channel.
    pub fn dma_registers(&self, channel : u32) -> [u32; 3] {
        [0, 4, 8].map(|offset| self.get32(DMA + channel * 12 + offset))
    }

    /// A transfer is complete; `off` also switches the channel off.
    pub fn dma_done(&mut self, channel : u32, off : bool) {
        let control = DMA + channel * 12 + 10;
        if off {
            self.set(control, self.get(control) & !DMA_ENABLE);
        }
        if self.get(control) >> 14 & 1 == 1 {
            self.request_interrupt(8 + channel);
        }
    }

    /// ROMCTRL was written; `start` sends the command to the card.
    fn write_romctrl(&mut self, start : bool) {
        if start {
            let command = std::array::from_fn(|n| self.registers[(CARD_COMMAND - BASE) as usize + n]);
            self.card.command(command, self.get32(ROMCTRL) >> 24 & 7);
        }
        self.update_card(start);
    }

    /// Bit 31 of ROMCTRL shows a running transfer, bit 23 that a word can be
    /// read. Here the card never lets the game wait for a word. `changed`
    /// tells whether the transfer may have ended just now.
    fn update_card(&mut self, changed : bool) {
        let busy = self.card.has_data();
        let status = if busy { 0x8080 } else { 0 };
        self.set(ROMCTRL + 2, self.get(ROMCTRL + 2) & !0x8080 | status);
        if changed && !busy && self.get(AUXSPICNT) >> 14 & 1 == 1 {
            self.request_interrupt(19);
        }
    }

    /// IPCSYNC and IPCFIFOCNT, whose bits have different rules. The other half
    /// of both words is unused.
    fn write_ipc(&mut self, addr : u32, size : u32, value : u32) {
        let shift = addr % 4 * 8;
        let written = u32::MAX >> (32 - size * 8) << shift;
        let value = value << shift;
        let register = addr & !3;
        let writable : u16 = if register == IPCSYNC { 0x4F00 } else { SEND_EMPTY_IRQ | RECV_IRQ | FIFO_ENABLE };
        let changed = writable & written as u16;
        self.update_fifo(|io| {
            io.set(register, io.get(register) & !changed | value as u16 & changed);
            if register == IPCFIFOCNT {
                if value & SEND_CLEAR != 0 {
                    io.to_arm7.clear();
                }
                if value as u16 & FIFO_ERROR != 0 {
                    io.set(register, io.get(register) & !FIFO_ERROR); // writing 1 acknowledges
                }
            }
        });
    }

    /// Runs `change`, then brings the status bits up to date. An interrupt is
    /// requested only at the moment its condition becomes true.
    fn update_fifo(&mut self, change : impl FnOnce(&mut Io)) {
        let conditions = |io : &Io| {
            let control = io.get(IPCFIFOCNT);
            let send = control & SEND_EMPTY_IRQ != 0 && io.to_arm7.is_empty();
            let receive = control & RECV_IRQ != 0 && !io.to_arm9.is_empty();
            [(17, send), (18, receive)]
        };
        let before = conditions(self);
        change(self);
        for ((bit, now), (_, before)) in conditions(self).into_iter().zip(before) {
            if now && !before {
                self.request_interrupt(bit);
            }
        }

        let bit = |bit : u16, on : bool| if on { bit } else { 0 };
        let status = bit(SEND_EMPTY, self.to_arm7.is_empty())
            | bit(SEND_FULL, self.to_arm7.len() == FIFO_SIZE)
            | bit(RECV_EMPTY, self.to_arm9.is_empty())
            | bit(RECV_FULL, self.to_arm9.len() == FIFO_SIZE);
        let others = self.get(IPCFIFOCNT) & !(SEND_EMPTY | SEND_FULL | RECV_EMPTY | RECV_FULL);
        self.set(IPCFIFOCNT, others | status);
    }

    fn fifo_error(&mut self) {
        self.set(IPCFIFOCNT, self.get(IPCFIFOCNT) | FIFO_ERROR);
    }

    /// The ARM9 sends a message; ignored while the queues are switched off.
    fn send(&mut self, message : u32) {
        if self.get(IPCFIFOCNT) & FIFO_ENABLE == 0 {
            return;
        }
        if self.to_arm7.len() == FIFO_SIZE {
            return self.fifo_error();
        }
        self.update_fifo(|io| io.to_arm7.push_back(message));
    }

    /// The ARM9 takes a message; it stays while the queues are switched off.
    fn receive(&mut self) -> u32 {
        if self.get(IPCFIFOCNT) & FIFO_ENABLE == 0 {
            return self.to_arm9.front().copied().unwrap_or(self.last_received);
        }
        match self.to_arm9.front() {
            Some(&message) => {
                self.last_received = message;
                self.update_fifo(|io| _ = io.to_arm9.pop_front());
            }
            None => self.fifo_error(),
        }
        self.last_received
    }

    /// What the ARM9 shows the ARM7 in IPCSYNC, 0-15.
    pub fn sync_from_arm9(&self) -> u16 {
        self.get(IPCSYNC) >> 8 & 0xF
    }

    /// Sets what the ARM9 sees from the ARM7 in IPCSYNC, 0-15.
    pub fn sync_to_arm9(&mut self, value : u16) {
        self.set(IPCSYNC, self.get(IPCSYNC) & !0xF | value & 0xF);
    }

    /// The ARM7 takes the next message of the ARM9.
    pub fn take_message(&mut self) -> Option<u32> {
        let message = self.to_arm7.front().copied()?;
        self.update_fifo(|io| _ = io.to_arm7.pop_front());
        Some(message)
    }

    /// The ARM7 sends a message; false if there is no room for it.
    pub fn post_message(&mut self, message : u32) -> bool {
        let room = self.to_arm9.len() < FIFO_SIZE;
        if room {
            self.update_fifo(|io| io.to_arm9.push_back(message));
        }
        room
    }

    /// Whether the GBA slot belongs to the ARM7 at the moment.
    pub fn gba_slot_is_arm7(&self) -> bool {
        self.get(EXMEMCNT) & 0x80 != 0
    }

    /// One more line of the screen is done. GBATEK, "LCD I/O Interrupts and
    /// Status" and "DS Video Stuff". Returns the number of the new line.
    pub fn next_line(&mut self) -> usize {
        let line = (self.get(VCOUNT) + 1) % LINES;
        self.set(VCOUNT, line);
        let status = self.get(DISPSTAT);
        // The line to compare with has its top bit in bit 7
        let matches = line == status >> 8 | (status & 0x80) << 1;
        let vblank = (VBLANK_START..LINES - 1).contains(&line);
        self.set(DISPSTAT, status & !5 | vblank as u16 | (matches as u16) << 2);

        if line == VBLANK_START {
            self.frame += 1;
            self.take_scene();
            self.request_geometry_interrupt();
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
        for (n, _) in self.timers.advance(CLOCKS_PER_LINE).into_iter().enumerate().filter(|(_, asks)| *asks) {
            self.request_interrupt(TIMER_INTERRUPT + n as u32);
        }
        line as usize
    }

    /// The 3D engine takes the finished scene, and the registers for it.
    pub fn take_scene(&mut self) {
        self.geometry.vblank();
        self.rules = Rules::new(self);
    }

    fn report(&mut self, addr : u32, size : u32, write : bool, value : u32) {
        // The registers of the 2D engines, see video.rs
        let video = matches!(addr & !0x1003, 0x0400_0000 | 0x0400_0008..0x0400_0068 | 0x0400_006C);
        let video = video || matches!(addr, 0x0400_0330..0x0400_03C0 | GXFIFO..GX_END);
        let known = video || matches!(
            addr & !3,
            DISPSTAT | DMA..DMA_END | TIMERS..TIMERS_END | KEYINPUT | IPCSYNC | IPCFIFOCNT | IPCFIFOSEND | AUXSPICNT..0x0400_01B0 | IME | IE | IF
                | DIVCNT..MATH_END | VRAMCNT..VRAMCNT_END | POWCNT1
        );
        if known || !self.verbose || !self.seen.insert((addr, write)) {
            return;
        }
        let arrow = if write { "<-" } else { "->" };
        let bits = size * 8;
        eprintln!("io  {addr:#010x} {arrow} {value:#x} ({bits} bit)  {:#010x} içinde", current_function());
    }
}

/// The registers BG2X to BG3Y of both engines, with their place in `references`.
fn reference_registers() -> impl Iterator<Item = (u32, [usize; 3])> {
    (0..8).map(|n| {
        let place = [n >> 2, n >> 1 & 1, n & 1];
        let offset = 0x28 + place[0] * 0x1000 + place[1] * 0x10 + place[2] * 4;
        (BASE + offset as u32, place)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines advance, VBlank sets its status bit and requests an interrupt
    /// only if enabled; a request stays until it is acknowledged.
    #[test]
    fn vblank_status_and_interrupt() {
        let mut io = Io::default();
        (0..192).for_each(|_| _ = io.next_line());
        assert_eq!((io.read(VCOUNT, 2), io.read(DISPSTAT, 2) & 1, io.read(IF, 4)), (192, 1, 0));

        io.write(DISPSTAT, 2, 8);
        (0..LINES).for_each(|_| _ = io.next_line());
        assert_eq!((io.frame, io.read(IF, 4)), (2, 1));
        io.write(IF, 4, 2);
        assert_eq!(io.read(IF, 4), 1);
        io.write(IF, 4, 1);
        assert_eq!(io.read(IF, 4), 0);
    }

    /// Messages arrive in order in both directions, and the status bits follow.
    #[test]
    fn fifo_order_and_status() {
        let mut io = Io::default();
        io.write(IPCFIFOSEND, 4, 1); // ignored, still switched off
        assert_eq!((io.read(IPCFIFOCNT, 2), io.take_message()), (0x0101, None));

        io.write(IPCFIFOCNT, 2, 0x8000);
        (0..16).for_each(|n| io.write(IPCFIFOSEND, 4, n));
        assert_eq!(io.read(IPCFIFOCNT, 2), 0x8102);
        io.write(IPCFIFOSEND, 4, 99); // no room
        assert_eq!(io.read(IPCFIFOCNT, 2), 0xC102);
        io.write(IPCFIFOCNT, 2, 0xC000);
        assert_eq!(io.read(IPCFIFOCNT, 2), 0x8102);
        assert_eq!((io.take_message(), io.take_message()), (Some(0), Some(1)));
        io.write(IPCFIFOCNT, 2, 0x8008);
        assert_eq!((io.read(IPCFIFOCNT, 2), io.take_message()), (0x8101, None));

        assert!((0..16).all(|n| io.post_message(n)) && !io.post_message(99));
        assert_eq!(io.read(IPCFIFOCNT, 2), 0x8201);
        assert!((0..16).all(|n| io.read(IPCFIFORECV, 4) == n));
        assert_eq!((io.read(IPCFIFORECV, 4), io.read(IPCFIFOCNT, 2)), (15, 0xC101));
    }

    /// Every write to the inputs gives new results, and only 32 bits of the
    /// number count for the root unless the 64-bit mode is on.
    #[test]
    fn math_registers() {
        let mut io = Io::default();
        assert_eq!(io.read(KEYINPUT, 2), 0x3FF);
        io.write(DIV_NUMER, 4, -100i32 as u32);
        assert_eq!(io.read(DIVCNT, 2), 0x4000); // division by zero
        io.write(DIV_DENOM, 4, 7);
        assert_eq!([DIVCNT, DIV_RESULT, DIV_RESULT + 4, DIVREM_RESULT].map(|addr| io.read(addr, 4) as i32), [0, -14, -1, -2]);

        io.write(SQRT_PARAM, 4, 99);
        io.write(SQRT_PARAM + 4, 4, 1);
        assert_eq!(io.read(SQRT_RESULT, 4), 9);
        io.write(SQRTCNT, 2, 1);
        assert_eq!(io.read(SQRT_RESULT, 4), 65536);
    }

    /// An acknowledged queue interrupt comes back only after its condition was
    /// false in between.
    #[test]
    fn fifo_interrupts_are_edge_triggered() {
        let mut io = Io::default();
        io.write(IPCFIFOCNT, 2, 0x8404);
        assert_eq!(io.read(IF, 4), 1 << 17);
        io.write(IF, 4, 1 << 17);
        io.post_message(1);
        assert_eq!(io.read(IF, 4), 1 << 18);
        io.write(IF, 4, 1 << 18);
        io.post_message(2);
        io.read(IPCFIFORECV, 4);
        assert_eq!(io.read(IF, 4), 0);
        io.read(IPCFIFORECV, 4);
        io.post_message(3);
        assert_eq!(io.read(IF, 4), 1 << 18);
    }

    /// Writing one byte leaves the other byte of a register alone.
    #[test]
    fn ipc_byte_writes() {
        let mut io = Io::default();
        io.sync_to_arm9(5);
        io.write(IPCSYNC + 1, 1, 0x43);
        io.write(IPCSYNC, 1, 0xFF);
        assert_eq!((io.read(IPCSYNC, 2), io.sync_from_arm9()), (0x4305, 3));
        io.write(IPCFIFOCNT + 1, 1, 0x84);
        io.write(IPCFIFOCNT, 1, 0x04);
        assert_eq!(io.read(IPCFIFOCNT, 2), 0x8505);
    }

    /// A command makes its words available one by one; the last one ends the
    /// transfer and requests an interrupt.
    #[test]
    fn card_transfer() {
        let card = Card::new((0..0x10000u32).map(|n| (n >> 2) as u8).collect());
        let mut io = Io { card, ..Io::default() };
        io.write(AUXSPICNT + 1, 1, 0xC0);
        io.write(CARD_COMMAND, 4, 0x0000_00B7); // address 0x00009004
        io.write(CARD_COMMAND + 2, 2, 0x9000);
        io.write(CARD_COMMAND + 4, 4, 0x04);
        io.write(ROMCTRL, 4, 0xA100_0000);
        let mut words = Vec::new();
        while io.read(ROMCTRL, 4) >> 31 == 1 {
            assert_eq!((io.read(ROMCTRL, 4) >> 23 & 1, io.read(IF, 4)), (1, 0));
            words.push(io.read(CARD_DATA, 4));
        }
        assert_eq!((words.len(), words[0], words[127]), (128, 0x0101_0101, 0x8080_8080));
        assert_eq!((io.read(ROMCTRL, 4), io.read(IF, 4)), (0x2100_0000, 1 << 19));
        io.write(IF, 4, 1 << 19);
        io.read(CARD_DATA, 4);
        assert_eq!(io.read(IF, 4), 0);
    }

    /// The compare line has 9 bits, split over DISPSTAT.
    #[test]
    fn line_match_uses_all_bits() {
        let mut io = Io::default();
        io.write(DISPSTAT, 2, 0x04A0); // line 0x104, interrupt enabled
        (0..0x104).for_each(|_| _ = io.next_line());
        assert_eq!((io.read(DISPSTAT, 2) >> 2 & 1, io.read(IF, 4)), (1, 4));
        io.next_line();
        assert_eq!(io.read(DISPSTAT, 2) >> 2 & 1, 0);
    }
}
