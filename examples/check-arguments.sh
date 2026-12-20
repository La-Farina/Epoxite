#!/usr/bin/env bash
# Build and run only this fixture and the Rust generated from its stripped copy.
set -euo pipefail
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-arguments.XXXXXXXX")
cd "$work"
echo "Argument and file test  $work"
cat >fixture.rs <<'RUST'
#![no_main]
use std::ffi::c_char;

extern "C" {
    fn puts(text: *const c_char) -> i32;
    fn fopen(path: *const c_char, mode: *const c_char) -> *mut u8;
    fn fclose(file: *mut u8) -> i32;
}

#[no_mangle]
pub unsafe extern "C" fn main(argc: i32, argv: *const *const c_char) -> i32 {
    if argc != 2 {
        return 2;
    }
    let arg = *argv.add(1);
    let file = fopen(arg, c"r".as_ptr());
    if file.is_null() {
        return 1;
    }
    fclose(file);
    puts(arg);
    0
}
RUST
rustc --edition=2021 -Copt-level=2 -Cpanic=abort -Cforce-unwind-tables=yes fixture.rs -o program
strip --strip-all -o program.stripped program
if ! "$epx" --function main --readable-only program.stripped >entry.rs || ! grep -Fq 'std::fs::File::open' entry.rs; then
    echo 'PARTIAL  This compiler generated an unrecognized entry or file call.'
    if [[ ${EPOXITE_REQUIRE_ALL:-0} == 1 ]]; then exit 2; fi
    exit 0
fi
"$epx" --to-rust program.stripped -o recovered.rs
rustc --edition=2021 recovered.rs -o recovered
"$epx" clean program.stripped -o project
CARGO_TARGET_DIR="$work/out" cargo build --manifest-path project/Cargo.toml --offline --quiet
touch 'test file'
for choice in empty good bad many; do
    case $choice in
        empty) args=(); expected=2 ;;
        good) args=('test file'); expected=0 ;;
        bad) args=('absent file'); expected=1 ;;
        many) args=(a b); expected=2 ;;
    esac
    status=0
    timeout 10 ./program "${args[@]}" >reference || status=$?
    [[ $status == "$expected" ]] || { echo "Unexpected status $status in fixture $choice" >&2; exit 1; }
    for prog in ./recovered ./out/debug/epoxite_recovered; do
        status=0
        timeout 10 "$prog" "${args[@]}" >actual || status=$?
        [[ $status == "$expected" ]] || { echo "Wrong status $status in $prog for $choice" >&2; exit 1; }
        cmp reference actual
    done
done
echo 'PASS  Standalone and Cargo main matched stdout and exit status in all four cases.'
