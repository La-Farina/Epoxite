#!/usr/bin/env bash
# Build a new example, recover it, and compare the two implementations.
# Running this script never requires the Epoxite checkout or a cross-compiler.
set -euo pipefail
die() { printf 'Epoxite test failed. %s\n' "$*" >&2; exit 1; }
for tool in cargo rustc cc mktemp awk diff; do
    command -v "$tool" >/dev/null || die "Missing $tool."
done
epx=${EPOXITE_BIN:-$(command -v epoxite || true)}
if [[ -x "$HOME/.local/bin/epoxite" && -z $epx ]]; then epx="$HOME/.local/bin/epoxite"; fi
[[ -n "$epx" ]] || die 'Install Epoxite 1.3a first.'
if [[ $("$epx" --version) != 'Epoxite 1.3a' && -x "$HOME/.local/bin/epoxite" ]]; then
    epx="$HOME/.local/bin/epoxite"
fi
"$epx" --version
[[ $("$epx" --version) == 'Epoxite 1.3a' ]] || die 'Set EPOXITE_BIN to your Epoxite 1.3a executable.'
"$epx" --help | grep -F -- '--readable-only' >/dev/null || die 'This build lacks --readable-only.'
case "$epx" in /*) ;; *) epx="$PWD/$epx" ;; esac
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-fibonacci.XXXXXXXX")
cd "$work"
printf 'Test folder  %s\n' "$work"
trap 'printf "Stopped at line %s. Test files remain in %s\n" "$LINENO" "$work" >&2' ERR

# Export a stable name and prevent inlining. A tiny C launcher keeps the ELF
# small and avoids pulling the entire Rust standard library into the input.
cat > original.rs <<'RUST'
#![no_std]
#[no_mangle]
#[inline(never)]
pub extern "C" fn fibonacci(n: u32) -> u32 {
    let (mut a, mut b) = (0u32, 1u32);
    for _ in 0..n {
        (a, b) = (b, a.wrapping_add(b));
    }
    a
}
RUST
cat > launcher.c <<'C'
#include <inttypes.h>
#include <stdio.h>
extern uint32_t fibonacci(uint32_t n);
int main(void) {
    for (uint32_t n = 0; n <= 100; ++n)
        printf("%" PRIu32 " %" PRIu32 "\n", n, fibonacci(n));
    return 0;
}
C
echo 'Building a native program containing the Rust fibonacci function...'
rustc --edition=2021 --crate-type=lib --emit=obj -C opt-level=3 -C panic=abort original.rs -o original.o
cc -O2 launcher.c original.o -o program
./program > expected.txt
grep -qx '10 55' expected.txt || die 'The original did not produce fibonacci(10) = 55.'

echo 'Checking coverage...'
"$epx" coverage ./program > coverage.tsv
cat coverage.tsv
awk -F '\t' '$2=="fibonacci"{seen=1} END{exit !seen}' coverage.tsv ||
    die 'No fibonacci symbol found. Check whether your linker stripped the executable.'
echo 'Recovering the function and compiling the generated Rust...'
"$epx" --function fibonacci ./program > generated.tmp
test -s generated.tmp
grep -q 'pub fn fibonacci(n: u32) -> u32' generated.tmp || die 'This compiler emitted another loop form. Check coverage.tsv for details.'
cat generated.tmp
mv generated.tmp fibonacci.rs
cat > compare.rs <<'RUST'
include!("fibonacci.rs");
fn main() {
    for n in 0u64..=100 {
        let got = fibonacci(n as u32);
        println!("{} {}", n, got as u32);
    }
}
RUST
rustc --edition=2021 compare.rs -o translated
./translated > actual.txt
diff -u expected.txt actual.txt
echo 'PASS  All 101 Fibonacci results matched, including 32-bit wraparound.'
launcher=0
if awk -F '\t' '$2=="main" && $3=="readable" && $4~/^counted loop, / {ok=1} END{exit !ok}' coverage.tsv; then
    echo 'Checking the recovered printing loop...'
    "$epx" --function main ./program > launcher.rs
    "$epx" --to-rust ./program -o program.rs
    rustc --edition=2021 program.rs -o reconstructed
    ./reconstructed > main-output.txt
    diff -u expected.txt main-output.txt
    echo 'PASS  Recovered main printed the same 101 lines as the native executable.'
    printf 'Standalone Rust  %s/program.rs\n' "$work"
    launcher=1
else
    echo 'SKIP  Could not recover this compiler’s version of main. The function check above is separate.'
    if command -v objdump >/dev/null; then
        objdump -d --disassemble=main ./program > main.asm 2>/dev/null && cat main.asm || true
    fi
fi
echo 'Exporting and checking the Cargo project...'
"$epx" decompile ./program -o recovered
"$epx" verify recovered
echo 'PASS  Exported Cargo project checked.'
if ((launcher)); then
    [[ -s recovered/src/main.rs ]] || die 'The recovered entry point is missing from the project.'
    cargo run --quiet --offline --manifest-path recovered/Cargo.toml > cargo-output.txt
    diff -u expected.txt cargo-output.txt
    echo 'PASS  The exported Cargo project also reproduced all 101 lines.'
fi
printf 'To open this same test in Epoxite, run\n  %q %q\n' "$epx" "$work/program"
printf 'Generated Rust  %s/fibonacci.rs\n' "$work"
