#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
data=$(realpath -- "$(dirname -- "$0")/../benchmarks/frontier")
level=${1:-2}
case $level in 1|2|3|s|z) ;; *) echo 'Use 1, 2, 3, s or z' >&2; exit 1 ;; esac
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-frontier.XXXXXXXX")
cd "$work"
seed=${EPOXITE_SEED:-$(python3 -c 'import secrets;print(secrets.randbits(48))')}
echo "Frontier at opt-level=$level  seed $seed  $work"
cp -- "$data"/{generate.py,compare.rs,score.py} .
printf '%s\n' "$seed" >seed.txt
python3 generate.py "$seed"
rustc -Vv >compiler.txt
printf "%s\n" "$level" >opt-level.txt
link=()
while IFS=$'\t' read -r name _; do link+=("-Clink-arg=-Wl,--undefined=$name"); done <cases.tsv
rustc --edition=2021 -Copt-level="$level" -Cpanic=abort -Coverflow-checks=no \
    -Cforce-unwind-tables=yes "${link[@]}" fixture.rs -o program
strip --strip-all -o program.stripped program
"$epx" clean --all program.stripped -o project
rustc --edition=2021 -Awarnings -Coverflow-checks=no --crate-name recovered --crate-type=rlib project/src/lib.rs -o librecovered.rlib
python3 score.py
if [[ ${EPOXITE_REQUIRE_ALL:-0} == 1 ]]; then
    awk -F'\t' 'NR>1 && $5!="pass"{exit 1}' scores.tsv
fi
