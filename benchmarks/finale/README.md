# Epoxite Finale — Route Dispatch

Build and recover a five-language transit dispatch application. From this directory run `python3 run.py` on your AArch64 Gentoo host. Keep Epoxite, Cargo, rustc, a C compiler, a C++17 compiler, Go and a JDK on PATH. The runner accepts --epoxite PATH or --originals-only. CC, CXX, GO, JAVAC and JAVA select alternate compilers or runtimes.

| Stage | Artifact | Work |
| --- | --- | --- |
| C | Optimized native executable | Verify CRC-8 packets and decode big-endian link updates |
| Python | CPython .pyc | Resolve revision order, deletions and ties by arrival |
| C++ | Optimized native executable | Find shortest paths using a priority queue |
| Java | JVM .class | Rank reachable stops, break ties and classify service bands |
| Go | Native executable | Aggregate the ranked stops and compute the report signature |

Python and Java are compiled to bytecode and run with their own interpreters for baseline checks. Epoxite receives the application bytecode itself. Native recovery and bytecode recovery are separate capabilities.

The benchmark compiles each original, runs 14 inputs against stage-specific oracles, and attempts --dump-rust and --export. It compiles each exported Cargo project offline in release mode. If export fails but a dump is available it tries rustc on that dump. A compiled Rust library alone does not count as a runnable conversion. Successful recovered executables must match the stage's stdout, stderr and status. Three additional tests check the decoder's malformed-frame status.

The final comparisons connect all five originals, then all five recovered Rust executables, passing each actual stdout to the next stdin. Both use the same test driver. No manually written Rust implementation or original executable fills a missing recovered stage. A complete passing recovered pipeline is required for exit code zero.

Cases cover empty and disconnected graphs, repeated and out-of-order revisions, withdrawals and revival, ties, cycles, shorter indirect routes, band boundaries, large costs, CRC errors and three seeded packet streams. The independent oracle uses polynomial division for CRC verification and all-pairs relaxation for shortest paths.

Each invocation prints a fresh results directory. Open summary.json there for per-stage scores and final pipeline results. Null means the complete pipeline could not run. Each stage directory has the compiled original, available Rust source (dump.out), export, command lines and diagnostic logs. Inspect cargo.out for JSON compiler diagnostics. The cases directory contains packets, expected intermediate text and expected final reports.

For example, the expected empty-network report is:

    served=0 offline=15 ranks=0 cost=0 bands=0,0,0 signature=811c9dc5
