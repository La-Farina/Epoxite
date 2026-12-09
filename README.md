# Epoxite

Epoxite is a terminal binary inspector and editable Rust recovery tool. Open an executable to browse machine code, recovered Rust and files side by side. Use the same binary from a shell to inspect a file, dump source or export a Cargo project.

**v0.ag** was tested on AArch64 Gentoo Linux. For one byte-summary program built from C, C++, Rust and Go, each debug and release-stripped executable exported runnable Rust. A separate command combined those eight inputs into one standalone Rust program. Whole-program recovery in this release uses recognizers for specific compiled layouts. A different compiler, program or optimization can produce a partial export.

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

## Choose an output

| Goal | Command |
| --- | --- |
| Identify a binary and inspect the function list | `epoxite ./program --inspect` |
| Browse and edit the recovered source | `epoxite ./program` |
| Write the generated Rust to stdout | `epoxite ./program --dump-rust > recovered.rs` |
| Generate a Cargo project | `epoxite ./program --export recovered-project` |
| Combine matching Test 4 binaries | `epoxite --merge-rust path/to/c/test4 path/to/go/test4 -o merged.rs` |
| See the merge options | `epoxite --merge-rust --help` |

An export can contain a library alone. When the analyzer recognizes the program entry point, it can also emit a runnable main. A single-binary dump can therefore be a module. The Test 4 merger emits a standalone main.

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

## Benchmarks

The AArch64 Test 4 run passed **8 of 8 binary profiles**, with **12 of 12 inputs per recovered executable**. This measures a single algorithm across compiler layouts. Independent-program coverage needs separate benchmarks. The performance report lists the release machine's actual median dump and merge times, merged-program throughput and executable size.

[Benchmark methodology and reproduction](docs/BENCHMARKS.md) · [Measured results](docs/RESULTS.md) · [Raw samples](benchmarks/results/v0.ag.json)

## License

Epoxite is released under the GNU General Public License, version 3 only (`GPL-3.0-only`). See [LICENSE](LICENSE). Attribution and notices accompanying earlier source or third-party components are retained where applicable.
