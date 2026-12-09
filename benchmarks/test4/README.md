# Epoxite Test 4

Can the installed Epoxite turn a fresh native executable back into a **runnable Rust program**? Test 4 builds one program in four languages, using both a debug build and an optimized, stripped build. Each program reads arbitrary bytes from stdin until EOF. It prints the byte count, number of equal-byte runs, longest run, a wrapping 32-bit rotate/add hash, and eight histogram counts.

## Run on Gentoo

From the extracted test4 directory:

```bash
python3 run.py
```

Tools: Python 3.8+, Epoxite (the existing `epoxite` on PATH), Cargo, rustc, a C compiler, a C++17 compiler, Go 1.18+ and GNU strip. All test sources use their language's standard library. The runner requests offline Go and Cargo builds. Go's first debug build can take longer while it builds the runtime. Use `--timeout 600` to allow ten minutes per build or export. Use `--languages go` or `--profiles debug` for a smaller run.

## Reading the result

- **PASS** means Epoxite exported a Cargo project, Cargo built one executable, and that executable returned zero with matching stdout and empty stderr on all twelve cases.
- **library only** means the exported Rust compiled as a library. Inspect its source and analysis reports for partial recovery.
- **output mismatch** means the recovered executable ran through the test harness and one or more cases failed. Check the per-case .out, .err and .status files.
- Missing tools, timeouts, build errors and export errors have their own statuses. An original must first pass an independent Python oracle before it is sent to Epoxite.

Each run gets its own results/run-* folder. It contains summary.json, the original binaries, compiler logs, exported projects, test inputs, expected output and per-case results. The command exits nonzero whenever a requested configuration fails to pass. Use `python3 run.py --originals-only` to verify the compilers and workload separately.

The cases exercise empty input, signed-byte boundaries, embedded zeroes, every byte value, order changes, long runs, deterministic noise and reads across buffer boundaries. The Rust input is a native binary just like the other three. Only that binary's path is supplied to Epoxite. The runner adds no replacement main to exported projects. Passing measures observable behavior for these cases; it cannot establish equivalence for every possible input.
