#!/usr/bin/env bash
# Build the included text utility and compare recovered functions with local Rust.
set -euo pipefail
export LC_ALL=C
ep=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
src=$(realpath -- "$(dirname -- "$0")/../benchmarks/text/report.rs")
mkdir -p "$HOME/Downloads"
out=$(mktemp -d "$HOME/Downloads/epoxite-text.XXXXXXXX")
echo "Text utility  $out"
cd "$out"
cp "$src" report.rs
rustc --edition 2021 -Copt-level=2 -Cforce-unwind-tables=yes -Cpanic=abort -g report.rs -o report
strip -o report.stripped report
printf 'two words\nhello\tworld!\n' > sample
printf '12 4 1 false 155\n' > expected
./report sample > from-file
./report <sample > from-stdin
cmp expected from-file
cmp expected from-stdin
"$ep" coverage report.stripped > coverage.tsv
"$ep" libraries report > libraries.txt
"$ep" xrefs report.stripped > xrefs.txt
"$ep" blocks report --function guarded > blocks.txt
"$ep" types report --function exceeds > types.txt
nm -n report > symbols
sed '/^#\[no_mangle\]/d' report.rs > original.rs
echo 'mod original;' > check.rs
echo 'fn main(){let mut passed=0usize;' > body
n=0
for name in count_tabs guarded exceeds longest_line word_count; do
    addr=$(awk -v n="$name" '$3==n{sub(/^0+/,"",$1);print $1;exit}' symbols)
    [[ -n $addr ]] || { echo "Missing symbol $name"; exit 1; }
    info=$(awk -F'\t' -v a="0x$addr" '$1==a{print $3;exit}' coverage.tsv)
    echo "  $name  0x$addr  ${info:-undetected}"
    if [[ $info != readable ]];then continue;fi
    "$ep" --readable-only --function "0x$addr" report.stripped >"$name.rs"
    echo "mod $name {include!(\"$name.rs\");}" >> check.rs
    call="${name}::recovered_$addr"
    case "$name" in
        count_tabs) echo "let data: Vec<u8> = (0..4096).map(|i|if i%3==0{9}else{i as u8}).collect();for n in 0..=data.len(){assert_eq!($call(&data[..n]),original::count_tabs(&data[..n]));passed+=1;}" >>body;;
        guarded) echo "for n in (0..=1001).chain([9999,10000,10001,u32::MAX]){assert_eq!($call(n),original::guarded(n));passed+=1;}" >>body;;
        exceeds) echo "for tag in [1u8,2]{ for limit in [0,1,80,u32::MAX]{for v in [0,1,79,80,81,u32::MAX]{let x=original::Limits{width:limit,mode:if tag==1{original::Mode::Short}else{original::Mode::Full}};assert_eq!($call(&exceeds::TaggedLimit${addr^^}{limit,tag},v),original::exceeds(&x,v));passed+=1;}}}" >>body;;
        *) printf '%s\n' "for s in [\"\",\"one two\",\"a\\nbb\",\"α β\",\"a\\r\\nb\\t\"]{assert_eq!($call(s),original::$name(s));passed+=1;}" >>body;;
    esac
    n=$((n+1))
done
echo 'println!("Matched comparisons  {passed}");}' >> body
cat body >> check.rs
rustc --edition 2021 -Awarnings -O check.rs -o check
./check
echo "Text utility  $n/5 function translations compared."
if [[ $n != 5 ]] || ! "$ep" --to-rust report.stripped -o recovered.rs;then
    echo "PARTIAL  No complete verified main for this compiler output."
    [[ ${EPOXITE_REQUIRE_ALL:-0} != 1 ]] || exit 1
    exit 0
fi
"$ep" clean report.stripped -o project
rustc --edition 2021 recovered.rs -o standalone
CARGO_TARGET_DIR="$out/build" cargo build --offline --quiet --manifest-path project/Cargo.toml
python3 - <<'PY'
from pathlib import Path
import subprocess as sp
def run(binary,args,data):
    r=sp.run([binary,*args],input=data,capture_output=True,timeout=10)
    return r.returncode,r.stdout,r.stderr
count=0
def check(args,data):
    global count
    expected=run("./report",args,data)
    for exe in ("./standalone","./build/debug/epoxite_recovered"):
        actual=run(exe,args,data)
        if actual!=expected:raise SystemExit(f"Mismatch in case {count+1} {exe} {args!r}: {actual!r} vs {expected!r}")
    count+=1
for data in [b"",b"hello\n",b"aa\r\nb\tc\n",b" \n\n",b"\0x",b"x"*80,b"x"*81,b"\t"*10000,b"\t"*10001,b"\xff",b"\xe2\x80", "α\u2003β\u00a0🙂\u2028人".encode(),"é".encode()*41]:
    check([],data)
    Path("sample file").write_bytes(data)
    check(["sample file","ignored"],b"different stdin")
check(["missing-file"],b"")
check(["."],b"")
print(f"PASS  Complete text utility including main. Standalone and Cargo matched stdout, stderr and status in {count} cases each.")
PY
echo "Recovered program  $out/recovered.rs"
echo "Cargo project  $out/project"
