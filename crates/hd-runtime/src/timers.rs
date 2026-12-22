//! The four timers of the ARM9. Source: GBATEK, "GBA Timers" and "DS Timers".
//!
//! Time passes a screen line at a time, so a counter can be up to 64 us
//! behind the console.

/// Clocks of the 33 MHz bus in a line: 355 dots of 6. GBATEK, "DS Video Stuff".
pub const CLOCKS_PER_LINE : u32 = 355 * 6;

// Bits of the control register; 0-1 select how many clocks make a step
const COUNT_UP : u8 = 1 << 2;
const INTERRUPT : u8 = 1 << 6;
const RUNNING : u8 = 1 << 7;

#[derive(Clone, Copy, Default)]
struct Timer {
    reload : [u8; 2],
    counter : u16,
    control : u8,
    /// Clocks since the last step.
    clocks : u32,
}

#[derive(Default)]
pub struct Timers([Timer; 4]);

impl Timers {
    /// `offset` counts bytes from the first register.
    pub fn read(&self, offset : u32, size : u32) -> u32 {
        let timer = &self.0[offset as usize / 4];
        let word = (timer.control as u32) << 16 | timer.counter as u32;
        word >> (offset % 4 * 8) & u32::MAX >> (32 - size * 8)
    }

    /// The lower half is only the value to start from, not the counter.
    pub fn write(&mut self, offset : u32, size : u32, value : u32) {
        let timer = &mut self.0[offset as usize / 4];
        for (at, byte) in (offset % 4..).zip(value.to_le_bytes()).take(size as usize) {
            match at {
                0 | 1 => timer.reload[at as usize] = byte,
                2 => {
                    if byte & RUNNING != 0 && timer.control & RUNNING == 0 {
                        timer.counter = u16::from_le_bytes(timer.reload);
                        timer.clocks = 0;
                    }
                    timer.control = byte;
                }
                _ => {}
            }
        }
    }

    /// Lets time pass. Returns which timers ask for an interrupt.
    pub fn advance(&mut self, clocks : u32) -> [bool; 4] {
        // How often the timer before this one went back to its start
        let mut before = 0;
        std::array::from_fn(|n| {
            let timer = &mut self.0[n];
            if timer.control & RUNNING == 0 {
                before = 0;
                return false;
            }
            let steps = if n > 0 && timer.control & COUNT_UP != 0 {
                before
            } else {
                let length = [1, 64, 256, 1024][timer.control as usize & 3];
                timer.clocks += clocks;
                let steps = timer.clocks / length;
                timer.clocks %= length;
                steps
            };
            before = timer.step(steps);
            before > 0 && timer.control & INTERRUPT != 0
        })
    }
}

impl Timer {
    /// Returns how often the counter overflowed.
    fn step(&mut self, steps : u32) -> u32 {
        let mut counter = self.counter as u32 + steps;
        let mut overflows = 0;
        while counter > 0xFFFF {
            counter = counter - 0x1_0000 + u16::from_le_bytes(self.reload) as u32;
            overflows += 1;
        }
        self.counter = counter as u16;
        overflows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The way this game starts its clock: a step every 64 clocks.
    #[test]
    fn counts_steps_and_keeps_the_rest() {
        let mut timers = Timers::default();
        timers.write(2, 2, 0xC1);
        (0..64).for_each(|_| assert_eq!(timers.advance(CLOCKS_PER_LINE), [false; 4]));
        assert_eq!((timers.read(0, 2), timers.read(2, 2)), (CLOCKS_PER_LINE, 0xC1));
        timers.write(2, 2, 0x41);
        timers.advance(CLOCKS_PER_LINE);
        assert_eq!(timers.read(0, 4), 0x41 << 16 | CLOCKS_PER_LINE); // stopped
    }

    /// The start value is used at the start and after every overflow, not when
    /// it is written.
    #[test]
    fn starts_again_from_the_reload_value() {
        let mut timers = Timers::default();
        timers.write(4, 4, 0xC0 << 16 | 0xFFF0);
        assert_eq!(timers.read(4, 2), 0xFFF0);
        timers.write(4, 2, 0xFF00);
        assert_eq!(timers.read(4, 2), 0xFFF0);
        assert_eq!(timers.advance(15), [false; 4]);
        assert_eq!(timers.advance(1), [false, true, false, false]);
        assert_eq!(timers.read(4, 2), 0xFF00);
        assert_eq!(timers.advance(0x105), [false, true, false, false]);
        assert_eq!(timers.read(4, 2), 0xFF05);
    }

    /// A timer can count the overflows of the one before it; no interrupt
    /// without its bit.
    #[test]
    fn counts_the_timer_before() {
        let mut timers = Timers::default();
        timers.write(8, 4, 0x80 << 16 | 0xFFFF);
        timers.write(12, 4, 0xC4 << 16 | 0xFFFD);
        assert_eq!(timers.advance(2), [false; 4]);
        assert_eq!(timers.read(12, 2), 0xFFFF);
        assert_eq!(timers.advance(1), [false, false, false, true]);
        assert_eq!(timers.read(12, 2), 0xFFFD);
    }
}
