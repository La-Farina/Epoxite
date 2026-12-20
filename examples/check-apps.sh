#!/usr/bin/env bash
# Every executable run here is built in a private folder from the bundled example.
set -euo pipefail
export LC_ALL=C
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
data=$(realpath -- "$(dirname -- "$0")/../benchmarks/apps")
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-apps.XXXXXXXX")
echo "Stripped applications  $work"
passed=0
for app in length peek copy_byte; do
    mkdir "$work/$app"
    cd "$work/$app"
    cp "$data"/{fixture.rs,check.py} .
    rustc --edition=2021 --cfg "$app" -Copt-level=2 -Cpanic=abort -Cforce-unwind-tables=yes fixture.rs -o program
    strip --strip-all -o program.stripped program
    if ! "$epx" --function main --readable-only program.stripped >entry.rs 2>entry.log; then
        echo "PARTIAL  $app entry unresolved. See $PWD/entry.log"
        continue
    fi
    "$epx" --to-rust program.stripped -o recovered.rs
    rustc --edition=2021 recovered.rs -o recovered
    "$epx" clean program.stripped -o project
    CARGO_TARGET_DIR="$PWD/out" cargo build --manifest-path project/Cargo.toml --offline --quiet
    python3 check.py "$app"
    ((passed+=1))
done
echo "Stripped applications  $passed/3 passed"
if (( passed == 0 )) || [[ ${EPOXITE_REQUIRE_ALL:-0} == 1 && $passed != 3 ]]; then exit 1; fi
