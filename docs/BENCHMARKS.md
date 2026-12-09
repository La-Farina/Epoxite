# Benchmark methodology

## Behavioral comparisons

Test 4 implements the same streaming byte-summary task in C, C++, Rust and Go. Each language contributes one debug executable and one optimized, stripped executable. The runner compiles each program, exports it through Epoxite, builds the recovered Cargo project offline and sends the same bytes to the original and the recovered program. A Python oracle computes the expected stdout. Successful cases require exit status zero, exact stdout and empty stderr.

The 12 inputs cover empty input, NUL, 0xff, CRLF text, repeated bytes, alternating bytes, the full byte range in both orders, histogram boundaries, a run crossing a buffer boundary, deterministic noise and a 65,537-byte run. The same 12 cases are reused across profiles. In the original Gentoo validation, the default merged program matched every original. Additional upgrade checks covered changed constants and selected error paths, including Go output to /dev/full.

## Reproduce

Run on AArch64 Linux with Python 3.9+, C and C++ compilers, a Go compiler, Rust, Cargo and GNU strip. Build Epoxite in release mode. From the repository root:

```sh
python3 benchmarks/test4/run.py --epoxite "$PWD/target/release/epoxite"
```

The runner prints the new results directory. To measure that matrix, substitute the printed directory below:

```sh
python3 benchmarks/measure.py --epoxite target/release/epoxite \
  --run benchmarks/test4/results/run-EXAMPLE \
  --repetitions 5 --output /tmp/epoxite-results.json
```

The four fixture sources and runner are in benchmarks/test4. A rebuild with a different compiler, different flags or different embedded data may fall outside the recognized layouts. The release report records input hashes and uses the original validated Gentoo executables.

## Performance measurements

Each timed operation runs in a fresh process. One unrecorded warm-up precedes five measured invocations by default. Wall time uses a monotonic high-resolution clock. The report retains every sample and uses the median. Timings include process startup, file reads and Python analyzer startup where applicable. Standard output is discarded for timed dump and merge runs. Validation, Rust compilation and oracle calculation happen outside the timed regions.

* **Dump latency** measures one complete single-binary Rust dump separately for each profile.
* **Merge latency** measures recovery from the eight binaries together.
* **Merged execution throughput** measures the optimized standalone Rust executable consuming exactly 4 MiB of deterministic bytes via a pipe. It includes process and pipe costs. This metric describes generated-program execution.
* **Executable size** measures the release Epoxite file in bytes. Installed toolchains and interpreter sizes are separate.

Run under comparable thermal, power and background-load conditions for comparisons. The runner leaves filesystem caches managed by the host. A single machine and fixture family give no estimate of universal recovery accuracy.
