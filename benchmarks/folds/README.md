# Stripped x86_64 folds

Run `bash examples/check-v13b.sh` from the repository root. Set `EPOXITE_BIN` to select a local build. The test treats all ELF files as data. They lack startup code and must never be launched as programs. Any supported Linux host can compile the generated Rust for the comparison.

The first three inputs contain eight functions from [folds.rs](folds.rs). They exercise masked bytes, word arithmetic, multiplication and overflow. The three optimization levels give 24 translations. Each runs with pseudorandom, zero and all-ones inputs, five starting offsets and 112 lengths from zero through 4,097. The test also checks automatic and explicit pairings across two different builds. The address map in `cases.tsv` belongs to the test harness. The decompiler sees only the stripped files.

## Rebuilding the samples

The checked-in inputs were generated with upstream Rust 1.98.1 for x86_64 Linux and GNU binutils. To inspect fresh builds without replacing the test files, run this from `benchmarks/folds` on x86_64 Linux.

```bash
out=$(mktemp -d)
for opt in 1 2 s; do
    rustc --edition=2021 --crate-type=lib --emit=obj -C opt-level="$opt" \
        -Cforce-unwind-tables=yes -Cpanic=abort folds.rs -o "$out/kernels.o"
    ld --build-id=none --eh-frame-hdr -e sum_bias -o "$out/kernels" "$out/kernels.o"
    strip --strip-all -o "$out/level-$opt.elf" "$out/kernels"
    chmod 644 "$out/level-$opt.elf"
    nm -n --defined-only "$out/kernels" |
        awk -v o="$opt" '$2=="T"{sub(/^0+/,"",$1);print o"\t0x"$1"\t"$3}' >> "$out/cases.tsv"
done
echo "$out"
```

Different compilers can change instructions and addresses. Keep the fixtures, their address map and the decoder mutation tests in sync.

## Counting bytes on two architectures

The [counting samples](counts.rs) use a byte supplied at run time, a tab, a newline and a value above 127. The harness tests each dynamic counter against all 256 byte values across three offsets and 80 lengths. Including the fixed predicates gives 248,640 comparisons. It then uses `epoxite diff` to pair the four optimized AArch64 functions with their x86_64 counterparts.

To regenerate these inputs, use the same Rust version, with the Linux GNU targets and their respective GNU binutils installed. This writes to a new directory.

```bash
out=$(mktemp -d)
for variant in aarch64-1 aarch64-2 x86_64-s x86_64-2; do
    arch=${variant%-*}
    opt=${variant#*-}
    tools="$arch-linux-gnu-"
    rustc --edition=2021 --target="$arch-unknown-linux-gnu" --crate-type=lib \
        -Copt-level="$opt" -Cpanic=abort -Cforce-unwind-tables=yes \
        --emit=obj counts.rs -o "$out/count.o"
    "${tools}ld" --build-id=none --eh-frame-hdr -e tabs -o "$out/count" "$out/count.o"
    "${tools}strip" -o "$out/count-$variant.elf" "$out/count"
    chmod 644 "$out/count-$variant.elf"
    "${tools}nm" -n --defined-only "$out/count" |
        awk -v d="$variant" '$2=="T"{sub(/^0+/,"",$1);print d"\t0x"$1"\t"$3}' >> "$out/counts.tsv"
done
echo "$out"
```
