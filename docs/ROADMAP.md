# Roadmap

Each step is defined by a concrete result, not by a date.

**Status (2026-12-24):** the goal of M8 is reached, and the whole story can be played to the end. Still open from M0: the patch tool does not use the shared crate yet.

- **M0 — Groundwork:** Set up the workspace. Move the format code to a shared crate, which the patch tool uses too.
- **M1 — ROM reader:** Read the header, the ARM9/ARM7 binaries, the overlay tables and the FNT/FAT. List the overlays. Check whether the ARM9 binary is compressed. Result: it is, and so are overlays, with the format GBATEK calls *LZrev* (also known as BLZ).
- **M2 — Exploring with Ghidra:** Load the ARM9 and the overlays at the right addresses. Find the entry point, the main loop, the IRQ/VBlank handler and the text decompressor. Translate a single leaf function by hand.
- **M3 — Instruction decoder:** Decode the ARM and Thumb instructions. Test the decoder against the output of Ghidra or objdump.
- **M4 — First vertical slice:** Translate the decompressor automatically and run it with the CPU context and the memory model. Compare its output with that of the Rust decoder.
- **M5 — Control flow:** BL/BLX targets, switching between ARM and Thumb (interworking), literal pools, conditional execution, jump tables, indirect calls and vtable dispatch. Overlays that load at the same address are compiled separately.
- **M6 — Runtime:** Memory map, IO registers, interrupts, BIOS SWI HLE, CP15/TCM, the ARM7 side.
- **M7 — Output:** The 2D picture of the two screens, and 3D if needed. Touch and button input. Then sound (SDAT) and saving.
- **M8 — Title screen:** The game reaches the title screen on the PC with its own code.

## Sources
- **GBATEK** (problemkaputt.de/gbatek.htm): *DS Memory Maps*, *DS Cartridge Header*, *DS Inter Process Communication (IPC)*, *DS Video*, *DS 3D Video*, *BIOS Functions*, *ARM CPU Reference*
- **ARM Architecture Reference Manual** (ARM DDI 0100I): ARMv5TE, ARM and Thumb instruction encodings, condition codes, interworking
- **ARM946E-S Technical Reference Manual:** CP15, TCM, cache
- **melonDS source code:** to see how the real hardware behaves
- **N64Recomp:** architecture of a static recompiler
- **ds-decomp (dsd):** tools for the structure of overlays and ROMs
