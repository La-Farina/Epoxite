//! Recognize byte-frequency queries. The scalar comparison establishes the
//! predicate. Vector code must independently implement that same predicate.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Needle {
    Constant(u8),
    Argument,
}
use Needle::*;
fn source(k: Needle, equal: bool) -> String {
    let (args, value) = match k {
        Argument => ("data: &[u8], needle: u8", "needle".to_owned()),
        Constant(b) => (
            "data: &[u8]",
            match b {
                0 => "0".into(),
                9 | 10 | 13 | 32..=126 => format!(
                    "b'{}'",
                    std::ascii::escape_default(b)
                        .map(char::from)
                        .collect::<String>()
                ),
                _ => format!("0x{b:02X}"),
            },
        ),
    };
    let op = if equal { "==" } else { "!=" };
    scalar(
        args,
        "usize",
        format!("data.iter().filter(|&&byte| byte {op} {value}).count()"),
    )
}
fn scalar_tail(c: &mut Code) -> Option<(Needle, bool)> {
    let (key, dst, add) = if c.matches(&[0x31, 0xd2, 0x80, 0x3c, 0x0f]) {
        let k = c.u8()?;
        c.expect(&[0x0f])?;
        (Constant(k), 0xc2, &[0x48, 1, 0xd0])
    } else {
        c.expect(&[0x45, 0x31, 0xc0, 0x38, 0x14, 0x0f, 0x41, 0x0f])?;
        (Argument, 0xc0, &[0x4c, 1, 0xc0])
    };
    let eq = match c.u8()? {
        0x94 => true,
        0x95 => false,
        _ => return None,
    };
    c.expect(&[dst])?;
    c.expect(add)?;
    c.expect(&[0x48, 0xff, 0xc1])?;
    Some((key, eq))
}

pub(super) fn intel(im: &Image, base: u64, mut c: Code) -> Option<String> {
    let small = c.matches(&[0x31, 0xc0]);
    c.expect(&[0x48, 0x85, 0xf6])?;
    let empty = c.jump(0x74)?;
    let bulk = if small {
        c.expect(&[0x31, 0xc9])?;
        None
    } else {
        c.expect(&[0x48, 0x83, 0xfe, 4])?;
        let wide = c.jump(0x73)?;
        c.expect(&[0x31, 0xc9, 0x31, 0xc0])?;
        let rest = c.jump(0xeb)?;
        c.check(empty)?;
        c.expect(&[0x31, 0xc0, 0xc3])?;
        c.check(wide)?;
        c.expect(&[
            0x48, 0xb9, 0xfc, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f, 0x48, 0x21, 0xf1,
        ])?;
        let arg = c.matches(&[0x0f, 0xb6, 0xc2, 0x66, 15, 0x6e, 0xc8, 0x66, 15, 0x60, 0xc9]);
        c.expect(&[0x66, 15, 0xef, 0xc0, 0x31, 0xc0])?;
        let key = if arg {
            Argument
        } else {
            c.expect(&[0x66, 15, 0x6f, 0x0d])?;
            let a = sse::rip(&mut c, base)?;
            if a % 16 != 0 {
                return None;
            }
            let pair = im.constant(a, 8)? & 0xffff;
            im.constant(a.checked_add(8)?, 8)?;
            if pair >> 8 != pair & 255 {
                return None;
            }
            Constant(pair as u8)
        };
        // One 64-bit increment per match. Reject alternate weights.
        c.expect(&[0x66, 15, 0x6f, 0x1d])?;
        let a = sse::rip(&mut c, base)?;
        if a % 16 != 0 || im.constant(a, 8)? != 1 || im.constant(a.checked_add(8)?, 8)? != 1 {
            return None;
        }
        c.expect(&[0x66, 15, 0xef, 0xd2])?;
        c.pad();
        let head = c.at;
        // Two separate 16-bit reads at byte offsets zero and two.
        for i in 0..2 {
            if arg {
                c.expect(&[0x44])?
            }
            c.expect(&[15, 0xb7, (if arg { 4 } else { 0x14 }) + 64 * i, 7])?;
            if i == 1 {
                c.expect(&[2])?
            }
            c.expect(&[0x66])?;
            if arg {
                c.expect(&[0x41])?
            }
            c.expect(&[15, 0x6e, (if arg { 0xe0 } else { 0xe2 }) + 8 * i])?;
        }
        // PCMPEQB followed by widening, replication of the two low
        // predicates into distinct qwords, and a bit mask before PADDQ.
        for i in 0..2 {
            c.expect(&[0x66, 15, 0x74, 0xe1 + 8 * i])?;
            c.expect(&[0x66, 15, 0x60, 0xe4 + 9 * i])?;
            c.expect(&[0xf2, 15, 0x70, 0xe4 + i, 0xd4, 0x66, 15, 0x70, 0xe4, 0xd4])?;
            c.expect(&[0x66, 15, 0xdb, 0xe3, 0x66, 15, 0xd4, 0xd4 - 16 * i])?;
        }
        c.expect(&[0x48, 0x83, 0xc0, 4, 0x48, 0x39, 0xc1])?;
        if c.jump(0x75)? != head {
            return None;
        }
        c.expect(&[
            0x66, 15, 0xd4, 0xc2, 0x66, 15, 0x70, 0xc8, 0xee, 0x66, 15, 0xd4, 0xc8, 0x66, 0x48, 15,
            0x7e, 0xc8,
        ])?;
        let cmp = c.jump(0xeb)?;
        c.check(rest)?;
        Some((key, cmp))
    };
    let loop_at = c.at;
    let (key, eq) = scalar_tail(&mut c)?;
    if let Some((other, cmp)) = bulk {
        if other != key || !eq {
            return None;
        }
        c.check(cmp)?;
    }
    c.expect(&[0x48, 0x39, 0xce])?;
    if c.jump(0x75)? != loop_at {
        return None;
    }
    if small {
        c.check(empty)?
    }
    c.expect(&[0xc3])?;
    c.finish()?;
    Some(source(key, eq))
}

// Each bit denotes one input byte in the current block. Track which
// predicate lanes survive widening and which have reached an accumulator.
#[derive(Clone, Copy)]
enum Lane {
    Unknown,
    Compare,
    Ones,
    Predicate(usize, usize), // first element, number of lanes
    Unit(u32),
    Count(u32),
}
use Lane::*;
fn reg(w: u32, k: u32) -> usize {
    ((w >> k) & 31) as usize
}
fn combine(x: u32, y: u32) -> Option<u32> {
    (x & y == 0).then_some(x | y)
}
fn widen_and_count(mut v: [Lane; 32], body: &[u32], reduce: &[u32], n: usize) -> Option<()> {
    for &w in body {
        let (d, l, r) = (reg(w, 0), reg(w, 5), reg(w, 16));
        if (11..16).contains(&d) {
            return None;
        }
        match w & !0x001f03ff {
            0x4ee08400 => {
                let (Count(0), Unit(mask)) = (v[l], v[r]) else {
                    return None;
                };
                if d != l {
                    return None;
                }
                v[d] = Count(mask);
            }
            0x4e201c00 => {
                let (Predicate(first, 2), Ones) = (v[l], v[r]) else {
                    return None;
                };
                if !matches!(v[d], Unknown | Predicate(..) | Unit(_)) {
                    return None;
                }
                v[d] = Unit(3u32 << first);
            }
            _ => {
                let Predicate(mut first, len) = v[l] else {
                    return None;
                };
                let lanes = match w & !0x400003ff {
                    0x2f08a400 => 16,
                    0x2f10a400 => 8,
                    0x2f20a400 => 4,
                    _ => return None,
                };
                let upper = w & (1 << 30) != 0;
                if !matches!(v[d], Unknown | Predicate(..) | Unit(_)) {
                    return None;
                }
                if len != lanes {
                    return None;
                }
                if upper {
                    first += lanes / 2
                }
                v[d] = Predicate(first, lanes / 2);
            }
        }
    }
    let mut cmp = false;
    for &w in reduce {
        if w == 0xeb09003f && !cmp {
            cmp = true;
            continue;
        }
        if w & !0x001f03ff != 0x4ee08400 {
            return None;
        }
        let (d, l, r) = (reg(w, 0), reg(w, 5), reg(w, 16));
        let (Count(x), Count(y)) = (v[l], v[r]) else {
            return None;
        };
        if (11..16).contains(&d) || x == 0 || y == 0 {
            return None;
        }
        v[d] = Count(combine(x, y)?);
    }
    let Count(bits) = v[0] else { return None };
    (cmp && bits == u32::MAX >> (32 - n)).then_some(())
}

fn broadcast(w: u32, wide: bool) -> Option<Needle> {
    let tag = if wide { 1 << 30 } else { 0 };
    let op = w & !(tag | 31);
    if op == 0x0e010c40 {
        return Some(Argument);
    }
    if op & !0x703e0 != 0x0f00e400 {
        return None;
    }
    Some(Constant((((w >> 11) & 224) | ((w >> 5) & 31)) as u8))
}
fn neon(a: &[u32]) -> Option<Needle> {
    // The branch immediates below select the checked 32-byte, 8-byte and
    // scalar paths, with a separate empty return. Validate the entire CFG.
    if a.len() != 173
        || a[..15]
            != [
                0xb4000101, 0xfc1e0fea, 0x6d0123e9, 0xf100203f, 0x540000c2, 0xaa1f03e9, 0xaa1f03e8,
                0x1400009b, 0xaa1f03e0, 0xd65f03c0, 0xf100803f, 0x54000082, 0xaa1f03e9, 0xaa1f03e8,
                0x1400006e,
            ]
    {
        return None;
    }
    let mut v = [Unknown; 32];
    let mut needle = None;
    // The scalar setup instructions are interleaved with zero initializers.
    for (i, &w) in a.iter().enumerate().take(36).skip(15) {
        let scalar = match i {
            17 => Some(0x52800028),
            20 => Some(0x927d042a),
            23 => Some(0x927be429),
            26 => Some(0x927be42b),
            _ => None,
        };
        if let Some(op) = scalar {
            if w != op {
                return None;
            }
            continue;
        }
        let d = reg(w, 0);
        if d >= 25 || (11..16).contains(&d) || !matches!(v[d], Unknown) {
            return None;
        }
        if w & !31 == 0x6f00e400 {
            v[d] = Count(0)
        } else {
            if needle.is_some() || w & (1 << 30) == 0 {
                return None;
            }
            needle = Some(broadcast(w, true)?);
            v[d] = Compare;
        }
    }
    let needle = needle?;
    if a[36..41] != [0x4e080d19, 0x91004008, 0xad7fed1a, 0xf100816b, 0x91008108] {
        return None;
    }
    v[25] = Ones;
    for i in 0..2 {
        let w = a[41 + i];
        if w & !0x001f0000 != (0x6e208f5a + (i as u32) * 33) {
            return None;
        }
        if !matches!(v[reg(w, 16)], Compare) {
            return None;
        }
        v[26 + i] = Predicate(16 * i, 16);
    }
    if a[103] != 0x54fff7e1
        || a[120..127]
            != [
                0x5ef1b800, 0x9e660008, 0x540005e0, 0xb40004ea, 0x6f00e400, 0x6f00e401, 0xaa0903ea,
            ]
    {
        return None;
    }
    widen_and_count(v, &a[43..103], &a[104..120], 32)?;
    if reg(a[127], 0) != 2 || broadcast(a[127], false)? != needle {
        return None;
    }
    if a[128..139]
        != [
            0x6f00e403, 0x927dec29, 0x6f00e404, 0x4e081d00, 0x52800028, 0x4e080d05, 0xcb090148,
            0x8b0a000a, 0xfc408546, 0xb1002108, 0x2e228cc6,
        ]
    {
        return None;
    }
    let mut v = [Unknown; 32];
    for i in [0, 1, 3, 4] {
        v[i] = Count(0)
    }
    v[2] = Compare;
    v[5] = Ones;
    // The 8-byte load fills only the lower half. First widen those
    // eight predicate bytes before any halfword or high-half operation.
    if a[139] != 0x2f08a4c6 {
        return None;
    }
    v[6] = Predicate(0, 16);
    if a[154] != 0x54fffdc1 {
        return None;
    }
    widen_and_count(v, &a[139..154], &a[155..159], 8)?;
    let cmp = match needle {
        Constant(k) => 0x7100017f | u32::from(k) << 10,
        Argument => 0x6b22017f,
    };
    if a[159..]
        != [
            0x5ef1b800, 0x9e660008, 0x54000100, 0xcb09002a, 0x8b090009, 0x3840152b, cmp,
            0x9a881508, 0xf100054a, 0x54ffff81, 0x6d4123e9, 0xfc4207ea, 0xaa0803e0, 0xd65f03c0,
        ]
    {
        return None;
    }
    Some(needle)
}

pub(super) fn arm(a: &[u32]) -> Option<String> {
    match a {
        [0xaa1f03e8, 0xb40000c1, 0x38401409, cmp, inc, 0xf1000421, 0x54ffff81, 0xaa0803e0, 0xd65f03c0]
            if cmp & !(255 << 10) == 0x7100013f =>
        {
            let eq = match inc {
                0x9a881508 => true,
                0x9a880508 => false,
                _ => return None,
            };
            Some(source(Constant((cmp >> 10) as u8), eq))
        }
        [0xb4000141, 0xaa0003e8, 0xaa1f03e0, 0x12001c49, 0x3840150a, 0x6b09015f, 0x9a801400, 0xf1000421, 0x54ffff81, 0xd65f03c0, 0xaa1f03e0, 0xd65f03c0] => {
            Some(source(Argument, true))
        }
        _ => Some(source(neon(a)?, true)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn neon_needs_a_complete_partition_and_matching_tail() {
        let raw = include_bytes!("../benchmarks/folds/count-aarch64-2.elf");
        let a = raw[0x904..0x904 + 173 * 4]
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
            .collect::<Vec<_>>();
        assert!(arm(&a).unwrap().contains(r"b'\t'"));
        // Overlap two halves, skip a carry, change a branch, or change
        // just one copy of the comparison. None can count the same way.
        for (i, k) in [
            (43, 1 << 30),
            (63, 1),
            (103, 32),
            (127, 32),
            (139, 1 << 30),
            (154, 32),
            (165, 1 << 10),
            (166, 1 << 12),
        ] {
            let mut words = a.clone();
            words[i] ^= k;
            assert!(arm(&words).is_none(), "change at word {i}");
        }
    }
    #[test]
    fn x86_counts_verify_weights_and_the_remaining_bytes() {
        let data = include_bytes!("../benchmarks/folds/count-x86_64-2.elf");
        let mut b = crate::machine::input(
            std::path::Path::new("loop.raw"),
            Some("x86_64"),
            0,
            Some(&[0; 4]),
        )
        .unwrap();
        b.raw = false;
        let check = |bytes: &[u8], table: &[u8]| {
            let mut im = Image::new(&b, 1);
            im.ranges.push((0x402000, table, 4));
            intel(&im, 0x401250, Code { bytes, at: 0 })
        };
        let good = &data[0x1250..0x1250 + 0xb7];
        let table = &data[0x2000..];
        assert!(check(good, table).unwrap().contains(r"b'\t'"));
        let mut bad = table.to_vec();
        bad[8] ^= 1;
        assert!(check(good, &bad).is_none());
        for i in [0x4c, 0x53, 0x5d, 0xa7, 0xb5] {
            let mut f = good.to_vec();
            f[i] ^= 1;
            assert!(check(&f, table).is_none(), "change at byte {i}");
        }
    }
}
