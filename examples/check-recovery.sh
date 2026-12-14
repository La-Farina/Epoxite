#!/usr/bin/env bash
# Optional end-to-end regression suite. Compiles our fixtures for three targets,
# recompiles generated Rust on the host and compares values and side effects.
set -euo pipefail
exe=$(command -v "${1:-epoxite}")
exe=$(realpath "$exe")
host=$(rustc -vV | sed -n 's/^host: //p')
lld=${RUST_LLD:-"$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld"}
[[ -x $lld ]] || { echo 'Set RUST_LLD to the path to rust-lld.' >&2; exit 1; }
d=$(mktemp -d)
trap 'rm -rf -- "$d"' EXIT
cd "$d"
cat > tiny.rs <<'RUST_FIXTURE'
#![no_std]
#[no_mangle] #[inline(never)] pub extern "C" fn add(a:u32,b:u32)->u32{a.wrapping_add(b)}
#[no_mangle] #[inline(never)] pub extern "C" fn cap(a:u32,b:u32)->u32{if a>b{b}else{a}}
#[no_mangle] #[inline(never)] pub extern "C" fn mix(x:u32)->u32{x.rotate_left(5)^x.wrapping_mul(31)}
#[no_mangle] #[inline(never)] pub extern "C" fn sum(n:u32)->u32{let mut s=0u32;for i in 0..n{s=s.wrapping_add(i^7)} s}
#[no_mangle] #[inline(never)] pub unsafe extern "C" fn fold(p:*const u8,n:usize)->u32{let mut s=0u32;for i in 0..n{s=s.wrapping_mul(33)^(*p.add(i) as u32)}s}
#[no_mangle] #[inline(never)] pub extern "C" fn combine(x:u32,y:u32)->u32{mix(add(x,y))^cap(x,y)}
RUST_FIXTURE
cat > more.rs <<'RUST_FIXTURE'
#![no_std]
#[no_mangle] #[inline(never)] pub extern "C" fn gcd(mut a:u32,mut b:u32)->u32{while b!=0{(a,b)=(b,a%b)}a}
#[no_mangle] #[inline(never)] pub extern "C" fn signed(a:i32,b:i32)->i32{if b==0{0}else{a.wrapping_div(b)}}
#[no_mangle] #[inline(never)] pub extern "C" fn absolute(a:i32)->u32{a.unsigned_abs()}
#[no_mangle] #[inline(never)] pub extern "C" fn byteswap(a:u32)->u32{a.swap_bytes()}
#[no_mangle] #[inline(never)] pub extern "C" fn pop(a:u32)->u32{a.count_ones()}
#[no_mangle] #[inline(never)] pub extern "C" fn leading(a:u32)->u32{a.leading_zeros()}
#[no_mangle] #[inline(never)] pub extern "C" fn trailing(a:u32)->u32{a.trailing_zeros()}
#[no_mangle] #[inline(never)] pub extern "C" fn hash(a:u32)->u32{let i=a.wrapping_mul(123456789);(i^(i>>11)).rotate_left(17)}
#[no_mangle] #[inline(never)] pub extern "C" fn sat(a:u32,b:u32)->u32{a.saturating_add(b)}
#[no_mangle] #[inline(never)] pub extern "C" fn hi(a:u32,b:u32)->u32{((a as u64*b as u64)>>32) as u32}
#[no_mangle] #[inline(never)] pub extern "C" fn rem(a:u32)->u32{a%13}
#[no_mangle] #[inline(never)] pub extern "C" fn fib(n:u32)->u32{let(mut x,mut y)=(0u32,1u32);for _ in 0..n{(x,y)=(y,x.wrapping_add(y))} x}
#[no_mangle] #[inline(never)] pub unsafe extern "C" fn replace(p:*mut u32,i:usize,x:u32)->u32{let ptr=p.add(i);let old=*ptr;*ptr=x;old}
#[no_mangle] #[inline(never)] pub extern "C" fn rot(a:u32,b:u32)->u32{a.rotate_right(b)}
RUST_FIXTURE
cat > native.rs <<'RUST_FIXTURE'
#![no_std]
#[inline(never)] pub fn mul_mix(a:u32,b:u32)->u32{a.wrapping_mul(123).rotate_left(6)^b}
#[inline(never)] pub fn choose(a:u32,b:u32)->u32{a.max(b)}
#[inline(never)] pub fn absolute(a:i32)->u32{a.unsigned_abs()}
#[no_mangle] pub fn combined(a:u32,b:u32)->u32{mul_mix(a,b)^choose(a,b)^absolute(b as i32)}
RUST_FIXTURE
cat > test_tiny.rs <<'RUST_FIXTURE'
fn main(){
    let mut data=(0..4096).map(|k|(k*197+333)as u8).collect::<Vec<_>>();
    let mut tests=0;
    for n in [0u32,1,2,3,4,5,7,8,10,14,15,16,17,20,23,24,29,31,32,33,40,59,61,64,127,255,1001,2048,4095] {
        let x=(0..n).fold(0u32,|a,b| a.wrapping_add(b^7));
        assert_eq!(sum(&[n as u64],&mut []).unwrap() as u32,x,"sum({n})");
        let y=data[1..1+n as usize].iter().fold(0u32,|a,b|a.wrapping_mul(33)^(*b as u32));
        assert_eq!(fold(&[1,n as u64],&mut data).unwrap() as u32,y,"fold({n})");
        tests+=2;
    }
    assert!(fold(&[1,10],&mut [0;10]).is_err());tests+=1;
    let m=|x:u32| x.rotate_left(5)^x.wrapping_mul(31);
    for a in [0u32,1,2,3,4,8,9,13,35,67,65537,0x12345678,0x7fffffff,0x80000000,0xffffffff]{
        assert_eq!(mix(&[a as u64],&mut []).unwrap() as u32,m(a));tests+=1;
        for b in [0u32,1,2,3,7,255,0x7fffffff,0x87654321,0xffffffff]{
            let args=&[a as u64,b as u64];
            let ab=a.wrapping_add(b);
            assert_eq!(add(args,&mut []).unwrap() as u32,ab,"add({a},{b})");
            assert_eq!(cap(args,&mut []).unwrap() as u32,a.min(b),"cap({a},{b})");
            assert_eq!(combine(args,&mut []).unwrap() as u32,m(ab)^a.min(b),"combine({a},{b})");tests+=3;
        }
    }
    println!("{tests} passed");
}
RUST_FIXTURE
cat > test_more.rs <<'RUST_FIXTURE'
fn main(){
    let mut tests=0;
    for n in 0..=100u32 {
        let (mut x,mut y)=(0u32,1u32);
        for _ in 0..n {(x,y)=(y,x.wrapping_add(y))}
        assert_eq!(fib(&[n as u64],&mut []).unwrap() as u32,x,"fib({n})");tests+=1;
    }
    let mut data=[55u8;32];
    assert_eq!(replace(&[4,2,0xdeadc0de],&mut data).unwrap() as u32,0x37373737);
    assert_eq!(data[12..16],0xdeadc0deu32.to_le_bytes());
    assert!(replace(&[4,7,0],&mut data).is_err());tests+=3;
    let values=[0u32,1,2,3,4,8,9,13,35,67,65537,0x12345678,0x7fffffff,0x80000000,0xffffffff,0xaaaa5555];
    for a in values{
        let arg=&[a as u64];
        let i=a.wrapping_mul(123456789);
        assert_eq!(hash(arg,&mut []).unwrap() as u32,(i^(i>>11)).rotate_left(17),"hash({a})");
        assert_eq!(pop(arg,&mut []).unwrap() as u32,a.count_ones());
        assert_eq!(leading(arg,&mut []).unwrap() as u32,a.leading_zeros());
        assert_eq!(trailing(arg,&mut []).unwrap() as u32,a.trailing_zeros());
        assert_eq!(byteswap(arg,&mut []).unwrap() as u32,a.swap_bytes());
        assert_eq!(absolute(arg,&mut []).unwrap() as u32,(a as i32).unsigned_abs());
        assert_eq!(rem(arg,&mut []).unwrap() as u32,a%13);tests+=7;
        for b in values{
            let args=&[a as u64,b as u64];
            let (mut x,mut y)=(a,b);
            while y!=0{(x,y)=(y,x%y)}
            assert_eq!(gcd(args,&mut []).unwrap() as u32,x,"gcd({a},{b})");
            assert_eq!(signed(args,&mut []).unwrap() as i32,if b==0{0}else{(a as i32).wrapping_div(b as i32)},"signed({a},{b})");
            assert_eq!(hi(args,&mut []).unwrap() as u32,((a as u64 * b as u64)>>32) as u32);
            assert_eq!(sat(args,&mut []).unwrap() as u32,a.saturating_add(b),"sat({a},{b})");
            assert_eq!(rot(args,&mut []).unwrap() as u32,a.rotate_right(b));tests+=5;
        }
    }
    println!("{tests} passed");
}
RUST_FIXTURE
cat > test_native.rs <<'RUST_FIXTURE'
fn main(){
    let values=[0u32,1,7,17,255,0x12345678,0x7fffffff,0x80000000,0xffffffff];
    for a in values{for b in values{
        let expected=(a.wrapping_mul(123).rotate_left(6)^b)^a.max(b)^(b as i32).unsigned_abs();
        assert_eq!(combined(&[a as u64,b as u64],&mut []).unwrap() as u32,expected);
    }}
    println!("81 passed");
}
RUST_FIXTURE

cat > readable_more.rs <<'RUST_FIXTURE'
fn main() {
    let v=[0u32,1,2,7,9,13,64,255,65537,0xdeadbeef,0x7fff_ffff,0x8000_0000,0xffff_ffff];
    let mut total=0;
    for x in v{
        assert_eq!(absolute(x) as u32,(x as i32).unsigned_abs());
        assert_eq!(byteswap(x as _) as u32,x.swap_bytes());
        let i=x.wrapping_mul(123456789);
        assert_eq!(hash(x),(i^(i>>11)).rotate_left(17));
        total+=3;
        for y in v{
            let(mut a,mut b)=(x,y);
            while b!=0{(a,b)=(b,a%b)}
            assert_eq!(gcd(x,y),a);
            assert_eq!(sat(x,y),x.saturating_add(y));
            assert_eq!(rot(x,y),x.rotate_right(y));
            total+=3;
        }
    }
    let(mut a,mut b)=(0u32,1u32);
    for n in 0..=100{
        assert_eq!(fib(n),a);
        (a,b)=(b,a.wrapping_add(b));
        total+=1;
    }
    let mut array=[1u32,2,3,4];
    assert_eq!(replace(&mut array,2,999),Some(3));
    assert_eq!(array,[1,2,999,4]);
    assert_eq!(replace(&mut array,4,0),None);
    println!("{} readable results matched",total+3);
}
RUST_FIXTURE
cat > readable_tiny.rs <<'RUST_FIXTURE'
fn main(){
    let v=[0u32,1,2,3,33,255,0x7fffffff,0x80000000,0xffffffff];
    for x in v{for y in v{
        let z=x.wrapping_add(y);
        let expected=(z.rotate_left(5)^z.wrapping_mul(31))^x.min(y);
        assert_eq!(combine(x,y),expected);
        assert_eq!(cap(x as _,y as _) as u32,x.min(y));
        assert_eq!(add(x as _,y as _) as u32,z);
    }}
    println!("243 readable results matched");
}
RUST_FIXTURE
for arch in aarch64 x86_64 i686; do
    target="$arch-unknown-linux-gnu"
    for pair in tiny:0 tiny:2 tiny:3 more:3 native:3; do
        fixture=${pair%:*}
        opt=${pair#*:}
        echo "$target $fixture opt-level=$opt"
        rustc --edition 2021 --target="$target" -Copt-level="$opt" -Cdebug-assertions=no -Cpanic=abort -Coverflow-checks=no --crate-type=lib --emit=obj "$fixture.rs" -o sample.o
        case $fixture in
          tiny) flags=(-e combine) ;;
          more) flags=(-e gcd) ;;
          native) flags=(-pie -e combined) ;;
        esac
        "$lld" -flavor gnu "${flags[@]}" -o sample sample.o
        "$exe" decompile sample > automatic.rs
        rustc --edition 2021 -Awarnings --crate-type=lib automatic.rs -o automatic.rlib
        if [[ $fixture == native ]]; then
            "$exe" --lift-rust --function combined sample > check.rs
        else
            "$exe" lift sample > check.rs
        fi
        cat "test_$fixture.rs" >> check.rs
        rustc --edition 2021 -Awarnings check.rs -o check
        ./check
        if [[ $fixture == more || $fixture == tiny && $opt != 0 ]]; then
            "$exe" --readable-only sample > plain.rs
            if grep -Eq 'mod __epx|struct Cpu' plain.rs; then exit 1; fi
            cat "readable_$fixture.rs" >> plain.rs
            rustc --edition 2021 -Awarnings plain.rs -o plain
            ./plain
        fi
    done
done
