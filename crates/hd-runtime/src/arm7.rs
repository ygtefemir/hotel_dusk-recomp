//! Stands in for the ARM7: its program is not run, only its side of the
//! conversation with the ARM9 is played here.

mod clock;
mod microphone;
mod power;
pub mod save;
mod sound;
mod touch;

use crate::Memory;
use crate::video::HEIGHT;
use std::collections::{BTreeSet, VecDeque};
pub use sound::{SAMPLE_RATE, SoundOutput};
pub use touch::show_buttons;

/// The game waits here until the ARM7 has set the bit of a channel, seen in
/// the function at 0x020c77f4.
const LISTENING : u32 = 0x027F_FF8C;

/// Pictures so far. The ARM7 counts them (0x02383d0c), and the game waits for
/// it where it takes no interrupts itself.
const PICTURES : u32 = 0x027F_FC3C;
const VCOUNT : u32 = 0x0400_0006;

/// Where the start-up count begins. The game (0x020c7888) needs at least five
/// changes and then a 0; what the real ARM7 sends was not checked.
const FIRST_COUNT : u16 = 8;

/// Mark the first and the last message of a request or an answer.
const FIRST : u32 = 1 << 25;
const LAST : u32 = 1 << 24;

#[derive(Default)]
pub struct Arm7 {
    /// The number shown to the ARM9 during start-up, then 0. None before that.
    count : Option<u16>,
    /// Answers that did not fit into the queue yet.
    answers : VecDeque<u32>,
    /// Taken out while it works.
    sound : Option<Box<sound::Sound>>,
    pub save : save::Save,
    pub power : power::Power,
    microphone : microphone::Microphone,
    /// What was already reported.
    seen : BTreeSet<String>,
}

impl Arm7 {
    /// Where the sound goes; without this nobody hears it.
    pub fn set_sound_output(&mut self, output : SoundOutput) {
        self.sound.get_or_insert_default().output = Some(output);
    }
}

/// Lets the ARM7 react to what happened in the last screen line.
pub fn run(mem : &mut Memory) {
    if mem.arm7.count != Some(0) {
        return start_up(mem);
    }
    let wakes = mem.arm7.power.wake(mem.video.input.lid_closed);
    mem.arm7.answers.extend(wakes.map(|data| data << 6 | power::CHANNEL));
    if !mem.arm7.power.is_asleep() {
        if mem.read16(VCOUNT) as usize == HEIGHT {
            let count = mem.read32(PICTURES);
            mem.write32(PICTURES, count.wrapping_add(1));
        }
        with_sound(mem, |sound, mem| sound.next_line(mem));
        let full = microphone::next_line(mem);
        mem.arm7.answers.extend(full.map(|data| data << 6 | microphone::CHANNEL));
    }
    loop {
        // New requests have to wait until the game has room for the answers
        while let Some(&answer) = mem.arm7.answers.front() {
            if !mem.io.post_message(answer) {
                return;
            }
            mem.arm7.answers.pop_front();
        }
        let Some(message) = mem.io.take_message() else { return };
        handle(mem, message);
    }
}

/// Both CPUs show that they are running: the ARM7 counts down, one step each
/// time the ARM9 has repeated its number.
fn start_up(mem : &mut Memory) {
    let count = match mem.arm7.count {
        None => FIRST_COUNT,
        Some(count) if mem.io.sync_from_arm9() == count => count - 1,
        Some(_) => return,
    };
    mem.arm7.count = Some(count);
    mem.io.sync_to_arm9(count);
    if count == 0 {
        mem.write32(LISTENING, u32::MAX);
        touch::show_buttons(mem);
    }
}

/// What a service does with a message.
#[derive(Debug, PartialEq)]
enum Reply {
    /// Answers with this data.
    Send(u32),
    /// Needs no answer, or not yet.
    Nothing,
    /// The service does not know this request.
    Unknown,
}

/// Some requests are longer than a message. Each has 16 bits of them, and in
/// bits 16-19 where they belong.
#[derive(Default)]
struct Parts([u16; 16]);

impl Parts {
    /// The whole request, when its last message is there.
    fn receive(&mut self, data : u32) -> Option<[u16; 16]> {
        if data & FIRST != 0 {
            self.0 = [0; 16];
        }
        self.0[(data >> 16 & 0xF) as usize] = data as u16;
        (data & LAST != 0).then_some(self.0)
    }
}

/// The answer to a command, which says how it went.
fn result(command : u16, value : u32) -> Reply {
    Reply::Send(LAST | (command as u32) << 8 | value)
}

/// Bits 0-4 of a message are the channel and bits 6-31 data, as the game builds
/// it at 0x020c7740. Bit 5 is a flag: for the clock it marks an error, while
/// everything about the save chip has it set.
fn handle(mem : &mut Memory, message : u32) {
    let (channel, flag, data) = (message & 0x1F, message >> 5 & 1, message >> 6);
    let reply = match (channel, flag) {
        (sound::CHANNEL, 0) => {
            with_sound(mem, |sound, mem| sound.receive(mem, data));
            Reply::Nothing
        }
        (clock::CHANNEL, 0) => clock::answer(mem, data, chrono::Local::now().naive_local()),
        (touch::CHANNEL, 0) => touch::answer(mem, data),
        (power::CHANNEL, 0) => power::answer(mem, data),
        (microphone::CHANNEL, 0) => microphone::answer(mem, data),
        (save::CHANNEL, 1) => save::answer(mem, data),
        _ => Reply::Unknown,
    };
    match reply {
        Reply::Send(data) => mem.arm7.answers.push_back(data << 6 | flag << 5 | channel),
        Reply::Nothing => {}
        Reply::Unknown => report(mem, format!("kanal {channel:#04x} <- {data:#x} (5. bit {flag}), cevap yok")),
    }
}

/// The sound reads the memory it is a part of, so it is taken out meanwhile.
fn with_sound(mem : &mut Memory, act : impl FnOnce(&mut sound::Sound, &mut Memory)) {
    let mut sound = mem.arm7.sound.take().unwrap_or_default();
    act(&mut sound, mem);
    for missing in sound.missing() {
        report(mem, format!("{missing} henüz yok"));
    }
    mem.arm7.sound = Some(sound);
}

/// Prints something about the ARM7 when it happens for the first time.
fn report(mem : &mut Memory, text : String) {
    if mem.io.verbose && !mem.arm7.seen.contains(&text) {
        eprintln!("arm7  {text}  kare {}", mem.io.frame);
        mem.arm7.seen.insert(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IPCSYNC : u32 = 0x0400_0180;

    /// An ARM9 that repeats every number sees 8 to 0, and only then the ARM7
    /// is listening.
    #[test]
    fn start_up_counts_down() {
        let mut mem = Memory::default();
        let mut numbers = Vec::new();
        for _ in 0..12 {
            run(&mut mem);
            let number = mem.read16(IPCSYNC) & 0xF;
            numbers.push(number);
            assert_eq!(mem.read32(LISTENING) != 0, number == 0);
            mem.write16(IPCSYNC, number << 8);
        }
        assert_eq!(numbers, [8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 0, 0]);
    }

    /// Without an answer from the ARM9 the count does not move.
    #[test]
    fn start_up_waits_for_the_arm9() {
        let mut mem = Memory::default();
        (0..5).for_each(|_| run(&mut mem));
        assert_eq!(mem.read16(IPCSYNC) & 0xF, 8);
    }

    /// Sends `message` as the ARM9.
    fn send(mem : &mut Memory, message : u32) {
        mem.write32(0x0400_0188, message);
    }

    /// The clock is answered on its own channel. While the queue to the ARM9
    /// is full the answer waits, and no request or answer gets lost.
    #[test]
    fn answers_wait_for_room() {
        let mut mem = Memory::default();
        mem.arm7.count = Some(0);
        mem.write16(0x0400_0184, 0x8000);
        (0..15).for_each(|n| assert!(mem.io.post_message(n)));
        (0..3).for_each(|_| send(&mut mem, 0x1000 << 6 | clock::CHANNEL));
        run(&mut mem);
        assert_eq!(mem.arm7.answers.len(), 1);
        let mut received = Vec::new();
        for _ in 0..18 {
            received.push(mem.read32(0x0410_0000));
            run(&mut mem);
        }
        assert_eq!(received[..15], Vec::from_iter(0..15));
        assert_eq!(received[15..], [0x1000 << 6 | clock::CHANNEL; 3]);
    }
}
