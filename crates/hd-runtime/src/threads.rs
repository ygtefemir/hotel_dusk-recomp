//! Threads of the game.
//!
//! The game decides which of its threads runs; to switch, it stores all
//! registers and loads those of another thread. Here a thread also has C
//! functions that have not returned yet, so each one runs on a thread of the
//! PC. Only one of them runs at any time, the others wait for their turn.
//!
//! The game keeps the address at which a stored thread continues. Translated
//! code has no such address in the middle of a C function, so an invented one
//! is stored, which says what PC thread to wake.

use crate::dispatch::{call_indirect, call_raw};
use crate::{Cpu, Memory};
use std::sync::{Arc, Condvar, Mutex};

/// Invented addresses start here, 4 bytes per PC thread. Nothing is mapped
/// there on the DS.
const PARKED : u32 = 0xFFFE_0000;
const PARKED_END : u32 = 0xFFFF_0000;

/// The threads of the game have small stacks; C functions need more.
const STACK_SIZE : usize = 4 << 20;

// Functions of the game that store and load the state of the divider
const SAVE_DIVIDER : u32 = 0x020C_A6C0;
const LOAD_DIVIDER : u32 = 0x020C_A700;

// A stored thread, as the game lays it out (0x020c4274): CPSR, R0-R14, PC + 4,
// R13 of supervisor mode and the state of the divider
const REGISTERS : u32 = 0x04;
const PC_PLUS_4 : u32 = 0x40;
const SUPERVISOR_SP : u32 = 0x44;
const DIVIDER : u32 = 0x48;

const SUPERVISOR_MODE : u32 = 0xD3; // with interrupts disabled

pub struct Threads(Mutex<State>);

struct State {
    running : usize,
    hosts : Vec<Host>,
}

/// A thread of the PC.
#[derive(Default)]
struct Host {
    turn : Arc<Condvar>,
    /// The game has stored where to continue. A host that waits without this
    /// belongs to a thread that ended and can take a new one.
    stored : bool,
}

/// An interrupted place in the game.
#[derive(Clone, Copy)]
pub struct Interrupted {
    pub address : u32,
    stored_before : bool,
}

impl Default for Threads {
    fn default() -> Threads {
        Threads(Mutex::new(State { running : 0, hosts : vec![Host::default()] }))
    }
}

impl State {
    fn me(&mut self) -> &mut Host {
        &mut self.hosts[self.running]
    }

    fn address(&self) -> u32 {
        PARKED + self.running as u32 * 4
    }
}

impl Threads {
    /// The running thread is about to be stored; returns where it continues.
    fn store(&self) -> u32 {
        let mut state = self.0.lock().unwrap();
        state.me().stored = true;
        state.address()
    }

    /// An interrupt handler starts, which may store the thread.
    pub fn interrupt(&self) -> Interrupted {
        let mut state = self.0.lock().unwrap();
        let stored_before = std::mem::replace(&mut state.me().stored, true);
        Interrupted { address : state.address(), stored_before }
    }

    /// The handler came back to the same thread.
    pub fn interrupt_done(&self, here : Interrupted) {
        self.0.lock().unwrap().me().stored = here.stored_before;
    }
}

/// Continues at `addr` with the registers in `cpu`. Returns when the game
/// comes back to the thread that called this.
///
/// # Safety
/// As for `call_raw`.
pub unsafe fn jump(cpu : *mut Cpu, mem : *mut Memory, addr : u32) {
    let threads = Arc::clone(unsafe { &(*mem).threads });
    let mut state = threads.0.lock().unwrap();
    let me = state.running;
    let will_return = state.hosts[me].stored;

    let next = if (PARKED..PARKED_END).contains(&addr) {
        let host = (addr - PARKED) as usize / 4;
        assert!(state.hosts[host].stored, "thread {host} saklanmadan devam ettirildi");
        host
    } else {
        // SAFETY: the other hosts wait, so nobody else uses `cpu`
        unsafe { (*cpu).r[15] = addr };
        if !will_return {
            drop(state);
            unsafe { run(cpu, mem) }
        }
        let free = (0..state.hosts.len()).find(|&host| host != me && !state.hosts[host].stored);
        free.unwrap_or_else(|| {
            state.hosts.push(Host::default());
            let pointers = Pointers(cpu, mem);
            // It has its turn from the start, but waits for the lock
            std::thread::Builder::new()
                .stack_size(STACK_SIZE)
                .spawn(move || pointers.start())
                .expect("yeni thread açılamadı");
            state.hosts.len() - 1
        })
    };

    state.running = next;
    state.hosts[next].turn.notify_one();
    let turn = Arc::clone(&state.hosts[me].turn);
    let mut state = turn.wait_while(state, |state| state.running != me).unwrap();
    state.me().stored = false;
    drop(state);
    if !will_return {
        unsafe { run(cpu, mem) }
    }
}

/// Runs a thread of the game from the address in R15. When its function
/// returns, the thread goes on at the address it returned to.
unsafe fn run(cpu : *mut Cpu, mem : *mut Memory) -> ! {
    loop {
        unsafe { call_indirect(cpu, mem, (*cpu).r[15]) };
    }
}

struct Pointers(*mut Cpu, *mut Memory);

// SAFETY: only the host whose turn it is uses the pointers, and the lock that
// passes the turn on makes its changes visible to the next one. What they
// point to outlives all hosts, because `call` only returns on the first one.
unsafe impl Send for Pointers {}

impl Pointers {
    fn start(self) -> ! {
        // SAFETY: see above
        let threads = Arc::clone(unsafe { &(*self.1).threads });
        drop(threads.0.lock().unwrap()); // until the creator waits
        unsafe { run(self.0, self.1) }
    }
}

// Entry points for the generated C code. SAFETY for both: the pointers are
// those `call` passed in, and no reference to them lives across a call.

/// Stores the running thread in the structure at R0 and returns 0 in R0. The
/// original returns a second time, with 1, when the thread is loaded again.
/// Its only caller (0x020c4010) then does the same as after `load_context`,
/// so here that one returns instead.
#[unsafe(no_mangle)]
unsafe extern "C" fn save_context(cpu : *mut Cpu, mem : *mut Memory) {
    let (thread, lr) = unsafe { push_r0_lr(&mut *cpu, &mut *mem) };
    unsafe {
        (*cpu).r[0] = thread + DIVIDER;
        call_raw(SAVE_DIVIDER, cpu, mem);
    }
    let (cpu, mem) = unsafe { (&mut *cpu, &mut *mem) };
    cpu.r[13] += 8;
    cpu.r[14] = lr;

    let cpsr = cpu.cpsr();
    mem.write32(thread, cpsr);
    cpu.set_cpsr(SUPERVISOR_MODE);
    let supervisor_sp = cpu.r[13];
    cpu.set_cpsr(cpsr);
    mem.write32(thread + SUPERVISOR_SP, supervisor_sp);
    [cpu.r[0], cpu.r[1], cpu.r[2]] = [1, thread + REGISTERS, cpsr];
    for n in 0..15 {
        mem.write32(thread + REGISTERS + n * 4, cpu.r[n as usize]);
    }
    let address = mem.threads.store();
    mem.write32(thread + PC_PLUS_4, address + 4);
    cpu.r[0] = 0;
    cpu.r[15] = lr;
}

/// Continues with the thread in the structure at R0.
#[unsafe(no_mangle)]
unsafe extern "C" fn load_context(cpu : *mut Cpu, mem : *mut Memory) {
    let (thread, lr) = unsafe { push_r0_lr(&mut *cpu, &mut *mem) };
    unsafe {
        (*cpu).r[0] = thread + DIVIDER;
        call_raw(LOAD_DIVIDER, cpu, mem);
    }
    let next = {
        let (cpu, mem) = unsafe { (&mut *cpu, &mut *mem) };
        cpu.set_cpsr(SUPERVISOR_MODE);
        cpu.r[13] = mem.read32(thread + SUPERVISOR_SP);
        cpu.set_cpsr(mem.read32(thread));
        for n in 0..15 {
            cpu.r[n as usize] = mem.read32(thread + REGISTERS + n * 4);
        }
        mem.read32(thread + PC_PLUS_4) - 4
    };
    unsafe {
        jump(cpu, mem, next);
        (*cpu).r[15] = lr;
    }
}

fn push_r0_lr(cpu : &mut Cpu, mem : &mut Memory) -> (u32, u32) {
    cpu.r[13] -= 8;
    mem.write32(cpu.r[13], cpu.r[0]);
    mem.write32(cpu.r[13] + 4, cpu.r[14]);
    (cpu.r[0], cpu.r[14])
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::call;
    use crate::dispatch::GeneratedFn;
    use crate::system::tick;

    /// Stand-ins for functions of the game, found by address during tests.
    pub const GAME : &[(u32, GeneratedFn)] = &[
        (SAVE_DIVIDER, nothing),
        (LOAD_DIVIDER, nothing),
        (FIRST, first),
        (SECOND, second),
        (THIRD, third),
        (END, end),
        (HANDLER, handler),
        (INTERRUPTED, interrupted),
    ];
    const FIRST : u32 = 0xF000_0000;
    const SECOND : u32 = 0xF000_0010;
    const THIRD : u32 = 0xF000_0020;
    const END : u32 = 0xF000_0030;
    const HANDLER : u32 = 0xF000_0040;
    const INTERRUPTED : u32 = 0xF000_0050;

    const LOG : u32 = 0x0200_0000;
    const A : u32 = 0x0200_1000;
    const B : u32 = 0x0200_2000;
    const C : u32 = 0x0200_3000;

    unsafe extern "C" fn nothing(cpu : *mut Cpu, _ : *mut Memory) {
        unsafe { (*cpu).r[15] = (*cpu).r[14] };
    }

    /// Appends a number; the first word at `LOG` is the count.
    fn log(mem : &mut Memory, value : u32) {
        let count = mem.read32(LOG) + 1;
        mem.write32(LOG, count);
        mem.write32(LOG + count * 4, value);
    }

    fn logged(mem : &mut Memory) -> Vec<u32> {
        (1..=mem.read32(LOG)).map(|n| mem.read32(LOG + n * 4)).collect()
    }

    /// A thread that was never loaded before.
    fn create(mem : &mut Memory, thread : u32, function : u32) {
        mem.write32(thread, 0x1F);
        mem.write32(thread + REGISTERS + 13 * 4, thread + 0x800);
        mem.write32(thread + REGISTERS + 14 * 4, END);
        mem.write32(thread + PC_PLUS_4, function + 4);
    }

    /// What the scheduler of the game does. Without `from` the thread ends.
    unsafe fn switch(cpu : *mut Cpu, mem : *mut Memory, from : Option<u32>, to : u32) {
        unsafe {
            if let Some(from) = from {
                (*cpu).r[0] = from;
                (*cpu).r[14] = 0x1234;
                save_context(cpu, mem);
                assert_eq!(((*cpu).r[0], (*cpu).r[15]), (0, 0x1234));
            }
            (*cpu).r[0] = to;
            (*cpu).r[14] = 0x5678;
            load_context(cpu, mem);
            assert_eq!((*cpu).r[15], 0x5678);
        }
    }

    unsafe extern "C" fn first(cpu : *mut Cpu, mem : *mut Memory) {
        unsafe {
            let back = (*cpu).r[14];
            (*cpu).r[4] = 44;
            let sp = (*cpu).r[13];
            log(&mut *mem, 1);
            switch(cpu, mem, Some(A), B);
            log(&mut *mem, 3);
            assert_eq!(((*cpu).r[4], (*cpu).r[13]), (44, sp));
            switch(cpu, mem, Some(A), B);
            log(&mut *mem, 6);
            switch(cpu, mem, Some(A), C);
            log(&mut *mem, 8);
            (*cpu).r[15] = back;
        }
    }

    unsafe extern "C" fn second(cpu : *mut Cpu, mem : *mut Memory) {
        unsafe {
            let back = (*cpu).r[14];
            (*cpu).r[4] = 55;
            log(&mut *mem, 2);
            switch(cpu, mem, Some(B), A);
            log(&mut *mem, 4);
            assert_eq!((*cpu).r[4], 55);
            (*cpu).r[15] = back;
        }
    }

    unsafe extern "C" fn third(cpu : *mut Cpu, mem : *mut Memory) {
        unsafe {
            log(&mut *mem, 7);
            switch(cpu, mem, None, A);
        }
    }

    /// Threads return to this function.
    unsafe extern "C" fn end(cpu : *mut Cpu, mem : *mut Memory) {
        unsafe {
            log(&mut *mem, 5);
            switch(cpu, mem, None, A);
        }
    }

    /// Two threads take turns and keep their registers; when one has ended,
    /// the next one reuses its PC thread.
    #[test]
    fn threads_take_turns() {
        let (mut cpu, mut mem) = (Cpu::default(), Memory::default());
        cpu.r[13] = A + 0x800;
        create(&mut mem, B, SECOND);
        create(&mut mem, C, THIRD);
        call(FIRST, &mut cpu, &mut mem);
        assert_eq!(logged(&mut mem), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(mem.threads.0.lock().unwrap().hosts.len(), 2);
    }

    unsafe extern "C" fn handler(cpu : *mut Cpu, mem : *mut Memory) {
        unsafe {
            log(&mut *mem, (*cpu).cpsr() & 0xFF);
            (*mem).write32(0x0400_0214, 1);
            [(*cpu).r[0], (*cpu).r[1], (*cpu).r[2], (*cpu).r[3]] = [99; 4];
            (*cpu).r[15] = (*cpu).r[14];
        }
    }

    unsafe extern "C" fn interrupted(cpu : *mut Cpu, mem : *mut Memory) {
        unsafe {
            let before = (*cpu).clone();
            while (*mem).read16(0x0400_0006) != 193 {
                (*cpu).budget = -1;
                tick(cpu, mem);
            }
            (*cpu).budget = before.budget;
            (*cpu).r[15] = before.r[15]; // only meaningful after a return
            assert_eq!((&(*cpu).r, (*cpu).cpsr()), (&before.r, before.cpsr()));
            (*cpu).r[15] = (*cpu).r[14];
        }
    }

    /// VBlank calls the handler once, in interrupt mode, and the interrupted
    /// code finds its registers unchanged; nothing happens while the CPU has
    /// interrupts disabled.
    #[test]
    fn interrupt_handler_runs_at_vblank() {
        for (cpsr, expected) in [(0x8000_001F, vec![0x92]), (0x8000_009F, vec![])] {
            let (mut cpu, mut mem) = (Cpu::default(), Memory::default());
            cpu.set_cpsr(0x92);
            cpu.r[13] = A;
            cpu.set_cpsr(cpsr);
            cpu.r[..13].copy_from_slice(&[7; 13]);
            mem.dtcm_base = Some(0x027E_0000);
            mem.write32(0x027E_3FFC, HANDLER);
            mem.write16(0x0400_0004, 8);
            mem.write32(0x0400_0210, 1);
            mem.write16(0x0400_0208, 1);
            call(INTERRUPTED, &mut cpu, &mut mem);
            assert_eq!(logged(&mut mem), expected);
        }
    }
}
