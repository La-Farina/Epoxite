# Stripped 500-function survey

This suite measures how much readable Rust Epoxite can recover from a wider mix of operations than the 121-function challenge. The generator creates 500 distinct function bodies in 13 families. They are compositions of a smaller number of operations. Many functions share control flow. This is a development benchmark, and its score cannot estimate coverage on arbitrary programs.

Run from the Epoxite source directory with a recent Rust compiler, a Linux linker, Bash, GNU binutils, coreutils, awk and Python 3.

```bash
cargo build --release --locked --offline
export EPOXITE_BIN="$PWD/target/release/epoxite"
bash examples/check-survey.sh 2
EPOXITE_SEED=31 bash examples/check-survey.sh s
```

The optional integer seed from 0 to 10000 varies constants. Each run creates a fresh `~/Downloads/epoxite-survey.*` directory. Keep `fixture.rs`, `compiler.txt`, `opt-level.txt` and `scores.tsv` when comparing results. Different compiler versions, target features, optimization settings and linkers can change the instruction sequences and merge functions.

## How to read the score

1. Build `fixture.rs` with unwind tables, panic abort and overflow checks disabled. Preserve the target functions through linking, then remove symbols from a copy.
2. Run `epoxite clean --all` on the stripped copy and compile the generated library. Only after export does the scorer use `nm` on the original to associate addresses with test cases. The count of distinct addresses reveals merged functions.
3. Match the inferred names through `analysis/names.tsv`. Ask Rust to check the recovered signature against the expected function pointer type. A function without a readable translation is `missing`. A type mismatch is `incompatible`.
4. Compile a host harness from the original Rust and the recovered library. Compare outputs on generated inputs. Floating-point comparisons preserve the sign of zero and treat all NaNs alike. A mismatch or caught panic is `wrong`. An unexpected compiler error, timeout or wrong result fails the script. Set `EPOXITE_REQUIRE_ALL=1` to also fail on missing and incompatible targets.

The word, pair, test, maybe and fallback families cover scalar arithmetic, predicates and options. Single and double cover floating-point expressions. The remaining families exercise slice and array operations, filtered bytes, mapped vectors and collections. The `map` family uses iterator mapping. The `sets` family includes hash and tree containers.

## Reference runs for v1.2f

Rust 1.98.1 on Linux, seed 0. The AArch64 builds used a cross compiler and LLD. For both architectures, the recovered Rust and reference Rust were compiled and compared on x86_64. Each build had 500 distinct target addresses. These are development results on the same generator used to improve the decoder.

| Input | Optimization | Passed | Missing | Incompatible | Wrong | Comparisons |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| AArch64 | 1 | 499 | 1 | 0 | 0 | 621,250 |
| AArch64 | 2 | 499 | 1 | 0 | 0 | 621,250 |
| AArch64 | 3 | 499 | 1 | 0 | 0 | 621,250 |
| AArch64 | s | 499 | 1 | 0 | 0 | 621,250 |
| x86_64 | 2 | 405 | 94 | 1 | 0 | 601,180 |

An additional AArch64 level 2 run with seed 31 passed 499/500. In the remaining pair function, `x.wrapping_add(y).wrapping_sub(y)` reduces to `x`. An AArch64 `ret` alone does not establish a two-argument signature. On x86_64, several vector, slice and collection patterns are still missing.

## Reference runs for v1.2e

Rust 1.98.1 on Linux with seed 0. AArch64 inputs were cross-compiled with LLD. Comparisons for both input architectures ran on x86_64 using Rust source as the reference. Each input had 500 distinct target addresses.

| Input | Optimization | Passed | Missing | Incompatible | Wrong | Comparisons |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| AArch64 | 1 | 432 | 65 | 3 | 0 | 561,791 |
| AArch64 | 2 | 424 | 73 | 3 | 0 | 560,085 |
| AArch64 | 3 | 404 | 93 | 3 | 0 | 555,815 |
| AArch64 | s | 442 | 55 | 3 | 0 | 563,931 |
| x86_64 | 1 | 341 | 155 | 4 | 0 | 556,524 |
| x86_64 | 2 | 361 | 135 | 4 | 0 | 560,786 |
| x86_64 | 3 | 361 | 135 | 4 | 0 | 560,786 |
| x86_64 | s | 401 | 95 | 4 | 0 | 569,324 |

Only type-compatible recoveries enter the comparisons. The suite does not exercise every input, the original instruction stream on other CPUs, arbitrary application startup or all memory side effects. In v1.2e, all four `sets` targets were outside the readable coverage at level 2 on both input architectures.
