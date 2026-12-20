#!/usr/bin/env bash
# Cross-check ARM64 code using independent Rust formulas. Raw bytes are
# decoded, never invoked. No native ARM64 tools are required.
set -euo pipefail
epx=$(realpath -- "${EPOXITE_BIN:-$HOME/.local/bin/epoxite}")
source_dir=$(realpath -- "$(dirname -- "$0")")
dir=$(mktemp -d)
trap 'rm -rf -- "$dir"' EXIT
cd "$dir"
while IFS=$'\t' read -r name hex; do
    echo "mod $name {"
    "$epx" --raw aarch64 --hex "$hex" --readable-only || { echo "Failed to decode $name" >&2; exit 1; }
    echo '}'
done <"$source_dir/arm64-v12d.tsv" >check.rs
cat >>check.rs <<'RUST'
fn main(){
    let mut checks=0;
    macro_rules! eq {
        ($f:ident, $want:expr, $($arg:expr),+) => {{
           assert_eq!($f::raw_entry($($arg),+), $want, "{}",stringify!($f));
           checks+=1;
        }};
    }
    let mut seed=0x5a31_53b7u32;
    let mut next=|| {seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);seed};
    let mut values:Vec<_>=(0..=1024u32).chain([i32::MAX as u32,1<<31,u32::MAX-1,u32::MAX]).collect();
    values.extend((0..2500).map(|_|next()));
    for &x in &values {
        eq!(is_even,x%2==0,x);
        eq!(is_aligned,x%32==0,x);
        eq!(sign_palette,if x==0{0}else if x>>31==1{255}else{17},x);
        eq!(parse_digit,if (48..58).contains(&x){Ok(x-48)}else{Err(x)},x);
        eq!(count_tiles,((x as u64)*(x as u64+1)/2)as u32,x);
        eq!(levels,3u32.wrapping_pow(x),x);
        for y in [0,1,x,x.wrapping_add(1),u32::MAX,next()]{
            eq!(is_distinct,x!=y,x as i32,y as i32);
            eq!(modulo_cell,if y==0{0}else{x%y},x,y);
        }
    }
    let (mut a,mut b)=(1u32,1u32);
    for n in 0..=256 {
        eq!(stair_cost,a,n);
        (a,b)=(b,a.wrapping_add(b));
    }
    for n in (0usize..=129).chain([255,256,257,511,512,513,4097]){
        for k in 0..6{
            let mut d:Vec<u8>=(0..n).map(|_|match k {0=>9,1=>0,2=>255,3=>58,_=>next() as u8}).collect();
            if k==4 && n>=2{d[n-2..].fill(58)}
            let w:Vec<u32>=(0..n).map(|i|match k{0=>0,1=>u32::MAX,2=>(i as u32)*2,_=>next()}).collect();
            eq!(greatest_char,d.iter().max().copied(),&d);
            eq!(has_marker,d.windows(2).any(|p|p==b"::"),&d);
            eq!(last_slash,d.iter().rposition(|&b|b==47),&d);
            eq!(separator,d.iter().position(|&b|b==58),&d);
            eq!(tab_width,d.iter().filter(|&&b|b==9).count() as u32,&d);
            eq!(byte_total,d.iter().map(|&x|x as u32).sum::<u32>(),&d);
            eq!(high_bytes,d.iter().map(|&x|(x>>4)as u32).sum::<u32>(),&d);
            eq!(middle,w.get(n/2).copied(),&w);
            eq!(minimum,w.iter().min().copied(),&w);
            eq!(max_height,w.iter().max().copied().unwrap_or(0),&w);
            eq!(all_positive,!w.contains(&0),&w);
            let(mut squares,mut even,mut product,mut cost,mut prefix)=(0u32,0u32,1u32,0u32,0u32);
            for (i,&word) in w.iter().enumerate(){
                squares=squares.wrapping_add(word.wrapping_mul(word));
                if word%2==0{even=even.wrapping_add(word)}
                product=product.wrapping_mul(word);
                cost=cost.wrapping_add(word).wrapping_add(3);
                if i<6 {prefix=prefix.wrapping_add(word)}
            }
            eq!(row_squares,squares,&w);
            eq!(total_even,even,&w);
            eq!(cumulative,product,&w);
            eq!(row_cost,cost,&w);
            eq!(first_six,prefix,&w);
        }
    }
    println!("PASS  ARM64 scalar, range, slice and NEON paths, {checks} comparisons");
}
RUST
rustc --edition 2021 -Awarnings check.rs -o check
./check
