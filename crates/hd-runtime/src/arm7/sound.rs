//! Takes the sound commands of the game and reports them as done. Nothing is
//! played yet.

use crate::Memory;

pub const CHANNEL : u32 = 7;

/// The game has room for this many commands (0x020c6d6c).
const MAX_COMMANDS : usize = 256;

/// Tells where the shared area is, sent first by the function at 0x020c6d40.
const SET_SHARED_AREA : u32 = 0x1D;

#[derive(Default)]
pub struct Sound {
    /// Starts with the number of command lists done so far. The game waits for
    /// it to change before it uses the commands of a list again (0x020c6c0c).
    shared : Option<u32>,
}

/// Runs the list of commands at `first` and returns their numbers. A message
/// of 0 only asks the ARM7 to hurry, which it always does here.
///
/// A command is the address of the next one, its number and four arguments.
pub fn run_commands(mem : &mut Memory, first : u32) -> Vec<u32> {
    let mut commands = Vec::new();
    let mut at = first;
    while at != 0 {
        assert!(commands.len() < MAX_COMMANDS, "{first:#010x}: ses komutlarının sonu gelmiyor");
        let command = mem.read32(at + 4);
        if command == SET_SHARED_AREA {
            mem.arm7.sound.shared = Some(mem.read32(at + 8));
        }
        commands.push(command);
        at = mem.read32(at);
    }
    if let (Some(shared), false) = (mem.arm7.sound.shared, commands.is_empty()) {
        let done = mem.read32(shared);
        mem.write32(shared, done.wrapping_add(1));
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST : u32 = 0x0200_1000;
    const SHARED : u32 = 0x0200_2000;

    fn command(mem : &mut Memory, at : u32, next : u32, number : u32, argument : u32) {
        mem.write32(at, next);
        mem.write32(at + 4, number);
        mem.write32(at + 8, argument);
    }

    /// The count of finished lists goes up once per list, not per command, and
    /// not for the message 0.
    #[test]
    fn every_list_is_counted_once() {
        let mut mem = Memory::default();
        command(&mut mem, LIST, LIST + 0x18, SET_SHARED_AREA, SHARED);
        command(&mut mem, LIST + 0x18, 0, 6, 0);
        assert_eq!(run_commands(&mut mem, LIST), [SET_SHARED_AREA, 6]);
        assert_eq!(mem.read32(SHARED), 1);
        assert_eq!(run_commands(&mut mem, LIST + 0x18), [6]);
        assert_eq!(mem.read32(SHARED), 2);
        assert!(run_commands(&mut mem, 0).is_empty());
        assert_eq!(mem.read32(SHARED), 2);
    }

    /// A list that leads back to itself must not hang the program.
    #[test]
    #[should_panic(expected = "sonu gelmiyor")]
    fn endless_list_is_an_error() {
        let mut mem = Memory::default();
        command(&mut mem, LIST, LIST, 6, 0);
        run_commands(&mut mem, LIST);
    }
}
