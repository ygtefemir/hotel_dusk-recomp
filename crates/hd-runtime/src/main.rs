//! Runs the game in a window, or without one for a number of frames.

// Players do not want a console window next to the game
#![cfg_attr(feature = "package", windows_subsystem = "windows")]

mod controls;
mod menu;
mod pad;
mod patch;
mod player;
mod prepare;
mod screen;
mod speaker;
mod wav;
mod window;

use hd_runtime::dialogue::Log;
use hd_runtime::gpu::Painter;
use hd_runtime::puzzle::SkipButton;
use hd_runtime::video::Output;
use hd_runtime::{Card, Cpu, Memory, Save, SoundOutput, call, language, library, report, say, settings};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

/// Size of the ROM header in RAM. GBATEK, "DS Cartridge Header".
const HEADER_SIZE : usize = 0x170;

const USAGE : &str = "kullanım / usage: hd-runtime <rom.nds> [kare sayısı [son karenin resmi.bmp]] [ses.wav]
          hd-runtime --prepare <rom.nds>
kare sayısı verilirse pencere açılmaz";

fn main() -> ExitCode {
    language::detect();
    if PACKAGE && let Ok(file) = settings_file(Path::new("")) {
        language::set(controls::Settings::open(&file).english);
    }
    let args = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            show(&message);
            ExitCode::FAILURE
        }
    }
}

fn run(mut args : Vec<String>) -> Result<(), String> {
    if let [command, rom] = &args[..] && command == "--prepare" {
        return prepare_only(Path::new(rom));
    }
    // A sound file can be the last argument with and without a window
    let sound = args.pop_if(|last| last.ends_with(".wav"));
    let frames = args.get(1).map(|text| text.parse::<u32>()).transpose().map_err(|_| USAGE)?;
    let path = match args.first() {
        Some(path) => PathBuf::from(path),
        None if PACKAGE => match player::choose_rom()? {
            Some(path) => path,
            None => return Ok(()),
        },
        None => return Err(USAGE.into()),
    };
    let sound = sound.map(|file| wav::save_sound(&file).map_err(|e| say!("{file} yazılamadı: {e}", "{file} could not be written: {e}"))).transpose()?;
    match frames {
        None => {
            // A PC without speakers can still show the game
            let control = Arc::<speaker::Control>::default();
            let speaker = speaker::open(control.clone()).inspect_err(|e| eprintln!("{}", say!("ses açılamadı, oyun sessiz: {e}", "no sound: {e}"))).ok();
            let (speaker, _stream) = speaker.unzip();
            let sound = both(speaker, sound);
            let settings = settings_file(&path)?;
            let (skip, log) = (Arc::<SkipButton>::default(), Log::default());
            let shared = (skip.clone(), log.clone());
            window::run(settings, control, skip, log, move |output, painter| start(&path, None, Some(output), Some(painter), sound, shared))
        }
        // The run stops when the last frame begins to be shown
        Some(frames) => {
            let picture = args.get(2).cloned().map(|file| window::save_picture(file, frames.saturating_sub(1)));
            // Without a window the processor draws, so that every PC gives
            // the same picture
            start(&path, Some(frames), picture, None, sound, Default::default())
        }
    }
}

/// The program for players, see the feature in Cargo.toml.
const PACKAGE : bool = cfg!(feature = "package");

/// The settings: for players one file with a name that RecompLauncher knows,
/// otherwise one next to each ROM.
fn settings_file(rom : &Path) -> Result<PathBuf, String> {
    if PACKAGE { Ok(player::folder()?.join("settings.ini")) } else { Ok(rom.with_extension("cfg")) }
}

/// The saved games that belong to a ROM: next to it, or for players in the
/// folder of the program.
fn save_file(rom : &Path) -> Result<PathBuf, String> {
    let file = rom.with_extension("sav");
    if !PACKAGE {
        return Ok(file);
    }
    Ok(player::folder()?.join(file.file_name().unwrap_or_default()))
}

/// The folder of the patches: next to the ROM, or for players in the folder of
/// the program, where it is made so that they find it.
fn patch_folder(rom : &Path) -> Result<PathBuf, String> {
    if !PACKAGE {
        return Ok(rom.with_file_name("patches"));
    }
    let folder = player::folder()?.join("patches");
    // Without it the game still runs
    let _ = std::fs::create_dir_all(&folder);
    Ok(folder)
}

/// The ROM with the patches of the player.
fn patched_rom(path : &Path) -> Result<Vec<u8>, String> {
    patch::apply_all(prepare::read_rom(path)?, &patch_folder(path)?)
}

/// Shows a message to players, who have no console window.
fn show(message : &str) {
    if PACKAGE {
        player::show(message);
    }
}

/// Gets the game ready without starting it, for programs that install games.
/// The lines are those that RecompLauncher reads, see docs/DEVELOPERS.md there.
fn prepare_only(path : &Path) -> Result<(), String> {
    let code = patched_rom(path).and_then(|rom| prepare::code(&rom));
    let code = code.inspect_err(|reason| println!("wrong-input game {reason}"))?;
    prepare::library(code, &player::folder()?, |part, text| println!("progress {part} {text}"))?;
    Ok(())
}

/// Gives the sound to the speakers and to the file, if they are there.
fn both(speaker : Option<SoundOutput>, file : Option<SoundOutput>) -> Option<SoundOutput> {
    match (speaker, file) {
        (Some(mut speaker), Some(mut file)) => Some(Box::new(move |samples| {
            speaker(samples);
            file(samples);
        })),
        (speaker, file) => speaker.or(file),
    }
}

/// Runs the game. Its code is part of the program, or it is made now.
fn start(
    path : &Path,
    frames : Option<u32>,
    output : Option<Output>,
    painter : Option<Painter>,
    sound : Option<SoundOutput>,
    shared : (Arc<SkipButton>, Log),
) -> Result<(), String> {
    let rom = patched_rom(path)?;
    if cfg!(not(has_generated)) {
        library::load(&prepare::library(prepare::code(&rom)?, &player::folder()?, |_, text| eprintln!("{text}"))?)?;
    }
    let save = save_file(path)?;
    let copies = save.with_file_name("backups");
    boot(rom, Save::open(save)?.with_copies(copies), frames, output, painter, sound, shared)
}

/// Fills memory the way the console does before it starts a game, then runs
/// the game. GBATEK, "BIOS RAM Usage".
fn boot(
    rom : Vec<u8>,
    save : Save,
    frames : Option<u32>,
    output : Option<Output>,
    painter : Option<Painter>,
    sound : Option<SoundOutput>,
    (skip, log) : (Arc<SkipButton>, Log),
) -> Result<(), String> {
    let header = hd_rom::init(&rom).ok_or("dosya header için çok kısa")?;
    // Possibly compressed; the game unpacks itself
    let arm9 = hd_rom::arm9(&rom, &header).ok_or("ARM9 ROM'un dışına taşıyor")?;

    let mut mem = Memory::default();
    mem.load(header.ram_address, arm9);
    mem.load(0x027F_FE00, rom.get(..HEADER_SIZE).ok_or("dosya header için çok kısa")?);
    mem.write16(0x027F_FC40, 1); // started from a cartridge
    settings::write(&mut mem);
    mem.io.card = Card::new(rom);
    mem.arm7.save = save;
    // The game compares this with what the card answers later
    for addr in [0x027F_F800, 0x027F_FC00] {
        mem.write32(addr, mem.io.card.chip_id());
    }
    mem.io.verbose = true;
    mem.io.frame_limit = frames;
    mem.video.output = output;
    mem.video.painter = painter;
    mem.puzzle.button = skip;
    mem.dialogue = log;
    if let Some(sound) = sound {
        mem.arm7.set_sound_output(sound);
    }

    let mut cpu = Cpu::default();
    report::install(show);
    call(header.entry_address, &mut cpu, &mut mem);
    Ok(())
}
