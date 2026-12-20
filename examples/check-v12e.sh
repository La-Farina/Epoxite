#!/usr/bin/env bash
# Decode the supplied instruction streams. Only generated Rust is run.
set -euo pipefail
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
data=$(realpath -- "$(dirname -- "$0")")
dir=$(mktemp -d)
trap 'rm -rf -- "$dir"' EXIT
cd "$dir"
while IFS=$'\t' read -r arch name hex; do
    echo "mod $name {"
    "$epx" --raw "$arch" --hex "$hex" --readable-only || { echo "Failed to decode $name" >&2; exit 1; }
    echo '}'
done <"$data/v12e.tsv" >check.rs
cat >>check.rs <<'RUST'
fn main(){
 let mut checks=0;
 macro_rules! eq {($a:expr,$b:expr)=>{{assert_eq!($a,$b);checks+=1;}}}
 let mut v=1234567u32;
 for n in 0..=512u32 {
  v=v.wrapping_mul(1664525).wrapping_add(1013904223);
  let z=if n%4==0{u32::MAX}else{n};
  macro_rules! record {($m:ident)=>{{
   let inner=$m::Fields0{field_0:z,field_4:v};
   let arg=$m::Envelope0{inner:&inner,field_8:n};
   eq!($m::raw_entry(&arg),z.wrapping_add(v.wrapping_mul(n)));
  }}}
  record!(arm2_field);record!(x2_field);
  macro_rules! tags {($m:ident)=>{{
   eq!($m::raw_entry(&$m::Tagged0::Case0(z)),z.wrapping_add(1));
   eq!($m::raw_entry(&$m::Tagged0::Case1(v)),v.wrapping_mul(3));
   eq!($m::raw_entry(&$m::Tagged0::Other(v)),v);
  }}}
  tags!(arm2_enum1);tags!(x2_enum1);
  for x in [None,Some(v)]{eq!(arm2_enum2::raw_entry(x),x.unwrap_or(777));eq!(x2_enum2::raw_entry(x),x.unwrap_or(777));}
  let x=(v as i32 as f32)*0.00001;
  let y=n as f32-256.5;
  let t=-1.125+x*0.25;
  eq!(a_float::raw_entry(x,y,t).to_bits(),((x+1.)*y-t).abs().sqrt().to_bits());
  eq!(a_fused::raw_entry(x,y,t).to_bits(),x.mul_add(y,t).to_bits());
  eq!(x_float::raw_entry(x as f64,y as f64,t as f64).to_bits(),((x as f64+y as f64)*t as f64).to_bits());
  eq!(i_float::raw_entry(x,y).to_bits(),(x*y).to_bits());
 }
 for n in 0..=64usize{
  let data=(0..n as u32).map(|i|i*97+4).collect::<Vec<_>>();
  macro_rules! vectors {($tr:ident,$fixed:ident,$first:ident,$get:ident,$last:ident)=>{{
   eq!($first::raw_entry(&data),data.first().copied());
   eq!($last::raw_entry(&data),data.last().copied());
   let mut d=data.clone();$fixed::raw_entry(&mut d);eq!(&d[..],&data[..n.min(9)]);
   for j in (0..=67).chain([usize::MAX]){
     eq!($get::raw_entry(&data,j),data.get(j).copied());
     let mut d=data.clone();$tr::raw_entry(&mut d,j);eq!(&d[..],&data[..n.min(j)]);
   }
  }}}
  vectors!(arm2_vec1,arm2_vec2,arm2_vec3,arm2_vec4,arm2_vec5);
  vectors!(x2_vec1,x2_vec2,x2_vec3,x2_vec4,x2_vec5);
 }
 println!("PASS  Nested records, enums, vector access and floating point, {checks} comparisons");
}
RUST
rustc --edition 2021 check.rs -o test
./test
