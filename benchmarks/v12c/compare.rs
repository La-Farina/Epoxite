mod reference;
include!("translated.rs");
fn main() {
    let mut checks = 0usize;
    macro_rules! eq {
        ($a:expr,$b:expr) => {{
            assert_eq!($a, $b, "{}", stringify!($a));
            checks += 1
        }};
    }
    macro_rules! both {($arm:ident,$amd:ident,$want:expr,$($arg:expr),+)=>{{
        eq!($arm::raw_entry($($arg),+),$want);
        eq!($amd::raw_entry($($arg),+),$want);
    }}}
    for s in [
        "",
        "a",
        "a\0b",
        "z\u{7f}\u{80}\u{7ff}\u{800}\u{ffff}\u{10000}\u{10ffff}",
        "水🍎e\u{301}",
        "🦀caffè",
    ] {
        for i in (0..=s.len() + 2).chain([usize::MAX]) {
            both!(
                aarch64_boundary,
                x86_64_boundary,
                s.is_char_boundary(i),
                s,
                i
            );
            both!(aarch64_chop, x86_64_chop, s.get(..i), s, i);
            both!(aarch64_tail_text, x86_64_tail_text, s.get(i..), s, i);
            both!(
                aarch64_byte_head,
                x86_64_byte_head,
                s.as_bytes().get(..i),
                s.as_bytes(),
                i
            );
            both!(
                aarch64_skip,
                x86_64_skip,
                s.as_bytes().get(i..),
                s.as_bytes(),
                i
            );
        }
        let (mut original, mut arm, mut amd) = (s.to_owned(), s.to_owned(), s.to_owned());
        for _ in 0..=s.chars().count() {
            let expected = original.pop();
            eq!(aarch64_pop_text::raw_entry(&mut arm), expected);
            eq!(x86_64_pop_text::raw_entry(&mut amd), expected);
            eq!(&original, &arm);
            eq!(&original, &amd);
        }
    }
    for n in 0..=128usize {
        for seed in [0u32, 1, u32::MAX, 0x76543210] {
            let mut d: Vec<u32> = (0..n as u32)
                .map(|x| seed.wrapping_add(x.wrapping_mul(65537)))
                .collect();
            for rev in [false, true] {
                if rev {
                    d.reverse()
                }
                both!(
                    aarch64_row_squares,
                    x86_64_row_squares,
                    reference::row_squares(&d),
                    &d
                );
                both!(
                    aarch64_first_six,
                    x86_64_first_six,
                    d.iter().take(6).copied().fold(0u32, u32::wrapping_add),
                    &d
                );
                both!(aarch64_middle, x86_64_middle, reference::middle(&d), &d);
                both!(aarch64_ordered, x86_64_ordered, reference::ordered(&d), &d);
                both!(
                    aarch64_descending,
                    x86_64_descending,
                    reference::descending(&d),
                    &d
                );
                eq!(
                    x86_rev::raw_entry(&d),
                    d.iter().rev().fold(0u32, |a, b| a.rotate_left(3) ^ b)
                );
                eq!(
                    x86_middle::raw_entry(&d),
                    d.get(n / 2).copied().unwrap_or(0)
                );
                eq!(
                    aarch64_row_cost::raw_entry(&d),
                    d.iter()
                        .fold(0u32, |a, x| a.wrapping_add(*x).wrapping_add(3))
                );
                let mut bytes = d.iter().map(|&x| x as u8).collect::<Vec<_>>();
                if n > 1 && rev {
                    bytes[n - 2..].copy_from_slice(b"::")
                }
                if n > 3 {
                    bytes[0] = 47;
                    bytes[n - 3] = 47;
                }
                both!(
                    aarch64_has_marker,
                    x86_64_has_marker,
                    reference::has_marker(&bytes),
                    &bytes
                );
                both!(
                    aarch64_last_slash,
                    x86_64_last_slash,
                    reference::last_slash(&bytes),
                    &bytes
                );
                both!(
                    aarch64_byte_total,
                    x86_64_byte_total,
                    reference::byte_total(&bytes),
                    &bytes
                );
                eq!(
                    aarch64_high_bytes::raw_entry(&bytes),
                    reference::high_bytes(&bytes)
                );
                eq!(aarch64_below_ascii::raw_entry(&bytes), bytes.is_ascii());
                eq!(
                    aarch64_fourth_char::raw_entry(&bytes),
                    bytes.get(3).copied()
                );
                macro_rules! pop {
                    ($arm:ident,$amd:ident,$v:expr) => {{
                        let mut expected = $v;
                        let (mut a, mut b) = (expected.clone(), expected.clone());
                        let value = expected.pop();
                        eq!($arm::raw_entry(&mut a), value);
                        eq!($amd::raw_entry(&mut b), value);
                        eq!(a, expected);
                        eq!(b, expected);
                    }};
                }
                pop!(aarch64_take, x86_64_take, bytes);
                pop!(
                    aarch64_take16,
                    x86_64_take16,
                    d.iter().map(|&x| x as u16).collect::<Vec<_>>()
                );
                pop!(aarch64_take32, x86_64_take32, d.clone());
            }
        }
    }
    for x in (0..=1024u32)
        .chain((0..=31).flat_map(|i| [1u32 << i, u32::MAX - i]))
        .chain((0..4096u32).map(|i| i.wrapping_mul(0x9e3779b9)))
    {
        both!(aarch64_grade, x86_64_grade, reference::grade(x), x);
        both!(aarch64_row_block, x86_64_row_block, x / 24, x);
        both!(aarch64_clock_minute, x86_64_clock_minute, x % 60, x);
        both!(
            aarch64_single_bit,
            x86_64_single_bit,
            x.is_power_of_two(),
            x
        );
        eq!(aarch64_unit_width::raw_entry(x), reference::unit_width(x));
        eq!(aarch64_bit_total::raw_entry(x), x.count_ones());
        eq!(x86_single::raw_entry(x), u32::from(x.is_power_of_two()));
        eq!(x86_field::raw_entry(x), (x & 255) * 55);
        eq!(x86_align::raw_entry(x), x.wrapping_add(31) & !31);
        for y in [0, 1, !x, x, u32::MAX] {
            both!(
                aarch64_center,
                x86_64_center,
                ((x as u64 + y as u64) / 2) as u32,
                x,
                y
            );
            eq!(x86_mask::raw_entry(x, y), x & !y);
            eq!(x86_rem_or::raw_entry(x, y), x.checked_rem(y).unwrap_or(0));
            eq!(
                x86_same::raw_entry(x as i32, y as i32),
                u32::from((x ^ y) >> 31 == 0)
            );
            eq!(x86_opposite::raw_entry(x as i32, y as i32), (x ^ y) >> 31);
        }
    }
    println!(
        "PASS  1.2c slice, Unicode, vector, dispatch and arithmetic fixtures, {checks} comparisons"
    );
}
