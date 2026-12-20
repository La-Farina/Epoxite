#!/usr/bin/env bash
# The only code run here is host Rust compiled from the included examples.
set -euo pipefail
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
fixtures=$(realpath -- "$(dirname -- "$0")/arm64-llvm22.tsv")
queries=$(realpath -- "$(dirname -- "$0")/query.tsv")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
for arch in aarch64 x86 x86_64; do
    case $arch in
        aarch64)
            fib=60010034e9031f2a280080522a01080b00040071e103082ae903082ae8030a2a61ffff54e003012ac0035fd6e1031f2ae003012ac0035fd6
            maybe=1fc80071e103002ae0279f1ac0035fd6
            get=5f0001eb820000540168623820008052c0035fd6e0031f2ac0035fd6 ;;
        x86)
            fib=57568b4c240c85c97426ba0100000031f6662e0f1f8400000000000f1f44000089f789d089d601d74989fa75f35e5fc331c05e5fc3
            maybe=8b4c240431c083f9320f92c089cac3
            get=8b44240c3b442408730e8b4c24040fb61401b801000000c331c0c3 ;;
        x86_64)
            fib=85ff741389f983e10783ff08730cba0100000031f6eb2e31c0c383e7f8ba0100000031f66666662e0f1f84000000000001d601f201d601f201d601f201d601f283c7f875eb89f085c974110f1f44000089d089f201c289c6ffc975f4c3
            maybe=31c083ff320f92c089fac3
            get=4839f273038a0c174839f20f92c089cac3 ;;
    esac
    "$epx" --raw "$arch" --hex "$fib" --readable-only > series.rs
    printf '%s\n' "$maybe" >maybe.hex
    "$epx" --raw "$arch" maybe.hex --readable-only >maybe.rs
    # Exercise the binary-digit reader separately from the hex parser.
    : >get.bits
    for ((i=0;i<${#get};i+=2)); do
        byte=$((16#${get:i:2}))
        for ((j=7;j>=0;j--)); do printf '%d' "$(((byte >> j) & 1))"; done
    done >get.bits
    "$epx" --raw "$arch" get.bits --readable-only >get.rs
    cat >check.rs <<'RUST'
mod series;
mod maybe;
mod get;
fn main() {
    let (mut a,mut b)=(0u32,1u32);
    let bytes=[255,19,0,128,6];
    for n in 0..=255u32 {
        assert_eq!(series::raw_entry(n),a);
        (a,b)=(b,a.wrapping_add(b));
        assert_eq!(maybe::raw_entry(n),(n<50).then_some(n));
        assert_eq!(get::raw_entry(&bytes,n as usize),bytes.get(n as usize).copied());
    }
    assert_eq!(get::raw_entry(&bytes,usize::MAX), None);
    assert_eq!(maybe::raw_entry(u32::MAX), None);
}
RUST
    rustc --edition 2021 check.rs -o check
    ./check
    printf 'PASS  %s machine-code fixtures, 770 comparisons of recovered Rust\n' "$arch"
done

# Include the six-instruction AArch64 branchless Result sequence and three
# related patterns. A scalar-only translation must fail to compile here.
"$epx" --raw aarch64 --hex 1f640071893e8052e8979f1a2181801ae003082ac0035fd6 --readable-only >valid.rs
"$epx" --raw aarch64 --hex 1f24003101240011e8279f1ae003082ac0035fd6 --readable-only >checked.rs
"$epx" --raw aarch64 --hex 610000b408004039010000143f0000f1e103082ae0079f1ac0035fd6 --readable-only >first.rs
"$epx" --raw aarch64 --hex 5f0001eb42000054086862385f0001ebe103082ae0279f1ac0035fd6 --readable-only >lookup.rs
cat >paired.rs <<'RUST'
mod valid;
mod checked;
mod first;
mod lookup;
fn main() {
    let _: fn(u32) -> Result<u32, u32> = valid::raw_entry;
    let _: fn(u32) -> Option<u32> = checked::raw_entry;
    let _: fn(&[u8]) -> Option<u8> = first::raw_entry;
    let _: fn(&[u8], usize) -> Option<u8> = lookup::raw_entry;
    let mut count=0;
    for n in (0..=1023u32).chain(u32::MAX-31..=u32::MAX) {
        assert_eq!(valid::raw_entry(n), if n <= 25 {Ok(n)} else {Err(500)});
        assert_eq!(checked::raw_entry(n), n.checked_add(9));
        count+=2;
    }
    let bytes=[255,0,128,37,5,199];
    for start in 0..=bytes.len() {
        let s=&bytes[start..];
        assert_eq!(first::raw_entry(s), s.first().copied());
        count+=1;
        for i in [0,1,2,s.len(),s.len().saturating_sub(1),usize::MAX] {
            assert_eq!(lookup::raw_entry(s,i), s.get(i).copied());
            count+=1;
        }
    }
    println!("PASS  ARM64 Result and Option returns, {count} comparisons including Ok(25) and Err(500)");
}
RUST
rustc --edition 2021 paired.rs -o paired
./paired

# Real AArch64 instruction sequences, compiled from the benchmark.
# Use a host comparison harness. Never execute the input machine code.
while IFS=$'\t' read -r name _ hex; do
    case "$name" in
        sum|xor|or_all|and_all|plusone|fibrec1|fibrec2|fibrec3)
            "$epx" --raw aarch64 --hex "$hex" --readable-only >"$name.rs" ;;
    esac
done <"$fixtures"
cat >folds.rs <<'RUST'
mod sum;
mod xor;
mod or_all;
mod and_all;
mod plusone;
mod fibrec1;
mod fibrec2;
mod fibrec3;
fn main() {
    let mut checks=0;
    let mut seed=0xbb67ae85u32;
    let mut words=[0u32;514];
    for pass in 0..4 {
        for (i,x) in words.iter_mut().enumerate() {
            seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *x=match pass {
                0 => seed,
                1 => !(1 << (i%32)),
                2 => u32::MAX,
                _ => 1 << (i%32),
            };
        }
        for i in 0..=513 {
            let slice=&words[1..][..i];
            let mut s=0u32;
            let mut x=0u32;
            let mut o=0u32;
            let mut a=u32::MAX;
            let mut m=0u32;
            for &v in slice {
                s=s.wrapping_add(v);
                x ^= v;
                o |= v;
                a &= v;
                m=m.wrapping_add(v.wrapping_add(1));
            }
            assert_eq!(sum::raw_entry(slice),s);
            assert_eq!(xor::raw_entry(slice),x);
            assert_eq!(or_all::raw_entry(slice),o);
            assert_eq!(and_all::raw_entry(slice),a);
            assert_eq!(plusone::raw_entry(slice),m);
            checks+=5;
        }
    }
    let (mut a,mut b)=(0u32,1u32);
    for n in 0..=22 {
        assert_eq!(fibrec1::raw_entry(n),a);
        assert_eq!(fibrec2::raw_entry(n),a);
        assert_eq!(fibrec3::raw_entry(n),a);
        (a,b)=(b,a+b);
        checks+=3;
    }
    println!("PASS  ARM64 NEON and recursive loops, {checks} comparisons");
}
RUST
rustc --edition 2021 folds.rs -o folds
./folds
# Independent machine-code samples, compiled back to host Rust.
: >queries.rs
while IFS=$'\t' read -r arch name hex; do
    {
        echo "mod ${arch}_$name {"
        "$epx" --raw "$arch" --hex "$hex" --readable-only
        echo '}'
    } >>queries.rs
done <"$queries"
cat >>queries.rs <<'RUST'
fn main(){
    let mut checks=0;
    for n in 0..=48usize {
        for j in [0,n/2,n.saturating_sub(1)] {
            for b in [0u8,9,10,13,33,90,91,92,99,127,128,255]{
                let mut d=vec![42u8;n];
                if n>0 {d[j]=b}
                let w:Vec<u32>=d.iter().copied().map(u32::from).collect();
                for tail in [&[][..],b"Z!",b"\r\n",b"Z?",b"!\0"] {
                    let mut v=d.clone();
                    v.extend(tail);
                    macro_rules! eq { ($f:ident,$arg:expr,$want:expr) => {{
                        assert_eq!($f::raw_entry($arg),$want,"{} at len={n}, pos={j}, byte={b}",stringify!($f));
                        checks+=1;
                    }} }
                    eq!(aarch64_any,&v,v.contains(&10));
                    eq!(x86_64_any,&v,v.contains(&10));
                    eq!(aarch64_no,&v,!v.contains(&13));
                    eq!(x86_64_no,&v,!v.contains(&13));
                    eq!(aarch64_found,&v,v.iter().position(|&x|x==99));
                    eq!(x86_64_found,&v,v.iter().position(|&x|x==99));
                    eq!(aarch64_suffix,&v,v.ends_with(b"Z!"));
                    eq!(x86_64_suffix,&v,v.ends_with(b"Z!"));
                    eq!(x86_64_crlf,&v,v.ends_with(b"\r\n"));
                    eq!(x86_64_ascii,&v,v.is_ascii());
                    eq!(aarch64_at_end,&v,v.last().copied());
                    eq!(x86_64_at_end,&v,v.last().copied());
                    eq!(x86_at_end,&v,v.last().copied());
                    eq!(x86_64_fourth,&v,v.get(3).copied());
                    if tail.is_empty(){
                        eq!(aarch64_over,&w,w.iter().any(|&v|v>91));
                        eq!(x86_64_over,&w,w.iter().any(|&v|v>91));
                        eq!(x86_64_last32,&w,w.last().copied());
                        eq!(aarch64_last32,&w,w.last().copied());
                        eq!(x86_64_bits,u32::from(b),b&31==0);
                    }
                }
            }
        }
    }
    println!("PASS  ARM64, x86 and x86_64 query fixtures, {checks} comparisons");
}
RUST
rustc --edition 2021 queries.rs -o queries
./queries
