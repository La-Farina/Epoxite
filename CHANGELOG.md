# Epoxite update log

[README](README.md) · [Keyboard controls](README.md#terminal-controls) · [All releases](https://github.com/La-Farina/Epoxite/releases)

## [v1.1c](docs/releases/v1.1c.md) · A shared terminal palette

- The [start screen](docs/screenshots/start.png) and loading screen share a yellow-to-red Epoxite wordmark. A compact title leaves room for actions on smaller terminals.
- Gold marks the active selection, orange labels sections and coral marks the current row. The [workspace](docs/screenshots/workspace.png), command menu, search bar and [function browser](docs/screenshots/functions.png) use the same keyboard hints.
- Rust syntax, byte values and file names use warm colors in both truecolor and 256-color terminals. Terminal and Midnight retain the terminal background and white splits. Paper uses dark ink on a light background.
- Existing configuration files and shortcuts still work. The previous default accent values now select gold. Older sessions keep their bookmarks and cursor positions for matching inputs.

The decompiler and its recovery limits are unchanged from v1.1b.

## [v1.1b](docs/releases/v1.1b.md) · Terminal workspace

### Appearance

- Replaced the heavy pane frames with thin white dividers and an underline on the focused pane. The Terminal and Midnight themes keep your terminal background.
- Added a mode indicator, cursor position, file and input details to the status line. `[+]` marks unsaved text. Press `w` to enter **INSERT** and `Esc` to return to **NORMAL**.
- Refreshed the start screen, command palette, progress display and file list. Rust now has a block cursor, highlighted line numbers, indentation guides and `~` markers after the last line.
- Added truecolor rendering with a 256-color fallback. The interface uses ordinary terminal glyphs and needs no icon font.

### Navigation

- Press `f` to filter functions by name, address, role or status. Use `Tab` to cycle recovery categories and preview matching Rust before jumping.
- Press `,` or `.` to visit the previous or next readable function. On wide terminals, `g` toggles the readable list above Files.
- Press `x` to switch between individual bits and a grid of 4, 8 or 16 bytes per row. Click a byte or its text representation to select the same offset.
- Search Rust with `/` and preview matches with the arrow keys. Press `Enter` to keep a match, then `n` or `N` to continue. Press `Enter` on a function name to follow a definition in the current buffer.
- Toggle line wrapping with `z`. Wrapping, highlights and guides affect only the display.

### Upgrading

Existing key aliases and settings remain in place. The optional `wrap` and `outline` settings default to `true`. Compatible saved sessions retain their cursor and bookmarks. Epoxite recomputes analysis when the cache version changes.

The recovery engine and its limits are unchanged from v1.1a. A suggested name in the browser starts with `~`. The original symbol or address stays available for comparison.

## [v1.1a](docs/releases/v1.1a.md) · Readable Rust for stripped executables

- Added function discovery by address, recovery diagnostics and the `clean`, `readable` and `faithful` views.
- Added grouped Cargo exports with address and coverage maps. Expanded supported Rust patterns, including selected AArch64 string and byte-vector constructors.

## [v1.0b](docs/releases/v1.0b.md) · Raw machine code

- Added raw byte, hexadecimal and binary text inputs, pasted machine code and a terminal workspace for inspecting and editing results.
- Added saved projects and a compact representation for long, supported AArch64 arithmetic sequences.

## [v1.0a](docs/releases/v1.0a.md) · Five-stage recovery

- Added standalone Rust output for the five recognized Finale stages, plus project export and the command reference.
