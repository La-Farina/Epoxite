# Epoxite

**Inspect a binary and edit the Rust recovered from it, side by side in your terminal.**

[Install](#install) · [First session](#first-session) · [Keys](#terminal-controls) · [CLI reference](#command-reference) · [What’s new in v1.3f](docs/releases/v1.3f.md) · [Update log](CHANGELOG.md)

![Epoxite shows the bytes of a Fibonacci executable on the left, its editable Rust in the center, and the function list and files on the right](docs/screenshots/workspace.png)

Epoxite is an experimental decompiler and editor for Linux ELF files, raw machine code, hex and binary digits. Its Rust recovery supports subsets of AArch64, x86_64 and 32-bit x86. Recovery depends on the instructions and metadata in each input. Epoxite has no third-party Rust crate dependencies.

**[v1.3f](docs/releases/v1.3f.md)** simplifies AArch64 arithmetic streams, folds repeated blocks into loops and emits input-specific tests. Use `--expand` to see the individual Rust expressions even for large streams.

```bash
epoxite recover arithmetic.bits --arch aarch64 --expand --strict -o optimized
cargo test --offline --manifest-path optimized/Cargo.toml
less optimized/analysis/expanded.rs
```

**[v1.3e](docs/releases/v1.3e.md)** follows direct calls from a raw entry point and exports a checked Rust library, optional readable functions and a byte coverage map. A generated test harness is available when the entry path has no known gaps.

```bash
epoxite recover firmware.bin --arch aarch64 --base 0x8000 --entry 0x8000 -o recovered
epoxite recover code.hex --arch x86_64 --sweep -o recovered-hex
epoxite recover code.bits --arch x86 -o recovered-bits
```

**[v1.3d](docs/releases/v1.3d.md)** recovers a complete file-or-stdin text report on supported Linux builds. Use `epoxite --to-rust FILE -o recovered.rs` for one source file or `epoxite clean FILE -o project` for a runnable Cargo export. Test the included example with `bash upgrade-epoxite-v1.3d.sh --text`.

**[v1.3c](docs/releases/v1.3c.md)** adds a selectable block graph, cross-references, library call categories, debug type inspection and guarded-loop recovery. Press **Ctrl+P** and choose **Blocks** to explore the current function.

**[v1.3b](docs/releases/v1.3b.md)** adds `epoxite diff` to compare functions across two builds. It also recovers more x86_64 loops over byte and word slices and recognizes [byte counters](docs/releases/v1.3b.md#count-matching-bytes) on AArch64 and x86_64.

Press **Ctrl+P** and choose **Call links** to follow a call, **Explain function** to see a recovery decision or **Label function** to name a stripped function. The screenshots show the v1.1c palette retained in this release.

[Recovery limits](#understand-coverage) · [Benchmarks](#benchmarks) · [Releases](https://github.com/La-Farina/Epoxite/releases)

## Install

Use a recent stable Rust toolchain, Cargo, a system linker and a Unix terminal with `stty`.

**Offline installer** · If you have the 1.3f source installer, run it from your download directory. It builds and tests the bundled code and saves a restore script before replacing an existing installation.

```bash
bash upgrade-epoxite-v1.3f.sh
"$HOME/.local/bin/epoxite" doctor
```

**Build from Git** · To try a bundled example with the current source, use these commands.

```sh
git clone https://github.com/La-Farina/Epoxite.git
cd Epoxite
sh install.sh
export PATH="$HOME/.local/bin:$PATH"
epoxite --version
epoxite coverage examples/add.o
epoxite clean examples/add.o --function 0x10
```

The installer tests the project and installs the release build at `~/.local/bin/epoxite`. To build without installing, run `cargo test --locked --offline` and `cargo build --release --locked --offline`.

The last command selects the subtraction function at address `0x10` in the bundled object. Addresses vary between binaries.

```rust
pub fn subtract(x: u32, y: u32) -> u32 {
    x.wrapping_sub(y)
}
```

Run `epoxite doctor` to check local tools. Assembly display can use GNU objdump or LLVM objdump. ELF dependency listing uses readelf. Formatting uses rustfmt. Some recovery passes use Python 3, including multi-binary recovery.

## First session

Run `epoxite` to open the start screen. Type to filter actions, press `Ctrl+O` to open a file, or press `1`–`4` to reopen a recent file.

![Epoxite start screen with a yellow-to-red wordmark, Open file selected, four recent files and keyboard shortcuts](docs/screenshots/start.png)

To follow along with the bundled example, run `epoxite examples/add.o` from the repository root.

1. Press `f`, type `subtract` and select the result. With at least 78 columns and 15 rows, a read-only preview shows the matching Rust from the current buffer. Press `Enter` to jump to the bytes or `Esc` to cancel.
2. Press `1` to focus the binary. Use `x` to switch between bits and hex. In the hex grid, move one byte with Left or Right and one row with Up or Down. Press `!` to expand the pane and `Esc` to restore the split.
3. Press `2` to focus Rust. Type `/wrapping_sub` and press `Enter`. Use `n` and `N` to move between matches. Press `Esc` to clear the highlights.
4. Press `w` to edit. The status line changes from **NORMAL** to **INSERT**. Press `Esc` to finish editing and `s` to save. A `[+]` marks unsaved text, including freshly generated Rust.
5. Press `3` to browse files or `Ctrl+P` to search commands. Reopen saved work with `epoxite open DIR`. Opening the original binary regenerates Rust. Epoxite chooses a separate output directory if the generated code differs from an existing saved library.

### Finding a function

Press `f` to browse functions. In this example, selecting `fibonacci` previews the Rust loop on the right. Press `Enter` to jump to the function or `Esc` to keep your place.

![Function browser with fibonacci selected at address 0x117c, its Rust preview, and filters for readable, register, partial and skipped ranges](docs/screenshots/functions.png)

Use `Tab` to cycle through all, readable, register, partial and skipped ranges. Filter by name, address, role or status. Use `Ctrl+U` to clear the query. When a binary has been stripped, a leading `~` marks a suggested name. The original symbol or address stays visible below the results. A range without a matching definition may have no Rust preview.

Back in the editor, `,` and `.` move between readable functions in address order. On wide screens, `g` toggles the list above Files. Pressing `3` gives Files the full right column.

## Choose a Rust view

| Command | Use it to |
| --- | --- |
| `epoxite clean FILE` | Read concise functions with inferred names. Recognized runtime helpers are hidden. |
| `epoxite clean --all FILE` | Include unreferenced runtime and trivial functions. |
| `epoxite clean --no-format FILE` | Skip rustfmt. Also works with `readable`. |
| `epoxite readable FILE` | Trace functions back to addresses, see which names came from symbols and inspect possible switch tags. |
| `epoxite faithful FILE` | Examine supported machine operations using registers and bounded memory. Partial paths can return an error. |

For a stripped executable, start with `epoxite coverage FILE`. Copy an address from the first column and pass it to `--function`. A symbol name also works when present. Selected functions can include the helpers they call. Addresses belong to one particular build.

```sh
epoxite readable examples/add.o --function 0x10
epoxite faithful examples/add.o --function subtract
epoxite clean examples/add.o -o recovered.rs
epoxite clean examples/add.o -o recovered-project
epoxite verify recovered-project
```

Use a new output path for each export. A path ending in `.rs` creates a single file. A directory export includes `src/lib.rs`, `analysis/names.tsv` and `analysis/coverage.tsv`. Epoxite groups related functions in separate source files when possible. A recognized printing loop can also produce a runnable entry point. Many exports are libraries.

The export includes `analysis/fields.tsv` for field offsets, `analysis/tags.tsv` for possible switch values in readable mode and `analysis/omitted.tsv` for hidden helpers. A stripped constant or identity function can be genuine application code. Use `--all` or select an address to inspect it. Inferred names describe behavior and can differ from the original source.

### Understand coverage

| Status | Meaning |
| --- | --- |
| `readable` | Epoxite produced a higher-level Rust function. |
| `register` | Epoxite translated the supported operations using register arguments and byte-addressed memory. |
| `partial` | Some paths remain unresolved. Read the diagnostic before relying on this function. |
| `skipped` | Epoxite could not emit a function for this range in the selected mode. |

The generated count includes partial translations. Use `--app-only` to hide recognized runtime code. Unknown roles stay visible. A name such as `hash_bytes` describes an inferred operation. Types, ownership and control flow can also differ from the original source. For example, printable bytes alone cannot distinguish every `String` from a `Vec<u8>`.

`epoxite verify` runs offline Cargo checks. Compilation checks Rust types and syntax. Compare outputs on representative inputs to check behavior. Inspect recovered code before running it and use Cargo only on trusted projects, since build scripts and procedural macros can run code.

## Compare builds

Run these commands from the source folder. The sample functions were compiled at different optimization levels and stripped of their names.

```sh
epoxite diff benchmarks/folds/level-1.elf benchmarks/folds/level-2.elf
epoxite diff benchmarks/folds/level-1.elf benchmarks/folds/level-2.elf --function 0x401150
```

The second command shows how a function moved to `0x401180`. Check the two Rust bodies alongside the byte and recovery status columns. Matching text alone cannot establish equal behavior. See [pairing rules and limitations](docs/releases/v1.3b.md#compare-two-builds).

## Machine code

These examples recover the same wrapping addition from three instruction sets. Keep the bytes in file order. The launcher and command palette also accept **Paste hex** and **Paste bits**.

```sh
epoxite clean --raw aarch64 --hex '00 00 01 0b c0 03 5f d6'
epoxite clean --raw x86 --hex '8b 44 24 04 03 44 24 08 c3'
epoxite clean --raw x86_64 --bits '10001001 11111000 00000001 11110000 11000011'
```

```rust
pub fn raw_entry(x: u32, y: u32) -> u32 {
    x.wrapping_add(y)
}
```

| Input | What to expect |
| --- | --- |
| Linux ELF | Function discovery and partial Rust recovery for AArch64, x86_64 and 32-bit x86. Coverage varies with compiler, optimization and available metadata. |
| PE and Mach-O | Limited header inspection. |
| `.bin`, `.raw` | Headerless code treated as one function. Use `--raw ARCH` to override a guess and `--base ADDRESS` to set the starting address. |
| `.hex`, `.bits` | Text decoded before analysis. Use two hex digits or eight bits per byte. Spaces and commas between bytes are optional. |
| Rust or text file | Open the file directly in the editor. |

Raw CPU guesses rely on return-byte patterns and can be wrong. Raw inputs also lack the symbols, relocations and read-only sections available in linked executables. Use a file for long inputs. The input reader is capped at 32 MiB. For encoded files, the limit applies to text before decoding.

### Long arithmetic functions

A specialized path handles long little-endian AArch64 functions that update W0 with unshifted ADD, SUB and EOR operations and end in RET. It accepts W0–W7 register operands and 12-bit ADD or SUB immediates. It validates each instruction and requires at least 16 operations.

Through 512 operations, this path emits individual Rust statements. Larger functions use a loop and a compact table with one token per operation. The generated `main` is a test harness for the recovered function.

## Settings and saved work

Run `epoxite config` to create the default configuration if missing and print its path. Open **Settings** in the launcher to edit it. Restart to apply saved changes. The default path is `~/.config/epoxite/config.toml`, honoring `XDG_CONFIG_HOME`.

- The `terminal` and `midnight` themes use your terminal background. Choose `paper` for a light background. The interface supports truecolor and 256-color terminals. No icon font is required.
- The full logo fits on the start screen at 67 columns by 24 rows. Smaller windows show a compact title.
- Under `[appearance]`, the default `accent = 220` selects gold. Older defaults `117` and `121` also select gold. Other accent values use the corresponding terminal color in `terminal` and `midnight`.
- Under `[appearance]`, set `wrap = false` to disable line wrapping or `outline = false` to hide the readable list. The `z` and `g` keys toggle them during a session.
- Set `assembly` and `explorer` percentages under `[layout]`. Rust takes the remaining width. When inspecting a binary at 90 columns and 10 rows or more, all three panes fit. At 62–89 columns, `3` swaps Binary for Files alongside Rust. Smaller windows show the focused pane.
- Mouse input, line numbers, indentation, cache use and shortcut aliases are configurable.
- Saved binary projects keep local paths, navigation state and optional analysis caches under `.epoxite/`. Saving pasted input stores a copy there. Keep private inputs and workspace metadata out of public commits.

## Command reference

For rows beginning with `FILE`, put `epoxite` before your input path. Function addresses accept decimal or hexadecimal with a `0x` prefix. For example, `epoxite ./program --cfg 0x880` prints the control-flow graph for that function.

| Command or arguments | What it does |
| --- | --- |
| `epoxite [FILE]` | Open the TUI with an executable, text file or directory. With no file it opens the launcher. |
| `epoxite --version` or `epoxite -V` | Print the release version. |
| `epoxite open PATH` | Open a file or project directory. |
| `epoxite inspect FILE` | Show format, architecture, ranges and recovery totals. |
| `epoxite functions FILE` or `epoxite symbols FILE` | List detected functions and ranges. |
| `epoxite strings FILE` | Print the strings report. |
| `epoxite decompile FILE` | Write recovered Rust to stdout. |
| `epoxite decompile FILE -o DIR` | Export a Cargo project to a new directory. |
| `epoxite verify DIR` | Run offline Cargo check in a trusted project. |
| `epoxite --hex 'BYTES'` | Read hexadecimal byte text. |
| `epoxite --bits 'BITS'` | Read binary digits in groups of eight. |
| `epoxite config` | Create missing settings and print the configuration path. |
| `epoxite themes` | List color themes. |
| `epoxite doctor` | Show terminal and tool availability. |
| `epoxite -h, epoxite --help` | Print usage and keyboard shortcuts. |
| `epoxite --to-rust FILE [-o NEW.rs]` | Write a standalone program when Epoxite recognizes a complete entry point. Defaults to FILE.rs and requires a new path. |
| `epoxite --merge-rust BIN BIN…` | Emit one program on stdout from at least two matching Test 4 executables. |
| `epoxite --merge-rust --help` | List merge options. Use `-o NEW.rs` to create a file and `--io` with `rust`, `c`, `cpp` or `go` to select the I/O convention. |
| `FILE -o DIR, FILE --output DIR` | Choose the recovery workspace for the interactive editor. |
| `FILE --raw ARCH` | Treat FILE as machine code (x86_64, aarch64 or x86). |
| `FILE --base ADDRESS` | Raw binary load address (hex 0x... or decimal). |
| `FILE --inspect` | Print detected format, architecture and function count. |
| `FILE --dump-rust` | Print type-checked Rust including partial functions. |
| `epoxite stats FILE` | Count high-level, register, partial and skipped functions by role. |
| `epoxite explain FILE [--function NAME]` | Inspect recovery decisions, reasons and call edges. |
| `epoxite graph FILE [--function NAME]` | List decoded calls and tail transfers. |
| `epoxite blocks FILE --function KEY [--dot]` | Explore basic blocks and loop depth, or export Graphviz DOT. |
| `epoxite xrefs FILE [--function KEY] [--to ADDRESS]` | Find callers, destinations and references to static data. |
| `epoxite libraries FILE [--function KEY]` | Categorize recognized library calls using available names. |
| `epoxite types FILE [--function KEY]` | Inspect inferred signatures and local DWARF types. |
| `epoxite diff OLD NEW [--all] [--tsv]` | Compare functions by symbol, machine bytes or readable Rust. Export all rows with `--tsv`. |
| `epoxite diff OLD NEW --function KEY [--against NEW_KEY]` | Print both recoveries for an automatic or manually selected pair. |
| `epoxite compare FILE OTHER` | Compare two coverage summaries, or compare the clean export with a saved .rs file. |
| `epoxite label FILE ADDRESS NAME` | Save a local label. Use a dash to clear it. |
| `epoxite coverage FILE` | Show readable, register, partial and skipped ranges with diagnostics and roles. |
| `epoxite clean FILE` | Print concise Rust with inferred names and types. Hide recognized runtime helpers. |
| `epoxite readable FILE` | Add addresses, name provenance and possible switch tags. |
| `epoxite faithful FILE` | Print checked register translations with explicit failures on partial paths. |
| `epoxite clean FILE --function 0xADDRESS` | Select one root with its supported helpers. Works in all three views. |
| `epoxite clean FILE -o DEST` | Save a new .rs file or a Cargo project with an address map. Works in all three views. |
| `epoxite coverage FILE --app-only` | Hide identified runtime ranges and retain unknowns. |
| `epoxite decompile FILE --app-only -o DIR` | Export a filtered Cargo project with coverage details. |
| `epoxite --function 0xADDRESS FILE` | Recover one function by address with supported direct helpers. |
| `epoxite lift FILE` | Emit functions using register arguments and a mutable byte slice. |
| `FILE --function NAME` | Prefer concise Rust for one symbol or hex address. |
| `FILE --readable-only` | Print source-style functions without the register runtime. |
| `FILE --coverage` | Print per-function results and roles. |
| `FILE --lift-rust` | Force register-level Rust, including with `--function`. |
| `FILE --dump-raw` | Print low-level recovery including CFG. |
| `FILE --calls` | Show AArch64 call sites and known targets. |
| `FILE --audit` | Whole-program function coverage, CFG evidence. |
| `FILE --graph` | Emit call graph in Graphviz DOT text. |
| `FILE --strings` | List printable ELF .rodata strings. |
| `FILE --entry-main` | Resolve AArch64 main from startup/ELF relocation. |
| `FILE --cfg ADDRESS` | Report AArch64 blocks, loops and cycle regions. |
| `FILE --cfg-dot ADDRESS` | Export AArch64 basic-block graph as Graphviz DOT. |
| `FILE --dataflow ADDRESS` | Report conservative AArch64 register values. |
| `FILE --ssa ADDRESS` | Show live-use-filtered scalar phi candidates. |
| `FILE --stack ADDRESS` | Show verified stack-relative memory accesses. |
| `FILE --mem-ir ADDRESS` | Track known stack values and verified NEON initializers. |
| `FILE --rust-fragments ADDRESS` | Emit verified partial stack-array Rust constants. |
| `FILE --array-ir ADDRESS` | Report indexed and post-index scalar memory operations. |
| `FILE --symbolic-arrays ADDRESS` | Show symbolic base/index expressions and SSA provenance. |
| `FILE --provenance ADDRESS` | Show must-proven pointer origins and uncertainty sources. |
| `FILE --bounds ADDRESS` | Check scalar index ranges and active stack-frame containment. |
| `FILE --loop-bounds ADDRESS` | Recover strictly guarded loop index ranges. |
| `FILE --path-bounds ADDRESS` | Trace scalar stack accesses across AArch64 paths. |
| `FILE --stack-map ADDRESS` | Map stack bytes to reader and writer instructions. |
| `FILE --bench-analysis ADDRESS` | Time in-process data-flow and SSA solves. |
| `FILE --export DIR` | Create a new, non-overwriting Cargo recovery project. |

To read generated code immediately, use `epoxite ./program --dump-rust | less`. For a recognized standalone stage, export to a new path and review the Rust before compiling it.

```sh
epoxite --to-rust ./program -o recovered.rs
less recovered.rs
```

After reviewing the output, compile and run it with trusted input.

```sh
rustc --edition 2021 -O recovered.rs -o recovered
./recovered < input.bin
```

## What multi-binary recovery does

The Test 4 merger reads each executable and recognizes the byte-update algorithm. It normalizes equivalent representations of the initial previous byte, hash seed, wrapping increment and rotation. For example, rotating a 32-bit word right by 27 gives the same value as rotating it left by 5. All inputs must agree on the recovered parameters. A changed hash increment or unsupported layout rejects the merge. Output order is independent of the order of the input binaries. The output path must be new.

The generated program reads stdin in chunks, counts bytes in eight bins, counts equal-byte runs and tracks the longest run. It updates a wrapping 32-bit hash for each byte. Rust I/O is the default. The merger also accepts `--io c`, `--io cpp` and `--io go` to select the corresponding I/O convention. Error behavior can differ across the original runtimes.

```sh
rustc --edition 2021 -O examples/test4_merged.rs -o /tmp/epoxite-example
printf aaabb | /tmp/epoxite-example
# 5 2 3 6bbb550e 0 0 0 5 0 0 0 0
```

Here, five input bytes produce two runs of lengths three and two. Both letters fall in the fourth bin (byte values 96 through 127).

## Inspect an AArch64 function

Get addresses from `epoxite functions FILE`. On supported instructions, `--path-bounds ADDRESS` reports byte ranges relative to the entry stack pointer. `--stack-map ADDRESS` groups stack bytes by the instructions that may read or write them. SIMD/FP loads and stores can appear alongside scalar accesses. A mapped image load can include its read-only bytes. Ranges have exclusive upper endpoints. Stack-frame containment alone does not establish a Rust array length, initialization or aliasing guarantee.

## Terminal controls

| Action | Key |
| --- | --- |
| Search commands / open a file | Ctrl+P / Ctrl+O |
| Search the explorer folder / go to line or address | Ctrl+F / Ctrl+G |
| Focus binary, Rust or explorer / cycle panes | 1, 2, 3 / Tab |
| Browse functions / cycle recovery filters / clear query | `f` / Tab / Ctrl+U |
| Select result / page through Rust preview | ↑ or ↓ / ← or → when the preview is visible |
| Previous or next readable function / toggle readable list | `,` or `.` / `g` |
| Switch between individual bits and the hex grid | `x` |
| Switch between binary and assembly | v |
| Toggle Rust line wrapping | `z` |
| Keep or cancel a live Rust search | Enter / Esc |
| Next or previous confirmed match in Rust | `n` / `N` |
| Follow a function name in Rust | Enter |
| Keyboard help in binary or Rust | ? |
| Bookmark a Rust line / navigate backward or forward | b / [ or ] |
| Toggle a panel fullscreen | !, @, # |
| Move | h, j, k, l |
| Enter write mode / leave write mode | w / Esc |
| Save / quit | s / q |
| Search the current panel | / |
| Undo / redo | U or Ctrl+Z / R or Ctrl+Y |
| Create a file / directory in the explorer | n / N |
| Copy / paste | c / p |
| Move to trash / open trash | d / t |
| Search file contents in the explorer / leave search results | ? / Esc |
| Copy a selected path / restore a selected trash item | C / p in trash |
| Permanently delete a selected entry | D, then y to confirm |
| Open an entry / jump from assembly to recovered function | Enter |
| Previous or next assembly function | h / l or Left / Right |
| Page through a panel / jump to beginning or end | Page Up / Page Down, Home / End |
| Insert newline / configured indentation in write mode | Enter / Tab |
| Remove text before or after the cursor in write mode | Backspace / Delete |
| Quit prompt | s saves and exits, d or q discards, Esc cancels |

## Benchmarks

On Linux x86_64 with Rust 1.98.1, [1.3b](docs/releases/v1.3b.md#frontier-results) passed 3,998 of 4,000 Frontier function builds. At optimization level 2 the score rose from 799 to 999 out of 1,000 for the same seed. The two incompatible builds returned a constant with no visible input. Try `bash examples/check-v13b.sh` for the portable AArch64 and x86_64 regression suite.

On an Apple M2 running Gentoo Linux, v1.3a passed 355 unit tests and all three stripped application tests. For seed `254372535100671`, it passed 1,000 of 1,000 Frontier targets at Rust optimization levels `1` and `s` and 999 at levels `2` and `3`. Both optimized builds lost the same slice parameter. No compared function returned a wrong result. The workload covers selected patterns and does not predict recovery rates for other programs.

The [Frontier benchmark](benchmarks/frontier/README.md) creates 1,000 functions from a recorded seed, strips the executable and checks the recovered Rust. The application suite compares the output and exit status of three complete command-line fixtures against standalone Rust and Cargo exports. See the [1.3a notes](docs/releases/v1.3a.md) for test conditions and limits.

```sh
bash examples/check-apps.sh
for level in 1 2 3 s; do
    EPOXITE_SEED=254372535100671 bash examples/check-frontier.sh "$level"
done
```

The [500-function survey](benchmarks/survey/README.md) tests 13 families of generated Rust functions. In Linux host-side comparisons with Rust 1.98.1, v1.2f passed 499/500 targets for cross-compiled AArch64 inputs at optimization levels 1, 2, 3 and s, and 405/500 for x86_64 at level 2. The report separates absent translations, signature mismatches and behavioral errors.

The [121-function challenge](benchmarks/field/README.md) measures selected targets in a stripped executable. On AArch64 Linux inputs cross-compiled with Rust 1.98.1, 1.2d matched all 121 targets at each of four optimization levels in host-side comparisons. Compiler settings matter. Forcing frame pointers gave 36–45 matches, and the x86_64 Rust 1.98.1 input at opt-level 2 gave 95. See the [results and limitations](docs/releases/v1.2d.md#reference-runs).

The [v1.2a checks](docs/releases/v1.2a.md#testing) include raw AArch64, x86 and x86-64 examples and a 21-function native benchmark across Rust optimization levels. They report missing translations separately from behavioral comparisons.


The stripped application benchmark builds a Rust CLI, removes its symbols and recovers Rust. Only then does the test consult the unstripped executable to match addresses to the reference functions.

| Build | Selected functions recovered | Comparisons passed | All detected ranges |
| --- | ---: | ---: | ---: |
| [v1.1b on Linux x86_64](docs/releases/v1.1b.md#validation) | 19 of 19 | 38,915 | 572 |
| [v1.1a on Gentoo AArch64](docs/releases/v1.1a.md#validation) | 19 of 19 | 38,915 | 671 |

The comparisons cover the selected functions. The full binaries also contain library and startup code. In the x86_64 build, 40 ranges produced readable Rust, 30 used register-level Rust, 278 were partial and 224 were skipped. The builds use different architectures and toolchains, so their range counts are not directly comparable.

To repeat the checks on Linux, use Bash, a C compiler and linker, GNU strip, Rust and Cargo. Run these commands from the repository root. Tests create fresh directories under `~/Downloads`.

```sh
cargo test --locked --offline
cargo build --release --locked --offline
export EPOXITE_BIN="$PWD/target/release/epoxite"
bash examples/check-fibonacci.sh
bash examples/check-stripped.sh
bash examples/check-optimized.sh
bash examples/check-cross-recovery.sh
bash examples/check-v12c.sh
bash examples/check-v12d.sh
bash examples/recheck-challenge.sh
bash examples/check-console.sh
bash examples/check-v12.sh
bash examples/check-challenge.sh
EPOXITE_REQUIRE_ALL=1 bash examples/check-application.sh
```

The application check with `EPOXITE_REQUIRE_ALL=1` returns a failure if it misses any of the 19 targets. Compiler and linker versions can change the patterns in the executable. Check each test's output for skipped comparisons.

### Earlier benchmarks

The [v1.0a Finale report](docs/releases/v1.0a.md) covers 14 cases in a five-stage pipeline. See the [Finale runner](benchmarks/finale/README.md) to repeat it. The earlier AArch64 Test 4 run covered eight profiles of a single algorithm with 12 inputs each.

[Methodology](docs/BENCHMARKS.md) · [Measured results](docs/RESULTS.md) · [Raw samples](benchmarks/results/v0.ag.json) · [v1.0b release notes](docs/releases/v1.0b.md)

## License

Epoxite is released under the GNU General Public License, version 3 only (`GPL-3.0-only`). See [LICENSE](LICENSE). Attribution and notices accompanying earlier source or third-party components are retained where applicable.
