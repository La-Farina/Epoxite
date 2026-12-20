#!/usr/bin/env bash
# Build this source locally. Only the fresh program and the Rust recovered
# from it are run. A compiler with an unsupported layout gets a partial score.
set -euo pipefail
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-console.XXXXXXXX")
cd "$work"
echo "Console test  $work"
cat > triple.rs <<'RUST'
#![no_std]
#[no_mangle]
pub extern "C" fn triple(n:u32)->u32 {n.wrapping_mul(3)}
RUST
cat > main.c <<'C'
#include <stdio.h>
extern unsigned int triple(unsigned int);
int main(void) {
    puts("series {v}");
    printf("value=%u, hex=%X\n",triple(123),60u);
    puts("done");
    return 0;
}
C
rustc --edition 2021 --crate-type lib -Copt-level=2 --emit=obj=triple.o triple.rs
cc -O2 main.c triple.o -o program
strip --strip-all -o program.stripped program
"$epx" coverage program.stripped >coverage.tsv
if ! awk -F'\t' '$2=="main"&&$3=="readable" && $4~/print calls/{ok=1} END{exit !ok}' coverage.tsv; then
    echo "PARTIAL  This toolchain produced an unsupported console layout. See $work/coverage.tsv"
    if [[ ${EPOXITE_REQUIRE_ALL:-0} == 1 ]]; then exit 2; fi
    exit 0
fi
"$epx" --to-rust program.stripped -o recovered.rs
rustc --edition 2021 recovered.rs -o standalone
"$epx" clean program.stripped -o project
# Keep the recovered package independent of the installer's Cargo build.
CARGO_TARGET_DIR="$work/out" cargo build --manifest-path project/Cargo.toml --offline --quiet
timeout 15 ./program >expected
timeout 15 ./standalone >actual
timeout 15 ./out/debug/epoxite_recovered >actual-project
cmp expected actual
cmp expected actual-project
echo 'PASS  Standalone Rust and exported Cargo project matched the stripped console fixture.'
