#!/usr/bin/env bash
# Independent stripped coverage survey, with partial results by family.
set -euo pipefail
export LC_ALL=C
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
data=$(realpath -- "$(dirname -- "$0")/../benchmarks/survey")
level=${1:-2}
case $level in 1|2|3|s|z) ;; *) echo 'Use 1, 2, 3, s or z' >&2; exit 1 ;; esac
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-survey.XXXXXXXX")
cd "$work"
echo "500-function survey  $work"
cp -- "$data"/{generate.py,compare.rs} .
python3 generate.py "${EPOXITE_SEED:-0}"
rustc -Vv >compiler.txt
printf "%s\n" "$level" >opt-level.txt
link=()
while IFS=$'\t' read -r name _; do link+=("-Clink-arg=-Wl,--undefined=$name"); done <cases.tsv
rustc --edition=2021 -Copt-level="$level" -Cpanic=abort -Coverflow-checks=no \
    -Cforce-unwind-tables=yes "${link[@]}" fixture.rs -o program
strip --strip-all -o program.stripped program
"$epx" clean --all program.stripped -o project
flags=(--edition=2021 -Awarnings -Coverflow-checks=no)
rustc "${flags[@]}" --crate-name recovered --crate-type=rlib project/src/lib.rs -o librecovered.rlib
nm -n --defined-only program | awk '$3 ~ /^survey_[0-9]+$/ {sub(/^0+/,"",$1);print "0x" $1,$2,$3}' > original.tsv
printf 'name\tcategory\taddress\ttranslation\tstatus\tcomparisons\n' >scores.tsv
: >probe.rs
: >candidates.tsv
awk -F'\t' '
 FILENAME=="original.tsv" {split($0,cols,/[[:space:]]+/); addr[cols[3]]=cols[1];next}
 FILENAME!="cases.tsv" {id[$1]=$3;next}
 {a=addr[$1]; n=id[a]; if(a!~/^0x[0-9a-fA-F]+$/){print "Missing symbol " $1;exit 1}
 if (n!~/^[[:alpha:]_][[:alnum:]_]*$/){printf "%s\t%s\t%s\t-\tmissing\t0\n",$1,$2,a >>"scores.tsv";next}
 printf "const _: %s = recovered::%s;\n",$3,n >>"probe.rs"
 printf "%s\t%s\t%s\t%s\n",$1,$2,a,n >>"candidates.tsv"}' original.tsv project/analysis/names.tsv cases.tsv
flags+=(--extern recovered=librecovered.rlib)
: >incompatible
if ! rustc "${flags[@]}" --crate-type lib --emit=metadata --error-format=short probe.rs 2>probe.log; then
    awk -F: '/^probe.rs:[0-9]+:[0-9]+: error\[E0308\]/{print $2;next}
        /error/ && !/^error: aborting due/ {bad=1} END{exit bad}' probe.log >incompatible || { cat probe.log >&2; exit 1; }
    [[ -s incompatible ]] || { cat probe.log >&2; exit 1; }
fi
awk -F'\t' 'BEGIN{print "{"}
 FILENAME=="incompatible" {bad[$1]=1;next}
 bad[FNR]{print $0 "\tincompatible\t0" >>"scores.tsv";next}
 {printf "compare!(\"%s\",%s,%s,%s);\n",$0,$2,$1,$4}
 END{print "}"}' incompatible candidates.tsv >selected.rs
rustc "${flags[@]}" compare.rs -o compare
timeout 90 ./compare >>scores.tsv
echo "Report  $work/scores.tsv"
awk -F'\t' -v strict="${EPOXITE_REQUIRE_ALL:-0}" '
 NR>1{n[$5]++;checks+=$6; total[$2]++;if($5=="pass")ok[$2]++; if($5=="wrong")print "WRONG " $1 " " $3; addr[$3]=1}
 END{for(g in total)printf "  %-10s %d/%d\n",g,ok[g],total[g]
 printf "Survey  %d/500 passed, %d missing, %d incompatible, %d wrong, %d comparisons, %d distinct addresses\n",n["pass"],n["missing"],n["incompatible"],n["wrong"],checks,length(addr)
 if(NR!=501||n["wrong"]||!n["pass"]||(strict==1&&n["pass"]!=500))exit 1}' scores.tsv
