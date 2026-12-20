#!/usr/bin/env bash
# Score the included sources only. No user-supplied executable is run.
set -euo pipefail
export LC_ALL=C
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
data=$(realpath -- "$(dirname -- "$0")/../benchmarks/field")
level=${1:-2}
case $level in 1|2|3|s|z) ;; *) echo 'Use 1, 2, 3, s or z' >&2; exit 1 ;; esac
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-challenge.XXXXXXXX")
cd "$work"
echo "Challenge folder  $work"
cp -- "$data"/{fixture.rs,compare.rs,cases.tsv} .
rustc -Vv >compiler.txt
printf "%s\n" "$level" >opt-level.txt
echo "Challenge at opt-level=$level  $(rustc --version)"
link=()
while IFS=$'\t' read -r name _; do link+=("-Clink-arg=-Wl,--undefined=$name"); done <cases.tsv
rustc --edition=2021 -Copt-level="$level" -Cpanic=abort -Coverflow-checks=no \
    -Cforce-unwind-tables=yes "${link[@]}" fixture.rs -o program
strip --strip-all -o program.stripped program
"$epx" clean --all program.stripped -o project
rustc --edition=2021 --crate-name recovered --crate-type=rlib -Coverflow-checks=no -Awarnings \
    project/src/lib.rs -o librecovered.rlib
# Symbols are used only for scoring, after recovery has finished.
"$epx" functions program > original.tsv
printf 'name\tcategory\taddress\ttranslation\tstatus\tcomparisons\n' >scores.tsv
: >probe.rs
: >candidates.tsv
while IFS=$'\t' read -r name family sig group; do
    addr=$(awk -v k="$name" '$3==k {print $1;exit}' original.tsv)
    [[ $addr =~ ^0x[0-9a-fA-F]+$ ]] || { echo "Missing reference symbol $name" >&2; exit 1; }
    id=$(awk -v k="$addr" '$1==k {print $3;exit}' project/analysis/names.tsv)
    if [[ ! $id =~ ^[[:alpha:]_][[:alnum:]_]*$ ]]; then
        printf '%s\t%s\t%s\t-\tmissing\t0\n' "$name" "$family" "$addr" >>scores.tsv
        continue
    fi
    printf 'const _: %s = recovered::%s;\n' "$sig" "$id" >>probe.rs
    printf '%s\t%s\t%s\t%s\t%s\n' "$name" "$family" "$addr" "$id" "$group" >>candidates.tsv
done <cases.tsv
flags=(--edition=2021 -Awarnings --extern recovered=librecovered.rlib)
: >incompatible
if ! rustc "${flags[@]}" --crate-type lib --emit=metadata --error-format=short probe.rs 2>probe.log; then
    awk -F: '/^probe.rs:[0-9]+:[0-9]+: error\[E0308\]/{print $2;next}
        /error/ && !/^error: aborting due/ {bad=1} END{exit bad}' probe.log >incompatible || { cat probe.log >&2; exit 1; }
    [[ -s incompatible ]] || { cat probe.log >&2; exit 1; }
fi
printf '{\n' >selected.rs
line=0
while IFS=$'\t' read -r name family addr id group; do
    ((line+=1))
    if grep -Fxq "$line" incompatible; then
        printf '%s\t%s\t%s\t%s\tincompatible\t0\n' "$name" "$family" "$addr" "$id" >>scores.tsv
        continue
    fi
    case "$group" in pairs|signed) args=x,y ;; none) args='' ;; *) args=x ;; esac
    printf 'compare!("%s\\t%s\\t%s\\t%s", %s, %s, %s, %s);\n' "$name" "$family" "$addr" "$id" "$group" "$name" "$id" "$args" >>selected.rs
done <candidates.tsv
printf '}\n' >>selected.rs
rustc "${flags[@]}" -Coverflow-checks=no compare.rs -o compare
timeout 60 ./compare >>scores.tsv
echo "Report  $work/scores.tsv"
echo "Optimization  $level"
awk -F'\t' -v total="${#link[@]}" -v strict="${EPOXITE_REQUIRE_ALL:-0}" '
    NR>1{n[$5]++;checks+=$6; if ($5=="wrong") print "WRONG " $1 " " $3}
    END {
        printf "Challenge  %d/%d passed, %d missing, %d incompatible, %d wrong, %d matched comparisons\n",n["pass"],total,n["missing"],n["incompatible"],n["wrong"],checks
        if (NR!=total+1 || n["wrong"] || !n["pass"] || (strict==1 && n["pass"]!=total)) exit 1
    }' scores.tsv
