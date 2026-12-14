# Epoxite

**Inspect an executable, recover Rust and edit it in the terminal.**

[Get v1.1a](https://github.com/La-Farina/Epoxite/releases/tag/v1.1a) · [Release notes](docs/releases/v1.1a.md) · [Commands](#command-reference) · [Keyboard controls](#terminal-controls) · [Benchmarks](#benchmarks) · [GPL-3.0-only](LICENSE)

Epoxite is an experimental Rust decompiler and three-pane editor. It reads Linux ELF files, raw machine code, hex and binary digits. It has no third-party Rust crate dependencies.

**New in v1.1a**

Find functions in stripped executables, select them by address and follow direct calls into recovered helpers. Choose simple Rust, annotated Rust or a register-level translation. Export the result as a file or a Cargo project with a map from addresses to Rust names.

## Install

Use a recent stable Rust toolchain, Cargo, a system linker and a Unix terminal with `stty`. The following commands build the tagged release and try a bundled example.

```sh
git clone --branch v1.1a https://github.com/La-Farina/Epoxite.git
cd Epoxite
sh install.sh
export PATH="$HOME/.local/bin:$PATH"
epoxite --version
epoxite coverage examples/add.o
epoxite clean examples/add.o --function 0x10
```

The installer tests the project and installs the release build at `~/.local/bin/epoxite`. To build without installing, run `cargo test --locked --offline` and `cargo build --release --locked --offline`.

The last command selects the subtraction function in this particular object file.

```rust
pub fn subtract(x: u32, y: u32) -> u32 {
    x.wrapping_sub(y)
}
```

Run `epoxite doctor` to check local tools. Assembly display can use GNU objdump or LLVM objdump. ELF dependency listing uses readelf. Formatting uses rustfmt. Some recovery passes use Python 3, including multi-binary recovery.

## Choose a Rust view

| Command | Use it to |
| --- | --- |
| `epoxite clean FILE` | Read concise functions with inferred names. Recognized runtime helpers are hidden. |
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

### Understand coverage

| Status | Meaning |
| --- | --- |
| `readable` | Epoxite produced a higher-level Rust function. |
| `register` | Epoxite translated the supported operations using register arguments and byte-addressed memory. |
| `partial` | Some paths remain unresolved. Read the diagnostic before relying on this function. |
| `skipped` | Epoxite could not emit a function for this range in the selected mode. |

The generated count includes partial translations. Use `--app-only` to hide recognized runtime code. Unknown roles stay visible. A name such as `hash_bytes` describes an inferred operation. Types, ownership and control flow can also differ from the original source. For example, printable bytes alone cannot distinguish every `String` from a `Vec<u8>`.

`epoxite verify` runs offline Cargo checks. Compilation checks Rust types and syntax. Compare outputs on representative inputs to check behavior. Inspect recovered code before running it and use Cargo only on trusted projects, since build scripts and procedural macros can run code.

## First session

Run `epoxite` for the launcher or `epoxite examples/add.o` to open a binary directly.

| 1 · Binary | 2 · Rust | 3 · Files |
| --- | --- | --- |
| Inspect offsets, bits and hex. Press `v` for assembly when available. | Edit generated code, compare changes and bookmark lines. | Browse files, search folder contents and open saved work. |

1. Press `Ctrl+P`, type `functions`, then press Enter. Choose a function and press Enter again. Navigation uses generated names, so some functions have no matching Rust definition.
2. Press `2`, then `w` to edit Rust. Press Esc to return to normal mode, then `s` to save. Save before switching files.
3. Reopen saved work with `epoxite open DIR`. Opening the original binary regenerates Rust. If the generated code differs from an existing saved library, Epoxite chooses a separate output directory.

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

- Choose `terminal`, `midnight` or `paper`. The paper theme uses a light background and dark borders.
- Set assembly and explorer widths with percentages. The Rust pane takes the remaining space. At 52–81 columns, binary and Rust share the screen and `3` opens Files. Smaller terminals show the focused pane.
- Configure mouse input, line numbers, indentation, cache use and shortcut aliases.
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
| Switch between binary and assembly | v |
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

The stripped application benchmark builds a Rust CLI, removes its symbols and recovers Rust. Only then does the test consult the unstripped executable to match addresses to the reference functions.

On Gentoo AArch64, the engine shipped in v1.1a recovered **19 of 19 selected functions** and passed **38,915 comparisons**. The full executable contained 671 detected ranges, including runtime and library code. The [release notes](docs/releases/v1.1a.md) explain the coverage breakdown and limitations.

To repeat the checks on Linux, use Bash, a C compiler and linker, GNU strip, Rust and Cargo. Run these commands from the repository root. Tests create fresh directories under `~/Downloads`.

```sh
cargo test --locked --offline
cargo build --release --locked --offline
export EPOXITE_BIN="$PWD/target/release/epoxite"
bash examples/check-fibonacci.sh
bash examples/check-stripped.sh
bash examples/check-optimized.sh
EPOXITE_REQUIRE_ALL=1 bash examples/check-application.sh
```

The application check with `EPOXITE_REQUIRE_ALL=1` returns a failure if it misses any of the 19 targets. Compiler and linker versions can change the patterns in the executable. Check each test's output for skipped comparisons.

### Earlier benchmarks

The [v1.0a Finale report](docs/releases/v1.0a.md) covers 14 cases in a five-stage pipeline. See the [Finale runner](benchmarks/finale/README.md) to repeat it. The earlier AArch64 Test 4 run covered eight profiles of a single algorithm with 12 inputs each.

[Methodology](docs/BENCHMARKS.md) · [Measured results](docs/RESULTS.md) · [Raw samples](benchmarks/results/v0.ag.json) · [v1.0b release notes](docs/releases/v1.0b.md)

## License

Epoxite is released under the GNU General Public License, version 3 only (`GPL-3.0-only`). See [LICENSE](LICENSE). Attribution and notices accompanying earlier source or third-party components are retained where applicable.
