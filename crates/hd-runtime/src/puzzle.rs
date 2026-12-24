//! Lets the player skip a puzzle.
//!
//! The game consists of processes: walking, talking, and one for each puzzle.
//! They lie on top of each other, only the uppermost one runs, and in every
//! picture it says whether it wants to be closed. A puzzle that is skipped
//! says so and leaves the result "solved" behind, as if the player had done
//! it. Everything after that is done by the game itself.

use crate::{Cpu, Memory};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Whether the process with this number is a puzzle that can be skipped. Between
/// them are the bell of the reception (24), the card on which the player writes a
/// name (25), the suitcase (35), a quiz (57), the jukebox (58) and tests of the
/// developers (from 92 on). Bowling (44) is a game, and no way to skip it was tried
/// in the story.
fn can_be_skipped(number : u32) -> bool {
    matches!(number, 26..=91) && !matches!(number, 35 | 44 | 57 | 58)
}

/// What a process answers: close me, close me and open another one, or close
/// all of them. 0 goes on and 1 opens another one on top.
const CLOSE : u32 = 2;
const CLOSING : std::ops::RangeInclusive<u32> = CLOSE..=4;

/// Puzzles and some other processes have a part that is the same in all of
/// them, near their start. There the game keeps where the result goes.
const COMMON_PART : u32 = 0x10;
const RESULT : u32 = 0x288;
const SOLVED : u16 = 0;

/// Shared with the window.
#[derive(Default)]
pub struct SkipButton {
    /// There is a puzzle that can be skipped.
    pub enabled : AtomicBool,
    pub pressed : AtomicBool,
}

#[derive(Default)]
pub struct Puzzle {
    pub button : Arc<SkipButton>,
    /// The number of the process that was made last.
    number : u32,
    /// The common part of the puzzle that is open.
    part : Option<u32>,
}

/// The game makes the process with the number in R0.
#[unsafe(no_mangle)]
unsafe extern "C" fn process_made(cpu : *const Cpu, mem : *mut Memory) {
    unsafe { (*mem).puzzle.number = (*cpu).r[0] };
}

/// The process that was made last begins. R0 is its common part.
#[unsafe(no_mangle)]
unsafe extern "C" fn puzzle_opened(cpu : *const Cpu, mem : *mut Memory) {
    let (cpu, mem) = unsafe { (&*cpu, &mut *mem) };
    mem.puzzle.part = can_be_skipped(mem.puzzle.number).then_some(cpu.r[0]);
}

/// The uppermost process was called for this picture. R0 is its answer, R4
/// points to the list of the processes, which begins with it.
#[unsafe(no_mangle)]
unsafe extern "C" fn process_ran(cpu : *mut Cpu, mem : *mut Memory) {
    let (cpu, mem) = unsafe { (&mut *cpu, &mut *mem) };
    let process = mem.read32(cpu.r[4]);
    // The notebook can lie on top of the puzzle
    let part = mem.puzzle.part.filter(|part| part.wrapping_sub(process) < COMMON_PART);
    let pressed = mem.puzzle.button.pressed.swap(false, Relaxed);
    if pressed && let Some(part) = part {
        let result = mem.read32(part + RESULT);
        mem.write16(result, SOLVED);
        cpu.r[0] = CLOSE;
    }
    let closes = CLOSING.contains(&cpu.r[0]);
    if part.is_some() && closes {
        mem.puzzle.part = None;
    }
    mem.puzzle.button.enabled.store(part.is_some() && !closes, Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST : u32 = 0x0200_0000;
    const PROCESS : u32 = 0x0200_1000;
    const PART : u32 = PROCESS + 0xC;
    const ANSWER : u32 = 0x0200_3000;

    /// The game with process number `number` on top. Its result is 1.
    fn game(number : u32) -> (Cpu, Memory) {
        let (mut cpu, mut mem) = (Cpu::default(), Memory::default());
        mem.write32(LIST, PROCESS);
        mem.write32(PART + RESULT, ANSWER);
        mem.write16(ANSWER, 1);
        (cpu.r[0], cpu.r[4]) = (number, LIST);
        unsafe { process_made(&cpu, &mut mem) };
        cpu.r[0] = PART;
        unsafe { puzzle_opened(&cpu, &mut mem) };
        (cpu, mem)
    }

    /// One picture in which the process answers `answer`: what the game gets
    /// to see, and whether the player could skip something afterwards.
    fn picture(cpu : &mut Cpu, mem : &mut Memory, answer : u32) -> (u32, bool) {
        cpu.r[0] = answer;
        unsafe { process_ran(cpu, mem) };
        (cpu.r[0], mem.puzzle.button.enabled.load(Relaxed))
    }

    /// A skipped puzzle closes as solved, and only once.
    #[test]
    fn skipped_is_solved() {
        let (mut cpu, mut mem) = game(41);
        assert_eq!(picture(&mut cpu, &mut mem, 0), (0, true));
        mem.puzzle.button.pressed.store(true, Relaxed);
        assert_eq!(picture(&mut cpu, &mut mem, 0), (CLOSE, false));
        assert_eq!(mem.read16(ANSWER), SOLVED);
        assert_eq!(picture(&mut cpu, &mut mem, 0), (0, false));
    }

    /// Without the button nothing changes, and a puzzle that closed itself is
    /// gone.
    #[test]
    fn solved_by_the_player() {
        let (mut cpu, mut mem) = game(41);
        assert_eq!(picture(&mut cpu, &mut mem, CLOSE), (CLOSE, false));
        assert_eq!(picture(&mut cpu, &mut mem, 0), (0, false));
        assert_eq!(mem.read16(ANSWER), 1);
    }

    /// The button does nothing while something else is on top, and does not
    /// remember that it was pressed.
    #[test]
    fn only_the_uppermost() {
        let (mut cpu, mut mem) = game(41);
        assert_eq!(picture(&mut cpu, &mut mem, 1), (1, true));
        mem.write32(LIST, 0x0200_8000);
        mem.puzzle.button.pressed.store(true, Relaxed);
        assert_eq!(picture(&mut cpu, &mut mem, CLOSE), (CLOSE, false));
        mem.write32(LIST, PROCESS);
        assert_eq!(picture(&mut cpu, &mut mem, 0), (0, true));
        assert_eq!(mem.read16(ANSWER), 1);
    }

    /// Other processes use the same common part, but are no puzzles.
    #[test]
    fn other_processes() {
        for number in [14, 25, 35, 92] {
            let (mut cpu, mut mem) = game(number);
            assert_eq!(picture(&mut cpu, &mut mem, 0), (0, false), "{number}");
        }
    }
}
