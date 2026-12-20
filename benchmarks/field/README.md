# Stripped Rust challenge

Run `bash examples/check-challenge.sh` from the repository root with `EPOXITE_BIN` pointing to the new executable. The default optimization level is 2. A single argument selects `1`, `2`, `3`, `s` or `z`. Each run has its own directory in `~/Downloads`.

The fixture contains 121 targets covering numeric operations, control flow, checked values, strings, vectors, searches, slice reductions and recursion. It includes cases that Epoxite cannot currently lift. The workload is separate from the 21-function regression suite. It is a development benchmark, not a blind evaluation.

1. Compile `fixture.rs` with unwind tables, retain all target symbols for scoring and remove symbols from a second copy.
2. Run `clean --all` on the stripped copy and compile the resulting Rust library. The decompiler receives the stripped binary alone.
3. Match addresses to the original symbols. Ask rustc to check every candidate against the type in `cases.tsv`.
4. Compile `compare.rs` with the compatible candidates. Compare the newly compiled reference functions to generated Rust using boundary values, deterministic samples, empty slices and early and late matches.
5. Inspect `scores.tsv`. Each requested function gets one row. Missing or incompatible candidates receive zero comparisons. A mismatch or panic is marked `wrong` and fails the run. Build errors and timeouts also fail the run.

## Linux x86_64 reference run

rustc 1.85.1, LLVM 19.1.7, opt-level 2. For the 1.2a baseline, the driver used `clean` because that version had no `--all` switch.

| Build | Passed | Missing | Incompatible | Wrong | Matched comparisons |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1.2a ARM64 revision 2 | 65 | 49 | 7 | 0 | 84,560 |
| 1.2b | 81 | 33 | 7 | 0 | 104,392 |
| [1.2c](../../docs/releases/v1.2c.md) | 108 | 12 | 1 | 0 | 146,571 |
| [1.2d](../../docs/releases/v1.2d.md) | 109 | 12 | 0 | 0 | 149,937 |

Counts apply only to the fixture and toolchain shown. Each target has its own input set. A matching result on these samples does not establish equivalence for all inputs.

## Saved challenges

Run `bash examples/recheck-challenge.sh` from the repository root to type-check previous exports afresh from their stripped inputs. Pass one or more challenge directories to limit the check. The new report uses `matched` for a compatible signature. Only fresh behavior checks use `pass`. See the [AArch64 comparison and compiler settings](../../docs/releases/v1.2d.md#reference-runs).
