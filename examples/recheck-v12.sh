#!/usr/bin/env bash
# Compare fresh exports of earlier benchmark files to the expected types.
# No programs, shell scripts or source files from the earlier run are invoked.
set -euo pipefail
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
run=$(realpath -- "${1:?Provide an Epoxite recovery benchmark directory}")
declare -a builds=()
if [[ -f $run/program.stripped ]]; then
    builds+=("$run")
else
    for level in O1 O2 O3 Os O0 Oz; do
        if [[ -f $run/$level/program.stripped ]]; then builds+=("$run/$level"); fi
    done
fi
if (( ${#builds[@]} == 0 )); then
    echo 'Expected program and program.stripped from a v1.2a benchmark run.' >&2
    exit 1
fi
mkdir -p "$HOME/Downloads"
out=$(mktemp -d "$HOME/Downloads/epoxite-recheck.XXXXXXXX")
echo "Fresh exports and diagnostics  $out"
targets=(series pair maybe checked valid first get msg words sum xor or_all and_all plusone record sparse rec fibrec switch le hashed)
total=0
verified=0
previous=0
fixed=0
for build in "${builds[@]}"; do
    [[ -f $build/program ]] || { echo "Missing $build/program" >&2; exit 1; }
    level=${build##*/}
    echo "Rechecking $build/program.stripped"
    mkdir -- "$out/$level"
    cd "$out/$level"
    "$epx" clean "$build/program.stripped" -o project
    "$epx" functions "$build/program" >original.tsv
    rustc --edition=2021 --crate-name recovered --crate-type lib --emit=metadata -Awarnings \
        project/src/lib.rs -o librecovered.rmeta
    : >signatures.rs
    : >missing.txt
    matched=0
    for f in "${targets[@]}"; do
        addr=$(awk -v key="$f" '$3==key {print $1;exit}' original.tsv)
        id=''
        if [[ $addr =~ ^0x[[:xdigit:]]+$ ]]; then
            id=$(awk -v key="$addr" '$1==key {print $3;exit}' project/analysis/names.tsv)
        fi
        if [[ ! $id =~ ^[a-zA-Z_][a-zA-Z_0-9]*$ ]]; then
            echo "Missing $f  ${addr:-no symbol}" | tee -a missing.txt
            continue
        fi
        case $f in
            series|pair|rec|fibrec|switch) sig='fn(u32) -> u32' ;;
            maybe|checked) sig='fn(u32) -> Option<u32>' ;;
            valid) sig='fn(u32) -> Result<u32, u32>' ;;
            first) sig='fn(&[u8]) -> Option<u8>' ;;
            get) sig='fn(&[u8], usize) -> Option<u8>' ;;
            msg) sig='fn() -> String' ;;
            words) sig='fn() -> Vec<u32>' ;;
            sum|xor|or_all|and_all|plusone) sig='fn(&[u32]) -> u32' ;;
            record)
                ty=$(awk -v key="$addr" '$1==key{print $2;exit}' project/analysis/fields.tsv)
                if [[ ! $ty =~ ^Record[0-9]*$ ]]; then
                    echo "Unsupported record layout  $addr" | tee -a missing.txt
                    continue
                fi
                sig="fn(&recovered::$ty) -> u32" ;;
            sparse) sig='fn(&[u32; 9]) -> u32' ;;
            le) sig='fn(&[u8]) -> bool' ;;
            hashed) sig='fn(&[u8]) -> u32' ;;
        esac
        printf 'const _: %s = recovered::%s; // %s\n' "$sig" "$id" "$f" >>signatures.rs
        matched=$((matched+1))
    done
    probe=(rustc --edition=2021 --crate-type lib --emit=metadata --extern recovered=librecovered.rmeta)
    if ! "${probe[@]}" signatures.rs 2>signatures.log; then
        while IFS= read -r line; do
            f=${line##* }
            printf '%s\n' "$line" >one.rs
            if ! "${probe[@]}" one.rs 2>"$f.log"; then
                grep -Eq '^error\[E(0308|0603|0425)\]' "$f.log" || { cat "$f.log" >&2; exit 1; }
                echo "Incompatible $f  see $out/$level/$f.log" | tee -a missing.txt
                matched=$((matched-1))
            fi
        done <signatures.rs
        if ! grep -q '^Incompatible' missing.txt; then cat signatures.log >&2; exit 1; fi
    fi
    if [[ -f $build/missing.txt ]]; then
        for f in "${targets[@]}"; do
            if grep -Eq "^Missing ${f}[[:space:]]" "$build/missing.txt"; then
                previous=$((previous+1))
                if grep -Eq "// $f$" signatures.rs && ! grep -Fq "Incompatible $f " missing.txt; then
                    fixed=$((fixed+1))
                fi
            fi
        done
    fi
    echo "$level  $matched of ${#targets[@]} benchmark signatures checked"
    if ((matched==0)); then echo 'No comparable functions in the earlier run.' >&2; exit 1; fi
    verified=$((verified+matched))
    total=$((total+${#targets[@]}))
done
echo "Saved builds  $verified of $total signatures matched. No old program was executed."
if ((previous)); then echo "Previously missing  $fixed of $previous now match their reference types."; fi
if ((verified!=total)); then
    echo 'PARTIAL  See missing.txt in each fresh export.'
    if [[ ${EPOXITE_REQUIRE_ALL:-0} == 1 ]]; then exit 2; fi
fi
