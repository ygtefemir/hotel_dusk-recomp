//! The clock of the console, which only the ARM7 can read.

use super::Reply;
use crate::Memory;
use chrono::{Datelike, NaiveDateTime, Timelike};

pub const CHANNEL : u32 = 5;

/// The ARM7 leaves the date and time here, seen in the function at 0x020cc4c0.
const DATE : u32 = 0x027F_FDE8;
const TIME : u32 = 0x027F_FDEC;

/// The only request the game makes, at 0x020ccbe0.
const READ_DATE_AND_TIME : u32 = 0x10;

/// Answers a request with `now`.
pub(super) fn answer(mem : &mut Memory, data : u32, now : NaiveDateTime) -> Reply {
    // Bits 8-14 are the command; the answer repeats it, with 0 (success) below
    let command = (data >> 8) & 0x7F;
    if command != READ_DATE_AND_TIME {
        return Reply::Unknown;
    }
    let weekday = now.weekday().num_days_from_monday(); // the game works it out itself
    let date = [bcd(now.year() as u32 % 100), bcd(now.month()), bcd(now.day()), weekday as u8];
    let afternoon = if now.hour() >= 12 { 0x40 } else { 0 };
    let time = [bcd(now.hour()) | afternoon, bcd(now.minute()), bcd(now.second()), 0];
    mem.write32(DATE, u32::from_le_bytes(date));
    mem.write32(TIME, u32::from_le_bytes(time));
    Reply::Send(command << 8)
}

/// Each decimal digit takes 4 bits. GBATEK, "DS Real-Time Clock (RTC)", "Date
/// Registers" and "Time Registers".
fn bcd(value : u32) -> u8 {
    ((value / 10) << 4 | (value % 10)) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    /// 23:59:08 on Thursday 31 December 2026, digit by digit.
    #[test]
    fn date_and_time_are_decimal_digits() {
        let mut mem = Memory::default();
        let now = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap().and_hms_opt(23, 59, 8).unwrap();
        assert_eq!(answer(&mut mem, 0x1000, now), Reply::Send(0x1000));
        assert_eq!((mem.read32(DATE), mem.read32(TIME)), (0x0331_1226, 0x0008_5963));
    }

    /// An unknown request is neither answered nor does it touch memory.
    #[test]
    fn other_requests_have_no_answer() {
        let mut mem = Memory::default();
        assert_eq!(answer(&mut mem, 0x2700, NaiveDateTime::default()), Reply::Unknown);
        assert_eq!(mem.read32(DATE), 0);
    }
}
