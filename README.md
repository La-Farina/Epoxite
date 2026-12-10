# Epoxite

Epoxite is a terminal binary inspector and editable Rust recovery tool. Open an executable to browse machine code, recovered Rust and files side by side. Use the same binary from a shell to inspect a file, dump source or export a Cargo project.

**v1.0a** adds standalone Rust recovery for the five-stage Finale route-dispatch benchmark. On Gentoo AArch64, the C, Python, C++, Java and Go stages compiled to five Rust executables whose intermediate and final outputs passed all 14 cases. Across five fresh generations per stage, the slowest observed run took **3.07 ms**, excluding compilation. Recognition depends on the compiled layout.

[Release changes and per-stage timings](docs/releases/v1.0a.md) · [Run the Finale benchmark](benchmarks/finale/README.md)

## Build and run

The release procedure uses Rust and Cargo, Python 3 and a Unix terminal. Python is used by several analysis passes, including multi-binary recovery. The published benchmark runner requires Python 3.9 or later.

```sh
cargo test --locked --offline
cargo build --locked --offline --release
./target/release/epoxite --help
./target/release/epoxite ./program --inspect
./target/release/epoxite ./program
```

To install the tested executable into a user-owned directory, run `install -Dm755 target/release/epoxite ~/.local/bin/epoxite` and ensure `~/.local/bin` is on PATH.

## Command reference

Prefix each row beginning with `FILE` with `epoxite` and substitute your input path. Function addresses accept decimal or hexadecimal with a `0x` prefix. For example, `epoxite ./program --cfg 0x880` prints the control-flow graph for that function.

| Command or arguments | What it does |
| --- | --- |
| `epoxite [FILE]` | Open the TUI with an executable, text file or directory. With no file it starts in the current directory. |
| `epoxite -h, epoxite --help` | Print usage and keyboard shortcuts. |
| `epoxite --to-rust FILE [-o NEW.rs]` | Write a standalone program when Epoxite recognizes a complete entry point. Defaults to FILE.rs and requires a new path. |
| `epoxite --merge-rust BIN BIN…` | Emit one program on stdout from at least two matching Test 4 executables. |
| `epoxite --merge-rust --help` | List merge options. Use -o or --output NEW.rs to create a file and --io rust, c, cpp or go to select the I/O convention. |
| `FILE -o DIR, FILE --output DIR` | Choose the recovery workspace for the interactive editor. |
| `FILE --raw ARCH` | Treat FILE as machine code (x86_64, x86, aarch64, ...). |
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
| Focus assembly, Rust, or explorer | 1, 2, 3 |
| Toggle a panel fullscreen | !, @, # |
| Move | h, j, k, l |
| Enter write mode / leave write mode | w / Esc |
| Save / quit | s / q |
| Search the current panel | / |
| Undo / redo | U / R |
| Create a file / directory in the explorer | n / N |
| Copy / paste | c / p |
| Move to trash / open trash | d / t |
| Search file contents in the explorer / leave search results | ? / Esc |
| Copy a selected path / restore a selected trash item | C / p in trash |
| Permanently delete a selected entry | D, then y to confirm |
| Open an entry / jump from assembly to recovered function | Enter |
| Previous or next assembly function | h / l or Left / Right |
| Page through a panel / jump to beginning or end | Page Up / Page Down, Home / End |
| Insert newline / four spaces in write mode | Enter / Tab |
| Remove text before or after the cursor in write mode | Backspace / Delete |
| Quit prompt | s saves and exits, d or q discards, Esc cancels |

## Benchmarks

The AArch64 Test 4 run passed **8 of 8 binary profiles**, with **12 of 12 inputs per recovered executable**. This measures a single algorithm across compiler layouts. Independent-program coverage needs separate benchmarks. The performance report lists the release machine's actual median dump and merge times, merged-program throughput and executable size.

[Benchmark methodology and reproduction](docs/BENCHMARKS.md) · [Measured results](docs/RESULTS.md) · [Raw samples](benchmarks/results/v0.ag.json)

## License

Epoxite is released under the GNU General Public License, version 3 only (`GPL-3.0-only`). See [LICENSE](LICENSE). Attribution and notices accompanying earlier source or third-party components are retained where applicable.
