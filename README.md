# Epoxite

**Inspect a binary, follow a function into Rust, and edit the result in your terminal.**

[Release v1.0b](https://github.com/La-Farina/Epoxite/releases/tag/v1.0b) · [Changes](docs/releases/v1.0b.md) · [Commands](#command-reference) · [Keyboard controls](#terminal-controls) · [Benchmarks](#benchmarks) · [GPL-3.0-only](LICENSE)

Epoxite is a keyboard-first binary inspector and experimental Rust decompiler with no third-party Rust crates. It reconstructs supported machine-code patterns as editable Rust. Names, types and structure can differ from the original source.

| 1 · Binary | 2 · Rust | 3 · Files |
| --- | --- | --- |
| Read offsets, bits and hex. Press `v` for assembly or a hex fallback. | Edit generated code, compare changes and bookmark lines. | Browse files, search folder contents and open saved work. |

**New in v1.0b** — Open a raw file or paste bytes, switch between functions, and export a Cargo project. The terminal and midnight themes inherit the terminal background. Thin white borders outline inactive panes and a heavier white frame marks the focused pane.

## Install

Use a Unix terminal with a recent stable Rust toolchain, Cargo and `stty`. The repository includes example inputs, so you can try Epoxite immediately after building.

```sh
git clone --branch v1.0b https://github.com/La-Farina/Epoxite.git
cd Epoxite
sh install.sh
export PATH="$HOME/.local/bin:$PATH"
epoxite --version
epoxite examples/add.o
```

The installer tests the project, builds an optimized executable and installs it at `~/.local/bin/epoxite`. To build without installing, run `cargo test --locked --offline` and `cargo build --release --locked --offline`.

Use `epoxite doctor` to check your environment. Assembly display can use GNU objdump or LLVM objdump. ELF dependency listing uses readelf. Formatting uses rustfmt. Some recovery passes use Python 3, including multi-binary recovery.

## First session

1. Run `epoxite` to open the launcher, or pass an input path directly. The loading screen shows analysis progress.
2. Press `Ctrl+P`, type `functions`, then press Enter. Choose a function and press Enter again. Navigation uses generated names, so some functions have no matching Rust definition.
3. Press `2`, then `w` to edit Rust. Press Esc to return to normal mode, then `s` to save. Save before switching files.
4. Open the saved directory with `epoxite open DIR` to resume work. Opening the original binary regenerates Rust. If the generated code differs from an existing saved library, Epoxite chooses a separate output directory.

## Machine code

These examples describe the same addition on two architectures. The first opens the editor. The second prints Rust.

```sh
epoxite --raw aarch64 --hex '00 00 01 0b c0 03 5f d6'
epoxite --raw x86_64 --bits '10001001 11111000 00000001 11110000 11000011' --dump-rust
```

```rust
pub fn raw_entry(a: i32, b: i32) -> i32 {
    (a).wrapping_add(b)
}
```

Use byte order as stored in the file. The launcher and command palette also accept **Paste hex** and **Paste bits**. Hex text uses two digits per byte. Bit text uses eight. Spaces and commas are optional between bytes. Use a file for long inputs.

| Input | What to expect |
| --- | --- |
| ELF | Function discovery and partial Rust recovery, primarily AArch64 and x86-64. |
| PE and Mach-O | Limited header inspection. |
| `.bin`, `.raw` | Headerless code treated as one function. Use `--raw ARCH` to override a guess. |
| `.hex`, `.bits` | Plain byte text decoded before analysis. |
| Rust or text file | Open the file directly in the editor. |

Raw CPU guesses rely on return-byte patterns and can be wrong. If the pattern is ambiguous, choose an architecture in the editor or specify it explicitly in scripts. The input reader is capped at 32 MiB. For encoded files, the limit applies to text before decoding.

### Long arithmetic functions

The general raw recovery limit is 4,096 bytes. A separate path supports longer little-endian AArch64 functions that update W0 with unshifted ADD, SUB and EOR operations and end in RET. It accepts W0–W7 register operands and 12-bit ADD or SUB immediates. It validates every instruction and requires at least 16 operations.

Through 512 operations, this path emits individual Rust statements. Larger functions use a loop and a compact table with one token per operation. The generated `main` is a test harness for the recovered function. Most other recoveries are Rust libraries.

```sh
epoxite decompile examples/add.raw -o recovered-add
epoxite verify recovered-add
```

Choose a new directory for each export. `verify` runs offline Cargo type checking. It does not establish behavioral equivalence. Review generated code before running it. Run Cargo only on trusted projects because build scripts and procedural macros can execute.

## Settings and saved work

Run `epoxite config` to create the default configuration if missing and print its path. Open **Settings** in the launcher to edit it. Restart to apply saved changes. The default path is `~/.config/epoxite/config.toml`, honoring `XDG_CONFIG_HOME`.

- Choose `terminal`, `midnight` or `paper`. The paper theme uses a light background and dark borders.
- Set assembly and explorer widths with percentages. The Rust pane takes the remaining space. At 52–81 columns, binary and Rust share the screen and `3` opens Files. Smaller terminals show the focused pane.
- Configure mouse input, line numbers, indentation, cache use and shortcut aliases.
- Saved binary projects keep local paths, navigation state and optional analysis caches under `.epoxite/`. Saving pasted input stores a copy there. Keep private inputs and workspace metadata out of public commits.

## Command reference

Prefix each row beginning with `FILE` with `epoxite` and substitute your input path. Function addresses accept decimal or hexadecimal with a `0x` prefix. For example, `epoxite ./program --cfg 0x880` prints the control-flow graph for that function.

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
| `epoxite --merge-rust --help` | List merge options. Use -o or --output NEW.rs to create a file and --io rust, c, cpp or go to select the I/O convention. |
| `FILE -o DIR, FILE --output DIR` | Choose the recovery workspace for the interactive editor. |
| `FILE --raw ARCH` | Treat FILE as machine code (x86_64 or aarch64 for recovery, x86 for inspection). |
| `FILE --base ADDRESS` | Raw binary load address (hex 0x... or decimal). |
| `FILE --inspect` | Print detected format, architecture and function count. |
| `FILE --dump-rust` | Print readable Rust only. |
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

To read generated code immediately, use `epoxite ./program --dump-rust | less`. To compile a recognized standalone stage, run the following in a directory with a fresh output path.

```sh
epoxite --to-rust ./program -o recovered.rs
rustc --edition 2021 -O recovered.rs -o recovered
./recovered < input.bin
```

## What multi-binary recovery does

The merger reads each executable and recognizes the byte-update algorithm. It normalizes equivalent representations of the initial previous byte, hash seed, wrapping increment and rotation. For example, rotating a 32-bit word right by 27 gives the same value as rotating it left by 5. All inputs must agree on the recovered parameters. A changed hash increment or unsupported layout rejects the merge. Output order is independent of the order of the input binaries. The output path must be new.

The generated program reads stdin in chunks, counts bytes in eight bins, counts equal-byte runs and tracks the longest run. It updates a wrapping 32-bit hash for each byte. Rust I/O is the default. The merger also accepts `--io c`, `--io cpp` and `--io go` to select the corresponding I/O convention. Error behavior can differ across the original runtimes.

```sh
rustc --edition 2021 -O examples/test4_merged.rs -o /tmp/epoxite-example
printf aaabb | /tmp/epoxite-example
# 5 2 3 6bbb550e 0 0 0 5 0 0 0 0
```

Here, five input bytes produce two runs of lengths three and two. Both letters fall in the fourth bin (byte values 96 through 127).

## Inspect an AArch64 function

Use the addresses from your own `--inspect` output. On supported instructions, `--path-bounds ADDRESS` reports byte ranges relative to the entry stack pointer. `--stack-map ADDRESS` groups stack bytes by the instructions that may read or write them. SIMD/FP loads and stores can appear alongside scalar accesses. A mapped image load can include its read-only bytes. Ranges have exclusive upper endpoints. Stack-frame containment alone does not establish a Rust array length, initialization or aliasing guarantee.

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

Earlier measurements are retained for reproducibility. The [v1.0a Finale report](docs/releases/v1.0a.md) covers the five-stage benchmark with 14 cases. See the [Finale runner](benchmarks/finale/README.md) to repeat it.

The AArch64 Test 4 run passed **8 of 8 binary profiles**, with **12 of 12 inputs per recovered executable**. This measures a single algorithm across compiler layouts. Independent-program coverage needs separate benchmarks. The performance report lists the release machine's actual median dump and merge times, merged-program throughput and executable size.

[Benchmark methodology and reproduction](docs/BENCHMARKS.md) · [Measured results](docs/RESULTS.md) · [Raw samples](benchmarks/results/v0.ag.json)

## License

Epoxite is released under the GNU General Public License, version 3 only (`GPL-3.0-only`). See [LICENSE](LICENSE). Attribution and notices accompanying earlier source or third-party components are retained where applicable.
