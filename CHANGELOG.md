# Epoxite update log

[README](README.md) · [Keyboard controls](README.md#terminal-controls) · [All releases](https://github.com/La-Farina/Epoxite/releases)

## [v1.3f](docs/releases/v1.3f.md) · 2026-12-21

- Combine wrapping arithmetic, cancel repeated XOR operands and remove dead accumulator values.
- Emit loops for repeated stages and split long expressions across helper functions.
- Replace the token parser with precomputed arithmetic tables for irregular streams.
- Generate 16 reference cases per arithmetic project and provide an expanded source view.

## [v1.3e](docs/releases/v1.3e.md) · 2026-12-21

- Discover direct callees in flat images and accept explicit function boundaries.
- Export a Cargo project, checked entry harness, call edges and byte-level gaps.
- Structure short branch trees and entry loops. Support guarded immutable tables with `--rom`.
- Add a raw regression suite for AArch64, x86 and x86_64.

## [v1.3d](docs/releases/v1.3d.md) · 2026-12-21

- Recover the entry point, helpers and formatting for a Linux Rust text report.
- Compare standalone and Cargo output, errors and exit status on 28 cases each.
- Improve Rust library names, Unicode iterators and debug record layouts.

## [v1.3c](docs/releases/v1.3c.md) · 2026-12-21

- Navigate basic blocks, loop edges, calls and data references from the terminal.
- Inspect inferred signatures alongside available DWARF records, enum variants and pointers.
- Recognize common library families and more guarded loops and tagged comparisons.
- Run `--text` to measure recovery of a stripped file and stdin analysis tool.

## [v1.3b](docs/releases/v1.3b.md) · 2026-12-21

- Compare named and stripped functions with `epoxite diff`. Inspect a pair or export matches and unpaired functions as TSV.
- Recover more x86_64 byte and word folds, including SSE2 and unrolled loops. Recognize additional scaled expressions in dispatch tables.
- Recover selected AArch64 NEON and x86_64 SSE2 byte counters as `filter` and `count`.
- Check 24 stripped x86_64 folds and 16 byte counters on either architecture. The fixtures include their original Rust and cover 288,960 comparisons.
- Preserve sessions saved by both 1.3a builds.

## [v1.3a](docs/releases/v1.3a.md) · 2026-12-20

This release includes the 1.2 series changes below and the ARM64 loop fix. On Gentoo Linux with an Apple M2, the release build passed 355 unit tests and all three stripped application checks. The [Frontier results](docs/releases/v1.3a.md#native-arm64-results) cover four optimization levels and record two incompatible signatures in 4,000 function builds.

- ARM64 revision 1 recovers seeded byte folds with 32-byte vector iterations, shorter vector loops and scalar tails. It checks when paired XOR constants cancel and preserves sessions from the first 1.3a build.
- Follow bounded chains of direct tail calls and retain the recovered helper and its return type.
- Lift three-level records, bounded table lookups, remainder dispatch and additional seeded AArch64 NEON reductions.
- Recover selected checked file reads and command-line operations in stripped Linux programs.
- Add a reproducible 1,000-function benchmark and three full command-line fixtures. Preserve the earlier challenge and survey, including their original scoring rules.

## [v1.2f](docs/releases/v1.2f.md)

- ARM64 revision 2 recognizes two more optimized layouts of a collected map’s capacity query. It checks the linked initialization, insertion and deallocation paths. The two Gentoo caller sequences now have regression tests.
- ARM64 revision 1 supports both relaxed and unrelaxed address loads for hash collections and tree range counts. Recheck saved 500-function surveys and identify the installed build with `epoxite doctor`.

- Recover more AArch64 NEON and scalar map/reduce loops, vector maps and filters. Check lane coverage and scalar cleanup paths.
- Infer selected hash and tree collection operations and give them descriptive names in clean output.
- Recognize more unsigned division, remainder, mask and population-count expressions on AArch64 and x86_64, plus selected x86_64 fused multiply-add paths.
- Keep 1.2e sessions compatible. Add regression tests for truncated instructions, invalid reciprocals and inconsistent vector paths.

## [v1.2e](docs/releases/v1.2e.md)

- Infer more descriptive names and simplify alignment, absolute differences, bit masks, ASCII conversion and wrapping arithmetic.
- Recover selected floating-point operations, nested records, tag and payload matches, vector operations and checked multiplication.
- Rebuild simple argument checks and read-only file opens in standalone and Cargo entry points.
- Add a [500-function survey](benchmarks/survey/README.md) and an executable test for argument counts, paths and exit codes.

## [v1.2d](docs/releases/v1.2d.md)

- Recover more AArch64 scalar operations, NEON loops, slice searches, constants and Rust collection transforms.
- Check linked helper code, byte-width tables and allocation paths. Recognize additional balanced stack frames.
- Type-check saved 121-function challenge folders with `--recheck`. Record the optimization level in each new report directory.
- Add 76,931 ARM64 comparisons and regression checks for changed operands, corrupt tables, skipped restores and lost lanes.

## [v1.2c](docs/releases/v1.2c.md)

- Recover more nested branches, jump tables, byte searches, slice operations and vector reductions.
- Recognize selected `Vec::pop` and UTF-8 `String::pop` paths, and simple console programs with helper calls.
- Name subtractive sequences, endpoint sums and increments. Share compatible record definitions and expose method wrappers while keeping free functions.
- Add 59 raw machine-code fixtures and compare standalone and Cargo console output. On the x86_64 opt-level 2 challenge, 108 of 121 functions passed, up from 81.

## [v1.2b](docs/releases/v1.2b.md)

- Keep referenced helpers and user labels visible. View unreferenced helpers with `clean --all`.
- Name common operations, split long record calculations and format generated Rust when rustfmt is available.
- Preserve unknown switch values in inferred enums. Export field offsets, switch values and omission reasons.
- Recognize more guarded lookups, byte searches, slice predicates, suffix comparisons and bit tests.
- Add a separate challenge with 121 functions and tests of the new machine-code patterns on three instruction sets.

## v1.2a ARM64 recovery, second revision

- Recover five NEON slice reductions, including wrapping increments before summation.
- Validate a recursive call inside a counted loop across different ARM64 register and branch layouts.
- Trace a short-slice guard through a linked byte comparison, paired stores into a vector and a checked allocation helper for owned data.
- Compare saved benchmark signatures across optimization levels and report how many previously missing translations now type-check.

## v1.2a ARM64 fix

- Preserve the return tag when the compiler selects a payload before moving the tag to W0.
- Recover more checked additions and optional byte lookups. Test both successful and failing cases.
- Report incompatible signatures separately and continue benchmarking the other functions.

## [v1.2a](docs/releases/v1.2a.md) · Readable recovery

- Recover more unrolled loops, iterator reductions, recursive calls, guarded byte lookups, checked additions, constant vectors and switch tables.
- Track known function pointers through full-width register copies. Mark inferred x86-64 boundaries in gaps between unwind entries.
- Inspect callers, follow callees, save function labels and review recovery decisions from the terminal.
- Compare generated Rust against the bundled cross-architecture fixtures and stripped builds at several optimization levels.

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
