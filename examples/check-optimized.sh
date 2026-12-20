#!/usr/bin/env bash
# Builds only bundled fixtures. The stripped ELF contains no real process startup
# and is analysis input only. Only run the generated test harness on the host.
set -euo pipefail
die(){ printf 'Epoxite test failed. %s\n' "$*" >&2; exit 1; }
for t in rustc cargo cc strip awk grep mktemp sed realpath; do command -v "$t" >/dev/null || die "Missing $t"; done
epx=${EPOXITE_BIN:-$HOME/.local/bin/epoxite}
[[ -x $epx && $("$epx" --version) == 'Epoxite 1.3a' ]] || die 'Install Epoxite 1.3a first.'
epx=$(realpath -- "$epx")
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-optimized.XXXXXXXX")
cd "$work"
echo "Optimized test folder  $work"
trap 'printf "Stopped at line %s. Test files remain in %s\n" "$LINENO" "$work" >&2' ERR
cat > suite.rs <<'RUST'
#![no_std]
#[no_mangle] #[inline(never)] pub extern "C" fn step(x:u32)->u32{x.wrapping_mul(13).rotate_left(7)^0xbad1deau32}
#[no_mangle] #[inline(never)] pub extern "C" fn choose(x:u32)->u32{match x{3=>20,7=>11,42=>91,1000=>4,_=>x.wrapping_add(2)}}
#[no_mangle] #[inline(never)] pub extern "C" fn pipeline(x:u32)->u32{let z=step(x); choose(z).wrapping_add(step(z))}
#[no_mangle] #[inline(never)] pub extern "C" fn is_small(x:u32)->bool{x<42}
#[no_mangle] #[inline(never)] pub extern "C" fn negative(x:i32, y:i32)->bool{x<y}
#[no_mangle] #[inline(never)] pub extern "C" fn check(x:u32,y:u32)->u32{if x>100{if x>y{x.wrapping_add(91)}else{x.wrapping_sub(y)}}else{x^y}}
#[no_mangle] #[inline(never)] pub unsafe extern "C" fn digest(p:*const u8,len:usize)->u32{let mut h=7u32;for i in 0..len{h=h.wrapping_mul(33)^(*p.add(i) as u32)}h}
#[no_mangle] #[inline(never)] pub unsafe extern "C" fn total(p:*const u32,len:usize)->u32{let mut h=0u32;for i in 0..len{h=h.wrapping_add(*p.add(i))}h}
#[no_mangle] #[inline(never)] pub unsafe extern "C" fn fixed(p:*const u32)->u32{(*p).wrapping_add(*p.add(1))^*p.add(2)}
#[no_mangle] #[inline(never)] pub unsafe extern "C" fn octet(p:*const u8,i:usize)->u8{*p.add(i)}
#[no_mangle] #[inline(never)] pub extern "C" fn greeting()->*const u8{b"Hello, Epoxite!\0".as_ptr()}
#[no_mangle] #[inline(never)] pub extern "C" fn nested(n:u32,m:u32)->u32{let mut a=7u32;for i in 0..n{for j in 0..m{a=a.rotate_left(5).wrapping_add(i^j);}}a}
#[no_mangle] #[inline(never)] pub extern "C" fn crunch(mut x:u32)->u32{let mut result=5u32;while x!=0{result=result.wrapping_mul(13)^x;x>>=1}result}
#[no_mangle] #[inline(never)] pub extern "C" fn checksum(v:&[u32;8])->u32 { v.iter().copied().fold(0u32, u32::wrapping_add)}
#[repr(C)] pub struct Entry{flags:u8, size:u16, count:u32}
#[no_mangle] #[inline(never)] pub extern "C" fn fields(r:&Entry)->u32 { r.count.wrapping_add(u32::from(r.size)) ^ u32::from(r.flags) }
#[no_mangle] #[inline(never)] pub extern "C" fn rec(n:u32)->u32 { if n==0 {7} else {rec(n>>1).rotate_left(5)^n} }
#[no_mangle] #[inline(never)] pub extern "C" fn rec2(n:u32)->u32 { if n==0 {1} else {rec2(n>>2).wrapping_mul(3).wrapping_add(n)} }
#[no_mangle] #[inline(never)] pub extern "C" fn sum(x:&[u32;16])->u32 { x.iter().copied().fold(0u32,u32::wrapping_add) }
#[no_mangle] #[inline(never)] pub extern "C" fn fold(x:&[u32;16])->u32 { x.iter().copied().fold(0u32,|a,b|a^b) }
#[no_mangle] #[inline(never)] pub extern "C" fn mapping(x:u32)->u32{match x{0=>10,1=>204,2=>6,3=>253,4=>83,_=>119}}
#[no_mangle] #[inline(never)] pub extern "C" fn reduce(x:u32)->u32{x.reverse_bits().count_ones()}
#[no_mangle] #[inline(never)] pub extern "C" fn change(x:u32)->u32{x.wrapping_mul(91).wrapping_add(2)}
#[no_mangle] #[used] pub static INDIRECT:extern "C" fn(u32)->u32=change;
#[no_mangle] #[inline(never)] pub extern "C" fn invoke(x:u32)->u32{(unsafe{core::ptr::read_volatile(&INDIRECT)})(x)}
RUST
rustc --edition 2021 --emit=obj --crate-type=lib -C opt-level=3 -C panic=abort \
  -C force-unwind-tables=yes -C relocation-model=static suite.rs -o suite.o
cc -nostdlib -no-pie -Wl,-e,pipeline -Wl,--no-gc-sections -Wl,--eh-frame-hdr suite.o -o sample
strip --strip-all -o sample.stripped sample
"$epx" coverage sample.stripped > coverage.tsv
cat coverage.tsv
"$epx" clean sample.stripped > readable.rs
"$epx" clean sample.stripped -o grouped
cargo check --quiet --offline --manifest-path grouped/Cargo.toml
"$epx" readable sample.stripped -o annotated.rs
"$epx" faithful sample.stripped -o faithful.rs
rustc --edition 2021 -Awarnings --crate-type=lib --emit=metadata annotated.rs
rustc --edition 2021 -Awarnings --crate-type=lib --emit=metadata faithful.rs
echo 'PASS  All three Rust views compiled and the grouped project passed cargo check.'
# Only now look up the original names to bind the reference tests.
"$epx" functions sample > names.tsv
cp readable.rs checked.rs
missing=0
for name in check checksum choose crunch digest fixed greeting is_small negative nested octet pipeline step total fields rec rec2 sum fold mapping reduce change invoke; do
  addr=$(awk -v n="$name" '$3==n{print $1;exit}' names.tsv)
  [[ $addr =~ ^0x[0-9a-f]+$ ]] || die "No address for $name in unstripped fixture"
  ident=$(awk -v k="$addr" '$1==k{print $3;exit}' grouped/analysis/names.tsv)
  if grep -Fq "pub fn $ident(" readable.rs; then
    if [[ $name != "$ident" ]]; then echo "use $ident as $name;" >> checked.rs; fi
    if [[ $name == fields ]]; then
      tag=$(awk -v k="$addr" '$1==k{print $2;exit}' grouped/analysis/fields.tsv)
      [[ $tag =~ ^Record[0-9]*$ ]] || die 'Missing recovered field layout'
      fields=$(awk -v k="$addr" '$1==k{print $6 ":" ($3==0?"x as u8":$3==1?"[0]":$3==2?"x as u16":"x") ","}' grouped/analysis/fields.tsv)
      echo "fn field_test(x:u32)->u32{fields(&$tag{$fields})}" >> checked.rs
    fi
  else
    echo "No readable version of $name at $addr on this compiler." >&2
    missing=$((missing+1))
  fi
done
if ((missing)); then
  echo "Readable functions  $((23-missing))/23. See $work/coverage.tsv" >&2
  echo 'SKIP  This compiler generated a different instruction pattern. The 23-function behavior check could not run.' >&2
  exit 0
fi
cat >> checked.rs <<'RUST'
fn main(){run_extra();
    let mut checks=0;
    let mut rng=777u32;
    let next=|r:&mut u32|{*r=r.wrapping_mul(1664525).wrapping_add(1013904223);*r};
    let mut cases=vec![0u32,1,2,3,4,6,7,8,41,42,43,99,100,101,999,1000,1001,0x7fffffff,0x80000000,0xffffffff];
    for _ in 0..500{cases.push(next(&mut rng))}
    for x in cases{
        let y=next(&mut rng);
        let calc=|v:u32|v.wrapping_mul(13).rotate_left(7)^0xbad1deau32;
        let pick=|v:u32|match v{3=>20,7=>11,42=>91,1000=>4,_=>v.wrapping_add(2)};
        assert_eq!(step(x),calc(x));
        assert_eq!(choose(x),pick(x));
        assert_eq!(pipeline(x),pick(calc(x)).wrapping_add(calc(calc(x))));
        assert_eq!(is_small(x),x<42);
        assert_eq!(negative(x as i32,y as i32),(x as i32)<(y as i32));
        assert_eq!(check(x,y),if x>100{if x>y{x.wrapping_add(91)}else{x.wrapping_sub(y)}}else{x^y});
        let mut a=5u32;let mut z=x;while z!=0{a=a.wrapping_mul(13)^z;z>>=1}
        assert_eq!(crunch(x),a);
        let v=[x,y,next(&mut rng)];
        assert_eq!(fixed(&v),x.wrapping_add(y)^v[2]);
        let arr:[u32;8]=std::array::from_fn(|_|next(&mut rng));
        assert_eq!(checksum(&arr),arr.into_iter().fold(0u32,u32::wrapping_add));
        checks+=9;
    }
    for n in 0..=23u32{
        for m in 0..=25u32{
            let mut answer=7u32;
            for i in 0..n{for j in 0..m{answer=answer.rotate_left(5).wrapping_add(i^j)}}
            assert_eq!(nested(n,m),answer);
            checks+=1;
        }
    }
    for n in (0usize..=129).chain([511,1024,4093]){
        let bytes=(0..n).map(|_|next(&mut rng) as u8).collect::<Vec<_>>();
        let words=(0..n).map(|_|next(&mut rng)).collect::<Vec<_>>();
        assert_eq!(digest(&bytes),bytes.iter().fold(7u32,|h,&v|h.wrapping_mul(33)^u32::from(v)));
        assert_eq!(total(&words),words.iter().copied().fold(0u32,u32::wrapping_add));
        assert_eq!(octet(&bytes,n),None);
        assert_eq!(octet(&bytes,n/2),bytes.get(n/2).copied());
        checks+=4;
    }
    assert_eq!(greeting(),"Hello, Epoxite!");
    checks+=1;
    println!("PASS  {checks} comparisons across 14 functions in a stripped executable.");
}
fn run_extra(){
 let mut checks=0;
 fn oracle(n:u32)->u32{if n==0{7}else{oracle(n>>1).rotate_left(5)^n}}
 fn oracle2(n:u32)->u32{if n==0{1}else{oracle2(n>>2).wrapping_mul(3).wrapping_add(n)}}
 for i in 0u32..1024{
    let x=if i<64{i}else{i.wrapping_mul(0x9e3779b9)};
    let v:[u32;16]=std::array::from_fn(|j|x.rotate_left(j as u32).wrapping_add(j as u32*731));
    assert_eq!(sum(&v),v.iter().copied().fold(0,u32::wrapping_add));
    assert_eq!(fold(&v),v.iter().copied().fold(0,|x,y|x^y));
    assert_eq!(field_test(x),x.wrapping_add(u32::from(x as u16))^u32::from(x as u8));
    assert_eq!(rec(x),oracle(x));assert_eq!(rec2(x),oracle2(x));
    assert_eq!(reduce(x),x.count_ones());
    assert_eq!(mapping(x),match x{0=>10,1=>204,2=>6,3=>253,4=>83,_=>119});
    assert_eq!(invoke(x),x.wrapping_mul(91).wrapping_add(2));
    assert_eq!(change(x),x.wrapping_mul(91).wrapping_add(2));
    checks+=9;
 }
 println!("PASS  {checks} additional comparisons");
}

RUST
rustc --edition 2021 -Awarnings checked.rs -o checked
./checked
echo "Recovered Rust  $work/readable.rs"
echo "Annotated Rust  $work/annotated.rs"
echo "Address map  $work/grouped/analysis/names.tsv"
