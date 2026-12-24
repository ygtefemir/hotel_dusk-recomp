# CLAUDE.md

This file describes how I work with Claude in this repo and the rules Claude has to follow.

## How we work
I work on this project together with AI, but I stay in control: I make the design decisions, approve the steps, and make the commits. My goal is to move fast and still know what the code does.

**Who wrote the code:** most of it was written by Claude, including most of the learning zone below. I began the ROM header reader by hand. After that I asked Claude to write the code from designs I had approved, because I wanted to move faster. The rules below are the default for new work, and I can make the same choice again for any task.

A task goes through this loop:
1. **Design:** I decide the algorithm, the data structures and the module boundaries. Claude does not make architectural decisions on its own. If it sees a problem in the design, it says so but does not change it.
2. **Summary:** Before any code is written, Claude sums up my design in 3–5 points in its own words. Misunderstandings are caught here. If the task is unclear, Claude asks instead of guessing.
3. **Writing:** The two zones below decide who writes the code. In the template zone Claude writes in small steps. In the learning zone I write, unless I ask Claude to.
4. **Review:** Every step comes to me as a diff, and nothing continues without my approval. Claude reviews the code I wrote line by line and points out problems, but does not fix them.
5. **Commit:** I write the commits and their messages. Claude does not commit or push.

**Debugging:** When a bug shows up, Claude does not suggest a fix right away. It asks me first: what did I expect, what happened, what is my hypothesis? It tells me which tool I can use to test the hypothesis, and I run it myself. It does not explain the root cause unless I ask, and gives hints that bring me closer step by step.

**Tests:** I write the tests and invariants for the code in the learning zone. Claude points out missing edge cases by asking me questions. In the template zone Claude may write tests too, but states what each test verifies.

## Project
A game-specific static recompiler and runtime for *Hotel Dusk: Room 215* (Nintendo DS). The ARM9 code is translated to host code, and the runtime emulates the DS hardware. It is not a general DS recompilation tool, it only targets this game. The language is Rust.

Existing DS recomp and decomp projects (ndsrecomp, ds-decomp, N64Recomp etc.) are used only as references. No code is copied.

## ROM and copyright rules (strict)
- The ROM, files extracted from it (arm9.bin, overlays, graphics, sound, text) and recompiled code **never go into the repo.** Users provide their own ROM, and the code is generated on their machine.
- The only exception are a few screenshots for the README, in `docs/images/`: small, and made by running the program.
- Tests that need game data do not put fixtures into the repo. They read the data from the local ROM, and are skipped if there is no ROM.
- When changing what is listed in `.gitignore` or adding a new output directory, check that this rule still holds.

## Settled decisions
- This is a real recompilation, not a reimplementation.
- The recompiler and the runtime are written in Rust.
- The recompiler generates C. The Rust runtime calls it through FFI.
- The ARM7 side is HLE: the runtime answers its messages, no ARM7 code is translated.
- The 2D engines are drawn in software, line by line. The graphics card draws the 3D scenes and shows the result in the window. The software 3D renderer stays as the reference to compare with, and draws the scenes that the graphics card cannot.
- The two screens are side by side, like the pages of a book. The left mouse button is the pen, the right one a second finger.
- Releases contain no translated code. The program translates the player's ROM on their own PC and compiles it with TinyCC, which is in the package.
- The game's own data formats live in a separate crate, `hd-format`, so that the Turkish patch tool can share it. So far it holds the LZ decompressor, and the patch tool does not use it yet.

New design questions are not Claude's to decide: ask.

## Known format details
- The game's LZ format: the header starts with `12 3d da`, and byte 3 (counting from 0) is the flag byte. The flag value is the top byte of the header read as a little-endian u32 (`magic >> 24`).
- The text archive is `textdata_eng.tbl/.wpf`. The dialogue contains `{n}` control codes and `\xNN` escapes. The range `\x80–\x9F` is a control sequence.

## Writing code: two zones
I decide where the zones begin and end. If it is unclear which zone a file belongs to, ask.

**Template zone: you may write the code**
- Workspace and crate skeletons, build/config files
- CLI argument parsing
- Window setup (without the drawing logic)
- Log format and error types
- Test fixtures and comparison tools (such as a hex diff)
- Parsing of the ROM, header, overlays and FNT/FAT, including tests (I approve the design)

One step is a single function or unit, usually no more than 40 lines. Stop after every step and wait for approval. Add 1–3 sentences to every change: what you did, why, and which alternative you did not choose.

**Learning zone: I write the code and you guide me, unless I ask you to write it**
- ARM/Thumb instruction decoder and semantics
- Lifter, code generation, function discovery, indirect call dispatch
- Runtime: memory map, IO, interrupts, BIOS HLE, ARM7
- Graphics and sound logic
- `unsafe`, FFI, concurrency
- All debugging

Do not give solution code in this zone. Explain the concept and ask guiding questions. Review the code I wrote with line numbers, but do not fix it. Give full code only if I explicitly ask for it.

## Hardware details
Do not write hardware details (register addresses, header offsets, instruction encodings, memory map) from memory. Point to the exact place in the source. The list of sources is in `docs/ROADMAP.md`.

## Reference tests
- The recompiled version of the game's LZ decompressor must produce exactly the same bytes as the Rust decoder in the shared crate.
- The output of the instruction decoder must match the output of Ghidra or `arm-none-eabi-objdump`.
- Behaviour comparison: run the same input in an emulator and in the recompiled code, and compare the register and memory state.

## Roadmap
@docs/ROADMAP.md
