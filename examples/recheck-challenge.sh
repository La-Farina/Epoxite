#!/usr/bin/env bash
# Re-export saved benchmark binaries. Only the newly generated Rust is type
# checked. Never run or source anything from a previous benchmark directory.
set -euo pipefail
export LC_ALL=C
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
root=$(realpath -- "$(dirname -- "$0")/../benchmarks")
suite=challenge
if [[ ${1:-} == --survey ]]; then
    suite=survey
    shift
fi
mkdir -p "$HOME/Downloads"
if (( $# == 0 )); then
    for dir in "$HOME"/Downloads/epoxite-"$suite".*; do
        if [[ -f $dir/scores.tsv && -f $dir/program.stripped ]]; then set -- "$@" "$dir"; fi
    done
fi
if (( $# == 0 )); then echo "No previous $suite folders with scores.tsv and program.stripped found in Downloads."; exit 0; fi
out=$(mktemp -d "$HOME/Downloads/epoxite-$suite-recheck.XXXXXXXX")
printf 'Saved %s signatures  %s\n' "$suite" "$out"
if [[ $suite == survey ]]; then
    # The seed affects constants only. Use this distribution's generator
    # for the trusted function signatures, never old Rust or Python files.
    (cd "$out" && python3 -I "$root/survey/generate.py" 0)
    cases=$out/cases.tsv
else
    cases=$root/field/cases.tsv
fi
index=0
for dir in "$@"; do
    src=$(realpath -- "$dir")
    [[ -f $src/scores.tsv && -f $src/program.stripped ]] || { echo "Missing scores.tsv or program.stripped in $src" >&2; exit 2; }
    ((index+=1))
    (
        mkdir -- "$out/$index"
        cd "$out/$index"
        printf '%s\n' "$src" >source.txt
        printf '\n[%d] %s\n' "$index" "$src"
        "$epx" clean --all "$src/program.stripped" -o project
        rustc --edition=2021 --crate-name recovered --crate-type lib --emit=metadata -Awarnings project/src/lib.rs -o librecovered.rmeta
        # The old score sheet supplies only addresses and previous status.
        # All Rust types and probe names come from this distribution.
        : >probe.rs
        awk -F'\t' '
            BEGIN{OFS="\t"}
            FILENAME==ARGV[1] {
                if ($3~/^0x[0-9a-fA-F]+$/ && $5~/^(pass|missing|wrong|incompatible)$/) {
                    addr[$1]=$3;old[$1]=$5;seen[$1]++
                }
                next
            }
            FILENAME==ARGV[2] {id[$1]=$3;next}
            {
                if(seen[$1]!=1){print "Expected one previous score for " $1 >"/dev/stderr";exit 2}
                n=id[addr[$1]]
                if(n~/^[a-zA-Z_][a-zA-Z0-9_]*$/){
                    printf "const _: %s = recovered::%s;\n",$3,n >>"probe.rs"
                    line=++row
                } else {n="-";line=0}
                print $1,addr[$1],old[$1],n,line,$2
            }' "$src/scores.tsv" project/analysis/names.tsv "$cases" >map.tsv
        : >incompatible
        if ! rustc --edition=2021 -Awarnings --extern recovered=librecovered.rmeta --crate-type lib --emit=metadata --error-format=short probe.rs 2>probe.log; then
            awk -F: '/^probe.rs:[0-9]+:[0-9]+: error\[E0308\]/{print $2;next}
               /error/ && !/^error: aborting due/ {bad=1} END{exit bad}' probe.log >incompatible || { cat probe.log >&2; exit 1; }
            [[ -s incompatible ]] || { cat probe.log >&2; exit 1; }
        fi
        awk -F'\t' -v strict="${EPOXITE_REQUIRE_ALL:-0}" '
           BEGIN{OFS="\t"; print "name","address","previous","translation","signature" >"signatures.tsv"}
           FILENAME=="incompatible" {bad[$1]=1;next}
           {status=($5==0?"missing":($5 in bad?"incompatible":"matched")); n++
            print $1,$2,$3,$4,status >>"signatures.tsv"
            if($6=="sets"){sets++;if($3=="pass")was++;if(status=="matched")found++
                printf "  %s  %s  %s  %s -> %s\n",$1,$2,$4,$3,status}
            gap=($3=="missing"||$3=="incompatible")
            if(gap)gaps++
            if(status=="matched"){ok++; if(gap)now++}
            else {print "  " $1,status; if($3=="pass")lost++}}
           END{if(sets)printf "Collections  %d/%d signatures matched, %d/%d previously passed\n",found,sets,was,sets
               printf "Signatures  %d/%d matched, %d/%d old gaps closed, %d previous passes lost\n",ok,n,now,gaps,lost
               if(!n || (strict==1 && ok!=n))exit 1}' incompatible map.tsv
    )
done
echo 'Type checks only. No saved program or recovered function was run.'
