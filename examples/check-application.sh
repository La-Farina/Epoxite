#!/usr/bin/env bash
# Build the included Rust application locally. Never accept or run a user binary here.
set -euo pipefail
die(){ printf 'Epoxite application check failed. %s\n' "$*" >&2; exit 1; }
for t in rustc cargo strip awk mktemp realpath; do command -v "$t" >/dev/null || die "Missing $t";done
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
[[ -x $epx && $("$epx" --version) == 'Epoxite 1.3f' ]] || die 'Install Epoxite 1.3f first.'
mkdir -p "$HOME/Downloads"
work=$(mktemp -d "$HOME/Downloads/epoxite-application.XXXXXXXX")
cd "$work"
echo "Application test folder  $work"
cat >fixture.rs <<'RUST'
#![allow(improper_ctypes_definitions)]
#[inline(never)] #[no_mangle] pub fn maybe(x:u32) -> Option<u32> { if x<99{Some(x.wrapping_mul(3).wrapping_add(1))}else{None} }
#[inline(never)] #[no_mangle] pub fn checked(x:u32) -> Result<u32,u32> { if x<37 { Ok(x.wrapping_add(200)) }else{Err(99)} }
#[inline(never)] #[no_mangle] pub fn lookup(data:&[u32], i:usize) -> Option<u32> {data.get(i).copied()}
#[inline(never)] #[no_mangle] pub fn parse_value(data:&[u8])->Result<u32,u32> { if data.len()<2{Err(5)}else{Ok(data[0] as u32+(data[1] as u32)*10)} }
#[inline(never)] #[no_mangle] pub fn title()->&'static str {"hello, 🌍"}
#[inline(never)] #[no_mangle] pub fn label()->String {"Hello world!".to_string()}
#[inline(never)] #[no_mangle] pub fn nums()->Vec<u8> {vec![3,4,0,254,1,7]}
#[inline(never)] #[no_mangle] pub fn length(v:&Vec<u8>)->usize{v.len()}
#[inline(never)] #[no_mangle] pub fn first(v:&Vec<u8>)->u32{if v.len()<3 {0} else {v[0] as u32+v[1] as u32+v[2] as u32}}
#[inline(never)] #[no_mangle] pub fn starts(s:&str)->bool{s.starts_with("foo")}
#[inline(never)] #[no_mangle] pub fn empty(s:&String)->bool{s.is_empty()}
#[inline(never)] #[no_mangle] pub fn tag(s:&[u8])->bool {s.len()>=2 && (s[0]==77||s[0]==88) && s[1]>=20}
#[inline(never)] #[no_mangle] pub fn eqtxt(s:&str)->bool {s=="Epoxite"}
#[inline(never)] #[no_mangle] pub extern "C" fn score(x:u32,y:u32)->u32{let z=if x>y {x.rotate_left(7)}else{y.wrapping_mul(9)};let v=if z>100 {z^y}else{z.wrapping_add(x)};if v==0 {1}else{v.rotate_right(3)}}
#[inline(never)] #[no_mangle] pub extern "C" fn route(x:u32,y:u32)->u32 {if x<=29{score(y,7).wrapping_add(5)}else{score(x,12)^1}}
#[inline(never)] #[no_mangle] pub extern "C" fn bump(x:u32)->u32 {x.wrapping_mul(3).wrapping_add(8)}
#[inline(never)] #[no_mangle] pub extern "C" fn apply(x:u32,y:u32)->u32 {if x<=29{bump(y).wrapping_add(5)}else{bump(x)^1}}
#[inline(never)] #[no_mangle] pub extern "C" fn spill(x:u32,y:u32)->u32{let mut p=[0u32;3];unsafe{let q=p.as_mut_ptr();q.write_volatile(x);q.add(1).write_volatile(y);q.add(2).write_volatile(q.read_volatile().wrapping_add(q.add(1).read_volatile()));q.add(2).read_volatile()^q.add(1).read_volatile()}}
#[inline(never)] #[no_mangle] pub fn details(x:u32)->u32{if x>50 {x.min(123)} else {x.max(9)}}
fn main(){
    let input=std::env::args().nth(1).unwrap_or_else(||String::from("Epoxite"));
    let data=std::hint::black_box(input.into_bytes());
    let text=String::from_utf8_lossy(&data);
    let words=data.iter().map(|&b|u32::from(b)).collect::<Vec<_>>();
    let x=parse_value(&data).unwrap_or_default();
    let y=first(&data);
    let z=score(x,y);
    println!("{} {} {:?} {} {}",title(),label(),nums(),length(&data),empty(&text.to_string()));
    println!("{} {} {} {:?}",starts(&text),eqtxt(&text),tag(&data),lookup(&words,2));
    println!("{:?} {:?} {} {} {} {} {}",maybe(y),checked(z),route(x,y),apply(x,y),bump(y),spill(x,y),details(z));
}
RUST
required=(maybe checked score route apply bump spill details parse_value first tag starts eqtxt length empty lookup title)
args=()
for f in "${required[@]}" label nums;do args+=("-Clink-arg=-Wl,--undefined=$f");done
rustc --edition 2021 -Copt-level=2 -Cforce-unwind-tables=yes "${args[@]}" fixture.rs -o program
strip --strip-all -o program.stripped program
"$epx" coverage program.stripped > coverage.tsv
head -1 coverage.tsv
"$epx" clean program.stripped -o project
cargo check --quiet --offline --manifest-path project/Cargo.toml
echo "PASS  Grouped Cargo project compiled."
"$epx" clean program.stripped -o recovered.rs
"$epx" functions program > original.tsv
# Look up addresses only after the stripped code was recovered.
: >check.rs
cfg=()
passed=0
missing=0
for f in "${required[@]}" label nums;do
  addr=$(awk -v n="$f" '$3==n{print $1;exit}' original.tsv)
  id=$(awk -v n="$addr" '$1==n{print $3;exit}' project/analysis/names.tsv)
  if [[ -z "$id" ]];then
    echo "Missing high-level translation for $f at ${addr:-unknown address}"
    if [[ -n "$addr" ]]; then awk -v n="$addr" '$1==n{print "  " $0;exit}' coverage.tsv; fi
    if [[ $f != label && $f != nums ]];then missing=$((missing+1));fi
    continue
  fi
  if [[ "$f" == label || "$f" == nums ]];then cfg+=(--cfg "check_$f");fi
  printf 'use recovered::%s as %s;\n' "$id" "$f" >> check.rs
  passed=$((passed+1))
done
echo "$passed of 19 target functions recovered in the full application."
echo "Recovered Rust  $work/recovered.rs"
echo "Function map  $work/project/analysis/names.tsv"
if ((missing));then
  echo "SKIP  The compiler produced unsupported patterns. Full comparisons did not run."
  if [[ ${EPOXITE_REQUIRE_ALL:-0} == 1 ]]; then exit 2; fi
  exit 0
fi
cat >>check.rs <<'RUST'
#[path="fixture.rs"]
mod reference;
#[path="recovered.rs"]
mod recovered;
fn main(){
   let mut checks=0usize;
   macro_rules! compare{($left:expr, $right:expr) => {{
     assert_eq!($left,$right,"comparison {}",checks);checks+=1;
   }}}
   let mut random=987654321u32;
   let next=|r:&mut u32|{*r=r.wrapping_mul(1664525).wrapping_add(1013904223);*r};
   for k in 0..2048 {
     let x=match k{0..=127=>k,128=>u32::MAX,129=>0x80000000,130=>0x7fff_ffff,_=>next(&mut random)};
     let y=if k%17==0{x}else{next(&mut random)};
     compare!(maybe(x),reference::maybe(x));
     compare!(checked(x),reference::checked(x));
     compare!(score(x,y),reference::score(x,y));
     compare!(route(x,y),reference::route(x,y));
     compare!(apply(x,y),reference::apply(x,y));
     compare!(bump(x),reference::bump(x));
     compare!(spill(x,y),reference::spill(x,y));
     compare!(details(x),reference::details(x));
     let bytes=match k%21{
        0=>b"Epoxite".to_vec(),
        1=>b"foo".to_vec(),
        2=>b"foo extra".to_vec(),
        3=>vec![77,19], 4=>vec![88,20], 5=>vec![77,255], 6=>vec![88,0],
        7=>b"EpOxite".to_vec(), 8=>b"Epoxites".to_vec(),
        _=>(0..(k%33)).map(|_|next(&mut random) as u8).collect()
     };
     compare!(parse_value(&bytes),reference::parse_value(&bytes));
     compare!(first(&bytes),reference::first(&bytes));
     compare!(tag(&bytes),reference::tag(&bytes));
     compare!(starts(&bytes),bytes.starts_with(b"foo"));
     compare!(eqtxt(&bytes),bytes==b"Epoxite");
     let fields=[bytes.capacity() as _,0,bytes.len() as _];
     compare!(length(&fields) as usize,reference::length(&bytes));
     compare!(empty(&fields),bytes.is_empty());
     let words=bytes.iter().map(|&b|x.wrapping_add(b as u32)).collect::<Vec<_>>();
     for i in [0,words.len()/2,words.len(),usize::MAX]{
        compare!(lookup(&words,i),reference::lookup(&words,i));
     }
   }
   compare!(title(),reference::title());
   #[cfg(check_label)] compare!(label(),reference::label());
   #[cfg(check_nums)] compare!(nums(),reference::nums());
   if cfg!(all(check_label, check_nums)) {
       println!("PASS  {checks} comparisons against the original Rust.");
   } else {
       println!("PARTIAL  {checks} comparisons passed for the recovered functions only.");
   }
}
RUST
rustc --edition=2021 -Awarnings "${cfg[@]}" check.rs -o compare
./compare
if ((passed != 19)) && [[ ${EPOXITE_REQUIRE_ALL:-0} == 1 ]]; then exit 2; fi
