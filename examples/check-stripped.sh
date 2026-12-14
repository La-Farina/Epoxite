#!/usr/bin/env bash
# Builds only bundled fixtures. The stripped ELF contains no real process startup
# and is analysis input only. Only run the generated test harness on the host.
set -euo pipefail
die(){ printf 'Epoxite test failed. %s\n' "$*" >&2; exit 1; }
for t in rustc cargo cc strip awk grep mktemp sed realpath; do command -v "$t" >/dev/null || die "Missing $t"; done
epx=${EPOXITE_BIN:-$HOME/.local/bin/epoxite}
[[ -x $epx && $("$epx" --version) == 'Epoxite 1.1b' ]] || die 'Install Epoxite 1.1b first.'
epx=$(realpath -- "$epx")
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-stripped.XXXXXXXX")
cd "$work"
echo "Stripped test folder  $work"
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
RUST
rustc --edition 2021 --emit=obj --crate-type=lib -C opt-level=s -C panic=abort \
  -C force-unwind-tables=yes -C relocation-model=static suite.rs -o suite.o
cc -nostdlib -no-pie -Wl,-e,pipeline -Wl,--no-gc-sections -Wl,--eh-frame-hdr suite.o -o sample
strip --strip-all -o sample.stripped sample
"$epx" coverage sample.stripped > coverage.tsv
cat coverage.tsv
"$epx" clean sample.stripped > readable.rs
"$epx" clean sample.stripped -o grouped
cargo check --quiet --offline --manifest-path grouped/Cargo.toml
# Only now look up the original names to bind the reference tests.
"$epx" functions sample > names.tsv
cp readable.rs checked.rs
missing=0
for name in check checksum choose crunch digest fixed greeting is_small negative nested octet pipeline step total; do
  addr=$(awk -v n="$name" '$3==n{print $1;exit}' names.tsv)
  [[ $addr =~ ^0x[0-9a-f]+$ ]] || die "No address for $name in unstripped fixture"
  ident=$(awk -v k="$addr" '$1==k{print $3;exit}' grouped/analysis/names.tsv)
  if grep -Fq "pub fn $ident(" readable.rs; then
    if [[ $name != "$ident" ]]; then echo "use $ident as $name;" >> checked.rs; fi
  else
    echo "No readable version of $name at $addr on this compiler." >&2
    missing=$((missing+1))
  fi
done
if ((missing)); then
  echo "Readable functions  $((14-missing))/14. See $work/coverage.tsv" >&2
  die 'Compiler output differs from supported patterns. Full behavior test skipped.'
fi
cat >> checked.rs <<'RUST'
fn main(){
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
RUST
rustc --edition 2021 -Awarnings checked.rs -o checked
./checked
echo "Recovered Rust  $work/readable.rs"
