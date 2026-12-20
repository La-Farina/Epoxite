#!/usr/bin/env bash
# Cross-architecture input bytes are only decoded. The harness compiles
# their recovered source and compares it with freshly compiled host Rust.
set -euo pipefail
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
root=$(realpath -- "$(dirname -- "$0")/..")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
cp "$root/benchmarks/field/fixture.rs" reference.rs
: >translated.rs
while IFS=$'\t' read -r arch name hex; do
    {
        echo "mod ${arch}_$name {"
        "$epx" --raw "$arch" --hex "$hex" --readable-only || { echo "Failed to recover $arch $name" >&2; exit 1; }
        echo '}'
    } >>translated.rs
done <"$root/examples/v12c.tsv"
cp "$root/benchmarks/v12c/compare.rs" compare.rs
rustc --edition 2021 -Awarnings compare.rs -o compare
./compare
