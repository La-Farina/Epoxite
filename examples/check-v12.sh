#!/usr/bin/env bash
# Compare only the included, freshly compiled fixture and its translation.
set -euo pipefail
for tool in rustc strip awk realpath timeout grep sed tee; do
    command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }
done
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
[[ $("$epx" --version) == "Epoxite 1.3f" ]] || { echo 'Set EPOXITE_BIN to Epoxite 1.3f.' >&2; exit 1; }
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-recovery.XXXXXXXX")
cd "$work"
echo "Recovery benchmark  $work"
rustc -Vv
cat >fixture.rs <<'RUST'
#![allow(improper_ctypes_definitions)]
#[no_mangle] #[inline(never)] pub extern "C" fn series(n:u32)->u32 {let(mut a,mut b)=(0u32,1u32);for _ in 0..n {(a,b)=(b,a.wrapping_add(b))}a}
#[no_mangle] #[inline(never)] pub extern "C" fn pair(n:u32)->u32 {let(mut a,mut b)=(3u32,7u32);for _ in 0..n {(a,b)=(b,a.wrapping_sub(b))}a}
#[no_mangle] #[inline(never)] pub fn maybe(n:u32)->Option<u32> { (n<50).then_some(n) }
#[no_mangle] #[inline(never)] pub fn checked(n:u32)->Option<u32> { n.checked_add(9) }
#[no_mangle] #[inline(never)] pub fn valid(n:u32)->Result<u32,u32> {if n<=25 {Ok(n)} else {Err(500)}}
#[no_mangle] #[inline(never)] pub fn first(a:&[u8])->Option<u8> {a.first().copied()}
#[no_mangle] #[inline(never)] pub fn get(a:&[u8],i:usize)->Option<u8> {a.get(i).copied()}
#[no_mangle] #[inline(never)] pub fn msg()->String {"Hello from Rust!".to_string()}
#[no_mangle] #[inline(never)] pub fn words()->Vec<u32> {vec![42,54,270,5]}
#[no_mangle] #[inline(never)] pub fn sum(x:&[u32])->u32{x.iter().copied().sum()}
#[no_mangle] #[inline(never)] pub fn xor(x:&[u32])->u32{x.iter().fold(0,|a,b|a^b)}
#[no_mangle] #[inline(never)] pub fn or_all(x:&[u32])->u32{x.iter().fold(0,|a,b|a|b)}
#[no_mangle] #[inline(never)] pub fn and_all(x:&[u32])->u32{x.iter().fold(!0,|a,b|a&b)}
#[no_mangle] #[inline(never)] pub fn plusone(x:&[u32])->u32{x.iter().map(|x|x+1).sum()}
#[repr(C)] pub struct Record{pub code:u32,pub flag:u8,pub value:u16,pub other:u32}
#[no_mangle] #[inline(never)] pub fn record(x:&Record)->u32{x.code+u32::from(x.flag)*x.value as u32+x.other}
#[no_mangle] #[inline(never)] pub fn sparse(x:&[u32;9])->u32{x[0]+x[8]}
#[no_mangle] #[inline(never)] pub fn rec(x:u32)->u32 {if x<=1 {1} else {rec(x-1).rotate_left(5)^x}}
#[no_mangle] #[inline(never)] pub fn fibrec(x:u32)->u32 {if x<2 {x} else {fibrec(x-1)+fibrec(x-2)}}
#[no_mangle] #[inline(never)] pub fn switch(x:u32)->u32 {match x {0=>7, 1=>20, 2=>32, 3=>19, 4=>33, 5=>9, 6=>32, _=>65}}
#[no_mangle] #[inline(never)] pub fn le(x:&[u8])->bool{x.starts_with(b"hello")}
#[no_mangle] #[inline(never)] pub fn hashed(x:&[u8])->u32{x.iter().fold(9u32,|a,b|a.wrapping_mul(17)^(*b as u32))}
fn main() {}
RUST
# Keep the symbols in the original executable for scoring only.
targets=(series pair maybe checked valid first get msg words sum xor or_all and_all plusone record sparse rec fibrec switch le hashed)
link=()
for f in "${targets[@]}"; do link+=("-Clink-arg=-Wl,--undefined=$f"); done
levels=(1 2 3 s)
if (( $# )); then levels=("$@"); fi
incomplete=0
total=0
compared=0
failed=0
for level in "${levels[@]}"; do
    case "$level" in 0|1|2|3|s|z) ;; *) echo "Invalid optimization level" >&2; exit 1;; esac
    mkdir "O$level"
    cd "O$level"
    printf '\nTesting rustc opt-level=%s\n' "$level"
    rustc --edition=2021 -Copt-level="$level" -Cpanic=abort -Coverflow-checks=no \
        -Cforce-unwind-tables=yes "${link[@]}" ../fixture.rs -o program
    strip --strip-all -o program.stripped program
    "$epx" clean program.stripped -o project
    # Exported lib.rs uses include! for grouped files. Compile as its own crate.
    rustc --crate-type=rlib --crate-name recovered --edition=2021 -Awarnings \
        project/src/lib.rs -o librecovered.rlib
    "$epx" functions program > original.tsv
    printf '#[path="../fixture.rs"] mod reference;\n' >check.rs
    cfg=()
    candidates=()
    matched=0
    : >missing.txt
    for f in "${targets[@]}"; do
        addr=$(awk -v key="$f" '$3==key {print $1; exit}' original.tsv)
        id=$(awk -v key="$addr" '$1==key {print $3; exit}' project/analysis/names.tsv)
        if [[ ! $id =~ ^[[:alpha:]_][[:alnum:]_]*$ ]]; then
            echo "Missing $f  ${addr:-no symbol}" | tee -a missing.txt
            continue
        fi
        if [[ $f == record ]]; then
            ty=$(awk -v key="$addr" '$1==key{print $2;exit}' project/analysis/fields.tsv)
            if [[ ! $ty =~ ^Record[0-9]*$ ]]; then
                echo "Unsupported record layout  $addr" | tee -a missing.txt
                continue
            fi
            members=$(awk -v key="$addr" '$1==key && $6~/^[a-zA-Z_][a-zA-Z_0-9]*$/ {
                if ($3==0) print $6 ":r.code,"
                if ($3==4) print $6 ":r.flag,"
                if ($3==5) print $6 ":[0],"
                if ($3==6) print $6 ":r.value,"
                if ($3==8) print $6 ":r.other,"
            }' project/analysis/fields.tsv)
            printf '#[cfg(test_record)] fn fields(r: &reference::Record) -> Fields { Fields { %s } }\n' "$members" >>check.rs
            printf '#[cfg(test_record)] use recovered::%s as Fields;\n' "$ty" >>check.rs
        fi
        printf '#[cfg(test_%s)] use recovered::%s as %s;\n' "$f" "$id" "$f" >>check.rs
        candidates+=("$f")
        cfg+=(--cfg "test_$f")
        matched=$((matched+1))
    done
    cat >>check.rs <<'RUST'
fn main() {
    let mut checks=0u32;
    macro_rules! eq { ($f:ident,$($arg:expr),*) => {{
        assert_eq!($f($($arg),*),reference::$f($($arg),*),
                   "function {}, comparison {}",stringify!($f),checks);
        checks+=1;
    }}}
    let mut seed=0x9b624937u32;
    let mut next=|| {seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);seed};
    let mut a=[0u32;257];
    let mut b=[0u8;257];
    for i in 0..257usize {
        a[i]=match i {0=>u32::MAX,1=>0,2=>0x80000000,_=>next()};
        b[i]=if i<5 {b"hello"[i]} else {next() as u8};
    }
    for i in 0..=257usize {
        let w=&a[..i];
        let s=&b[..i];
        #[cfg(test_series)] eq!(series,i as u32);
        #[cfg(test_pair)] eq!(pair,i as u32);
        #[cfg(test_rec)] eq!(rec,i as u32);
        #[cfg(test_fibrec)] if i<18 {eq!(fibrec,i as u32);}
        #[cfg(test_sum)] eq!(sum,w);
        #[cfg(test_xor)] eq!(xor,w);
        #[cfg(test_and_all)] eq!(and_all,w);
        #[cfg(test_or_all)] eq!(or_all,w);
        #[cfg(test_plusone)] eq!(plusone,w);
        #[cfg(test_first)] eq!(first,s);
        #[cfg(test_hashed)] eq!(hashed,s);
        #[cfg(test_le)] {eq!(le,s);if i < b.len() {eq!(le,&b[1..=i]);}}
        #[cfg(test_get)] for k in [0,i/2,i.saturating_sub(1),i,usize::MAX] {eq!(get,s,k);}
    }
    for _ in 0..96 {
        let a:[u32;9]=std::array::from_fn(|_|next());
        let b:[u8;13]=std::array::from_fn(|_|next() as u8);
        #[cfg(test_sparse)] eq!(sparse,&a);
        #[cfg(test_and_all)] eq!(and_all,&a);
        #[cfg(test_or_all)] eq!(or_all,&a);
        #[cfg(test_first)] eq!(first,&b);
        #[cfg(test_get)] eq!(get,&b,6);
        #[cfg(test_record)] {
            let r=reference::Record{code:a[0],flag:b[1],value:a[2] as u16,other:a[3]};
            let t=fields(&r);
            assert_eq!(record(&t),reference::record(&r)); checks+=1;
        }
    }
    for i in 0..1536 {
        let x=match i {0..=99=>i,100..=199=>u32::MAX-(i-100),_=>next()};
        #[cfg(test_maybe)] eq!(maybe,x);
        #[cfg(test_checked)] eq!(checked,x);
        #[cfg(test_valid)] eq!(valid,x);
        #[cfg(test_switch)] eq!(switch,x);
    }
    #[cfg(test_msg)] eq!(msg,);
    #[cfg(test_words)] eq!(words,);
    assert!(checks>0);
    println!("PASS  {checks} comparisons for the matched targets");
}
RUST
    # Probe the exact comparison expressions, including both branches of
    # Result, Option and inferred record layouts. Never unwrap a reference
    # value to make a wrong translation fit. Keep the common case fast.
    rust=(rustc --edition=2021 -Awarnings -Coverflow-checks=no --extern recovered=librecovered.rlib)
    : >incompatible.txt
    if ((matched)) && ! "${rust[@]}" "${cfg[@]}" --emit=metadata check.rs 2>preflight.log; then
        mkdir -p diagnostics
        cfg=()
        matched=0
        for f in "${candidates[@]}"; do
            log="diagnostics/$f.log"
            if "${rust[@]}" --cfg "test_$f" --emit=metadata check.rs 2>"$log"; then
                cfg+=(--cfg "test_$f")
                matched=$((matched+1))
                continue
            fi
            # A broken toolchain or an invalid harness is a hard failure.
            if ! grep -Eq '^error\[E(0308|0061|0277|0560|0609|0369|0631|0616|0605|0432)\]' "$log"; then
                cat "$log" >&2
                exit 1
            fi
            addr=$(awk -v key="$f" '$3==key {print $1; exit}' original.tsv)
            id=$(awk -v key="$addr" '$1==key {print $3; exit}' project/analysis/names.tsv)
            echo "INCOMPATIBLE  $f  $addr  $id  see $log" | tee -a incompatible.txt
            sed -n '1,12p' "$log" >&2
            if command -v objdump >/dev/null; then
                objdump -d --disassemble="$f" program >"diagnostics/$f.asm" || true
            fi
        done
        # A group-only failure must not be hidden by the per-target probes.
        if [[ ! -s incompatible.txt ]]; then cat preflight.log >&2; exit 1; fi
    fi
    echo "$matched of ${#targets[@]} targets have compatible Rust signatures."
    if [[ -s missing.txt || -s incompatible.txt ]]; then
        incomplete=1
        echo 'PARTIAL  Missing or incompatible translations are excluded from comparisons.'
    fi
    total=$((total+${#targets[@]}))
    if ((matched)); then
        "${rust[@]}" "${cfg[@]}" check.rs -o compare
        if ! timeout 30 ./compare; then
            echo "FAILED  Behavior check failed or timed out at opt-level=$level." >&2
            failed=1
        else
            compared=$((compared+matched))
        fi
    else
        echo "FAILED  No comparable targets at opt-level=$level." >&2
        failed=1
    fi
    cd ..
done
echo "Fresh benchmark  $compared of $total function builds passed behavior comparisons."
echo "Kept test sources, stripped inputs, coverage and diagnostics in $work"
if ((failed)); then exit 1; fi
if ((incomplete)) && [[ ${EPOXITE_REQUIRE_ALL:-0} == 1 ]]; then exit 2; fi
