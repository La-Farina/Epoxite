#!/usr/bin/env bash
# Decode the stripped fixtures as data on any host. Run only the local Rust checks.
set -euo pipefail
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
data=$(realpath -- "$(dirname -- "$0")/../benchmarks/folds")
dir=$(mktemp -d)
trap 'rm -rf -- "$dir"' EXIT
cd "$dir"
sed '/^#\[no_mangle\]/d' "$data/folds.rs" >reference.rs
{
    echo 'mod reference;'
    while IFS=$'\t' read -r level addr name; do
        echo "mod v${level}_$name {"
        "$epx" --readable-only --function "$addr" "$data/level-$level.elf"
        echo '}'
    done < "$data/cases.tsv"
    cat <<'RUST'
fn main() {
    let mut x = 0xff00fe01u32;
    let mut passed = 0;
    for mode in 0..3 {
        let data: Vec<u32> = (0..4130).map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            match mode { 0 => x, 1 => u32::MAX, _ => 0 }
        }).collect();
        let bytes: Vec<u8> = data.iter().map(|&x| x as u8).collect();
        for offset in [0,1,7,15,31] {
            for len in (0..=96).chain([127,128,129,255,256,257,511,512,513,1023,1024,1025,4095,4096,4097]) {
RUST
    while IFS=$'\t' read -r level addr name; do
        case "$name" in
            mix_low|mixed_product|sum_scaled) buf=bytes ;;
            *) buf=data ;;
        esac
        echo "let arg = &${buf}[offset..offset+len];"
        echo "assert_eq!(reference::$name(arg),v${level}_${name}::recovered_${addr#0x}(arg),\"level $level $name {offset} {len} {mode}\"); passed += 1;"
    done < "$data/cases.tsv"
    cat <<'RUST'
            }
        }
    }
    assert_eq!(passed,40320);
    println!("PASS  x86_64 stripped slice folds, {passed} comparisons");
}
RUST
} >check.rs
rustc --edition=2021 -Awarnings check.rs -o check
./check
old="$data/level-1.elf"
new="$data/level-2.elf"
"$epx" diff "$old" "$new" --tsv > changes.tsv
awk -F'\t' 'NR>1 && $1=="rust" && $8=="different" && $9=="same" {n++} END{exit !(n==8 && NR==9)}' changes.tsv
"$epx" diff "$old" "$new" --function 0x401150 > pair.txt
grep -Fq '0x401180' pair.txt
"$epx" diff "$old" "$new" --function 0x401150 --against 0x401000 > override.txt
grep -Fq '0x401000' override.txt
echo 'PASS  diff matched eight stripped functions across builds and accepted a manual pairing.'
sed '/^#\[no_mangle\]/d' "$data/counts.rs" >counts.rs
{
    echo 'mod counts;'
    while IFS=$'\t' read -r variant addr name; do
        echo "mod v${variant//-/_}_$name {"
        "$epx" --readable-only --function "$addr" "$data/count-$variant.elf"
        echo '}'
    done < "$data/counts.tsv"
    cat <<'RUST'
fn main() {
    let mut passed=0;
    let data:Vec<u8> = (0..550).map(|i| match i % 11 {
        0 => 9, 1 => 10, 2 => 0xd6, _ => (i*37) as u8
    }).collect();
    for off in [0,1,17] {
        for n in (0..=70).chain([127,128,129,255,256,257,511,512,513]) {
            let input=&data[off..off+n];
RUST
    while IFS=$'\t' read -r variant addr name; do
        recovered="v${variant//-/_}_${name}::recovered_${addr#0x}"
        if [[ $name == frequency ]]; then
            echo "for k in 0..=255 {assert_eq!(counts::frequency(input,k),$recovered(input,k));passed+=1;}"
        else
            echo "assert_eq!(counts::$name(input),$recovered(input));passed+=1;"
        fi
    done < "$data/counts.tsv"
    cat <<'RUST'
        }
    }
    assert_eq!(passed,248640);
    println!("PASS  ARM64 and x86_64 byte counts, {passed} comparisons");
}
RUST
} >bytes.rs
rustc --edition=2021 -Awarnings -Copt-level=1 bytes.rs -o bytes
./bytes
"$epx" diff "$data/count-aarch64-2.elf" "$data/count-x86_64-2.elf" --tsv >cross.tsv
awk -F'\t' 'NR>1 && $1=="rust" && $8=="-" && $9=="same" {n++} END{exit !(n==4 && NR==5)}' cross.tsv
echo 'PASS  diff paired four stripped functions across architectures using recovered Rust.'
