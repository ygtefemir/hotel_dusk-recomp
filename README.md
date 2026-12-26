# Hotel Dusk: Room 215 Recompiled

An unofficial PC version of the Nintendo DS game *Hotel Dusk: Room 215*. It is
a static recompilation: the ARM9 code of the game is translated to C and
compiled for the PC, and a runtime written in Rust does what the console did.

![Kyle Hyde and Dunning talk, one on each page of the book](docs/images/talk.jpg)

**There are no game files here.** You need the ROM of your own copy, and the
game is translated on your own PC. This project is not connected with Nintendo
or Cing.

## What it adds

- Sharper people and drawings, and 3D scenes in the size of the window
- **Fast forward**, up to three times the usual speed
- **Past dialogue**: read again what people said
- **Copies of your saved games**, made before the game saves over the old one
- **Patches**: put a translation into a folder, your ROM file stays as it is
- Keyboard, mouse and gamepad, with keys you can change, and full screen
- A button that skips a puzzle if you are stuck

## How to play

1. You need the **European version** of the game as an `.nds` or `.zip` file. Its
   game code is `AWIP`. Other versions do not work.
2. Download the zip for Windows from the releases and unpack it into a folder.
3. Start `HotelDusk.exe` and choose your ROM. The first start takes a few
   seconds longer.

It needs 64-bit Windows 10 or 11. Linux and the Steam Deck have not been tried.

The two screens are the pages of a book, as on the console: the pen works on
the right page.

| | Keyboard and mouse | Gamepad (Xbox names) |
| --- | --- | --- |
| Pen | left button, or C | right stick and RT |
| Second finger | right button, or V | L3 |
| D-pad | arrow keys, or W, A, S, D | D-pad or left stick |
| A, B, X, Y | F, Z, X, Y | A, B, X, Y |
| L, R | Q, E | LB, RB |
| START, SELECT | Enter, left Shift | Start, Select |
| Close the lid | Space | LT |
| Mic sound (blowing) | M | R3 |
| Fast forward | hold Tab | choose a button in the menu |
| Past dialogue | H | choose a button, or open it from the menu |
| Menu | F1 | Start and Select together |
| Full screen | F11 or Alt+Enter | in the menu |

The game is played with the pen. The D-pad walks, and A or R go on in a text.
B, X, Y and L are not used if you play right-handed.

Keys, picture, sound and language can be changed in the menu. The game says at the
start how it opens.

![The F1 menu: keys, picture, gap between the pages, volume and language](docs/images/menu.png)

### Puzzles that need more than the pen

- **Two switches at once.** On the console you push them with two fingers. With
  the mouse:
  1. Point at the lower part of the left switch and hold the **right** button.
  2. Keep holding it, point at the right switch and hold the **left** button too.
  3. Keep holding both and move the mouse up.

  On a touchpad, hold V instead of the right button and C instead of the left.
  With a gamepad, hold L3 and then RT, and move with the right stick.
- **Closing the console.** Some puzzles want it closed for a moment: hold Space.
- **Blowing.** Some want you to blow into the microphone: hold M. The game does
  not listen to the microphone of the PC.
- **Stuck?** While a puzzle is open, the F1 menu has the button "Skip this
  puzzle". The story goes on as if you had solved it.

### Fast forward and past dialogue

Hold Tab and the game runs up to three times as fast, music included. How fast it
gets depends on your PC.

Press H to read the last 300 things that were said, and who said them. Thoughts
are in italics. The game waits while the list is open.

![The list of past dialogue over a talk between Hyde and Dunning](docs/images/dialogue.jpg)

### Saved games and patches

Everything of yours is in the folder `data` next to the program: the saved games
and the settings, and two folders.

- **`backups`** has copies of your older saved games. The program makes one
  before the game saves over the old file, and keeps the last 20. To go back to
  one, close the game, copy the file into `data` and give it the name of the
  `.sav` file there.
- **`patches`** is for translations and other changes. Put `.bps` or `.ips`
  files into it and start the game. They are used in the order of their names,
  and your ROM file stays as it is. To play without a patch, take it out again.

## What is different from the console

- The 3D scenes are drawn by the graphics card in the size of the window.
- The drawings of the people and other 2D pictures are redrawn for large screens
  by a small neural network from
  [Anime4K](https://github.com/bloc97/Anime4K). A graphics card that is too slow
  for it gets a simpler method by itself.
- The F1 menu has a switch for that ("Sharpen people and drawings"), and two more
  that are off at first: smooth text, and smooth textures in the 3D scenes.
- The gap between the two pages is as wide as the hinge of the console, so that the
  pictures that cover both pages line up. The F1 menu makes it narrower.
- The camera stands still where it shook a little on the console.
- The text, the puzzles and the usual speed are the same.

The reception desk, with the default settings:

![A closer look at the reception desk: Hyde on the left page, the desk in 3D on the right one](docs/images/counter.jpg)

The same picture without and with the sharper drawings, enlarged from a window of
1920x1080:

| Off | On |
| --- | --- |
| ![Hyde's face with visible pixels](docs/images/drawings-off.png) | ![Hyde's face with smooth lines](docs/images/drawings-on.png) |

## Building it

You need Rust and, for the way below, the C compiler of Visual Studio.

```
cargo run --release -p hd-recomp -- <rom.nds> --translate
cargo run --release -p hd-runtime -- <rom.nds>
```

The first command writes the translated code to `generated/`, which stays on
your PC, and the second one compiles it into the program. The release for
players is made by `tools/package.ps1`. It contains no code of the game: the
program translates the ROM itself and compiles it with
[TinyCC](https://bellard.org/tcc/).

| | |
| --- | --- |
| `crates/hd-format` | the compressed files of the game |
| `crates/hd-rom` | the parts of a ROM |
| `crates/hd-arm` | the ARM and Thumb decoder |
| `crates/hd-recomp` | finds the functions and translates them to C |
| `crates/hd-runtime` | memory, graphics, sound and the rest of the console |

Tests that need the ROM read its path from the environment variable `HD_ROM`
and skip themselves without it.

## Sources

[GBATEK](https://problemkaputt.de/gbatek.htm), the ARM manuals, and
[melonDS](https://github.com/melonDS-emu/melonDS),
[N64Recomp](https://github.com/N64Recomp/N64Recomp) and
[ds-decomp](https://github.com/AetiasHax/ds-decomp) to look things up. No code
was copied from them.
