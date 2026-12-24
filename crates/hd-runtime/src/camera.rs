//! Keeps the camera of the 3D scenes still.

use crate::{Cpu, Memory};

/// The game is about to place the camera. R1 is 1 for every other picture: the
/// camera then stands about half a pixel further to the right and up, and the
/// game mixes each picture with the one before. On the DS that makes edges
/// smoother. The graphics card smooths them itself, in pictures so large that
/// both positions would be seen, as double edges. So it gets a camera that
/// does not move; the processor draws like the DS.
#[unsafe(no_mangle)]
unsafe extern "C" fn camera_placed(cpu : *mut Cpu, mem : *const Memory) {
    let (cpu, mem) = unsafe { (&mut *cpu, &*mem) };
    if mem.video.painter.is_some() {
        cpu.r[1] = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu;

    /// Only the graphics card gets a still camera. Nothing to compare on a PC
    /// without one.
    #[test]
    fn still_for_the_graphics_card() {
        let (mut cpu, mut mem) = (Cpu::default(), Memory::default());
        cpu.r[1] = 1;
        unsafe { camera_placed(&mut cpu, &mem) };
        assert_eq!(cpu.r[1], 1);
        // Borrowed from the other tests, which wait as long
        let mut painter = gpu::tests::painter();
        let has_card = painter.is_some();
        std::mem::swap(&mut mem.video.painter, &mut *painter);
        unsafe { camera_placed(&mut cpu, &mem) };
        std::mem::swap(&mut mem.video.painter, &mut *painter);
        assert_eq!(cpu.r[1], if has_card { 0 } else { 1 });
    }
}
