//! Compose unsigned scalar operations emitted as multiple instructions.
//! Relocations, incomplete functions and other ABIs are filtered by the caller.
use super::*;

fn literal(v: u32) -> String {
    if v < 256 {
        v.to_string()
    } else {
        format!("0x{:04X}_{:04X}", v >> 16, v & 65535)
    }
}
fn scaled(x: &str, k: u32) -> String {
    if k > i32::MAX as u32 {
        format!("{x}.wrapping_mul({}).wrapping_neg()", k.wrapping_neg())
    } else {
        format!("{x}.wrapping_mul({k})")
    }
}

// With h = high32(x*m), h + ((x-h) >> 1) computes floor((x+h)/2)
// without overflow. The effective reciprocal therefore has 33 bits.
// Require the approximation error to stay below one residue unit at MAX.
fn corrected(m: u32, shift: u32) -> Option<u32> {
    if shift >= 32 {
        return None;
    }
    let wide = (1u128 << 32) + u128::from(m);
    let scale = 1u128 << (33 + shift);
    let d = scale.div_ceil(wide);
    (d >= 2 && d <= u32::MAX as u128 && (d * wide - scale) * (u32::MAX as u128) < scale)
        .then_some(d as u32)
}
fn magic(a: &[u32]) -> Option<String> {
    let [lo, hi, 0x9ba87c08, rest @ ..] = a else {
        return None;
    };
    if lo & !0x1fffe0 != 0x52800008 || hi & !0x1fffe0 != 0x72a00008 {
        return None;
    }
    let m = imm16(*lo) | (imm16(*hi) << 16);
    let tail = match rest {
        [0xd360fd08, 0x4b080009, 0x0b490508, t @ ..]
        | [0xcb488009, 0x53017d29, 0x8b488128, t @ ..] => t,
        _ => return None,
    };
    let (constant, tail) = match tail {
        [mov, t @ ..] if mov & !0x1fffe0 == 0x52800009 => (Some(imm16(*mov)), t),
        t => (None, t),
    };
    let (&shift, t) = tail.split_first()?;
    if shift & !0x7c00 == 0x4a480120 && t.is_empty() {
        let d = corrected(m, (shift >> 10) & 31)?;
        return Some(word(format!("(x / {d}) ^ {}", literal(constant?))));
    }
    if shift & !0x1f0000 != 0x53007d08 {
        return None;
    }
    let d = corrected(m, (shift >> 16) & 31)?;
    let (op, reg, t) = match t {
        [0x1b098108, t @ ..] if constant == Some(d) => ("%", None, t),
        _ => ("/", constant, t),
    };
    let x = format!("(x {op} {d})");
    let (k, t) = match t {
        [mov, t @ ..] if mov & !0x1fffe0 == 0x52800009 => (Some(imm16(*mov)), t),
        _ => (reg, t),
    };
    Some(word(match *t {
        [] => format!("x {op} {d}"),
        [0x1b097d00] => scaled(&x, k?),
        [0x4a090100] => format!("{x} ^ {}", literal(k?)),
        [i] if i & !0x3ffc00 == 0x11000100 => format!("{x}.wrapping_add({})", imm12(i)),
        [i] if i & !0x3ffc00 == 0x51000100 => format!("{x}.wrapping_sub({})", imm12(i)),
        [i] if i & !0x7c00 == 0x13880100 => format!("{x}.rotate_right({})", (i >> 10) & 31),
        _ => return None,
    }))
}
pub(super) fn arm(a: &[u32]) -> Option<String> {
    let a = a.strip_suffix(&[0xd65f03c0])?;
    if a.is_empty() || a.len() > 16 {
        return None;
    }
    if a.get(2) == Some(&0x9ba87c08) {
        return magic(a);
    }
    if let [op] = *a {
        // UBFIZ masks the input first. UBFM's non-wrapping form is UBFX.
        if op & !0x1f7c00 != 0x53000000 {
            return None;
        }
        let (r, s) = ((op >> 16) & 31, (op >> 10) & 31);
        if r <= s {
            return None;
        }
        return Some(word(format!(
            "(x & {}) << {}",
            literal((1 << (s + 1)) - 1),
            32 - r
        )));
    }
    // Local default for sign-neutral word operations. No sign extension,
    // arithmetic shift or signed comparison may enter this path.
    if !a.iter().any(|op| {
        matches!(
            op & 0xffe00000,
            0x12800000 | 0x1e200000 | 0x31000000 | 0x0a000000
        )
    }) {
        return None;
    }
    #[derive(Clone)]
    enum Val {
        K(u32),
        X(String),
    }
    use Val::*;
    let mut reg: [Option<Val>; 18] = Default::default();
    reg[0] = Some(X("x".into()));
    let mut lane = None;
    let mut stage = 0;
    let mut used = false;
    for (pos, &op) in a.iter().enumerate() {
        let (d, n, m) = (
            (op & 31) as usize,
            ((op >> 5) & 31) as usize,
            ((op >> 16) & 31) as usize,
        );
        let x = |r: usize| match reg.get(r)?.as_ref()? {
            X(s) => Some(s.clone()),
            _ => None,
        };
        let k = |r: usize| match reg.get(r)?.as_ref()? {
            K(k) => Some(*k),
            _ => None,
        };
        let value = if op & !0x1fffff == 0x52800000 {
            K(imm16(op))
        } else if op & !0x1fffff == 0x12800000 {
            K(!imm16(op))
        } else if op & !0x1fffff == 0x72a00000 {
            K((k(d)? & 65535) | (imm16(op) << 16))
        } else if op & !0x3ff == 0x1e270000 && d == 0 && stage == 0 {
            lane = Some(x(n)?);
            stage = 1;
            continue;
        } else if op == 0x0e205800 && stage == 1 {
            stage = 2;
            continue;
        } else if op == 0x0e31b800 && stage == 2 {
            stage = 3;
            continue;
        } else if op & !31 == 0x1e260000 && stage == 3 {
            stage = 0;
            used = true;
            X(format!("{}.count_ones()", lane.take()?))
        } else if op & !0x3fffe0 == 0x7100001f
            && d == 31
            && stage == 0
            && pos + 2 == a.len()
            && used
        {
            let cmp = match a[pos + 1] {
                0x1a9f97e0 => ">",
                0x1a9f87e0 => "<=",
                0x1a9f17e0 => "==",
                0x1a9f07e0 => "!=",
                _ => return None,
            };
            return Some(scalar(
                "x: u32",
                "bool",
                format!("{} {cmp} {}", x(n)?, imm12(op)),
            ));
        } else if op & !0x3fffff == 0x51000000
            && d < 18
            && stage == 0
            && pos + 3 == a.len()
            && a[pos + 2] == 0x1a9f27e0
            && a[pos + 1] & !0x3ffc00 == 0x3100001f | (d as u32) << 5
        {
            let limit = imm12(a[pos + 1]);
            if limit == 0 {
                return None;
            }
            // (x - delta) + limit has no carry iff x + (limit - delta) >= limit.
            let delta = imm12(op);
            let e = if delta > limit {
                format!("{}.wrapping_sub({})", x(n)?, delta - limit)
            } else if limit > delta {
                format!("{}.wrapping_add({})", x(n)?, limit - delta)
            } else {
                x(n)?
            };
            return Some(scalar("x: u32", "bool", format!("{e} > {}", limit - 1)));
        } else if op & !0x3fffff == 0x11000000 {
            X(format!("{}.wrapping_add({})", x(n)?, imm12(op)))
        } else if op & !0x1f7fff == 0x13800000 && m == n {
            X(format!("{}.rotate_right({})", x(n)?, (op >> 10) & 31))
        } else {
            let c = k(m)?;
            let s = x(n)?;
            used |= c > i32::MAX as u32 || (op & !0x1f03ff == 0x4a000000 && s.contains(" & "));
            X(match op & !0x1f03ff {
                0x0a000000 => format!("({s} & {})", literal(c)),
                0x4a000000 => format!("({s} ^ {})", literal(c)),
                0x2a000000 => format!("({s} | {})", literal(c)),
                0x1b007c00 => scaled(&s, c),
                _ => return None,
            })
        };
        *reg.get_mut(d)? = Some(value);
    }
    if stage != 0 || !used {
        return None;
    }
    let X(body) = reg[0].take()? else { return None };
    if body == "x" {
        return None;
    }
    // Strip only the outer pair emitted by the final binary operation.
    let last = *a.last()? & !0x1f03ff;
    if a.last()? & 31 == 0 && matches!(last, 0x0a000000 | 0x4a000000 | 0x2a000000) {
        return Some(word(body.strip_prefix('(')?.strip_suffix(')')?));
    }
    Some(word(body))
}

// LLVM computes a 33-bit reciprocal on x86_64 with a sign-extended
// imm32 IMUL. The high bit must be clear for an unsigned product.
// Return the register holding the result along with the expression.
fn quotient(c: &mut Code) -> Option<(u8, String)> {
    c.expect(&[0x89, 0xf8])?;
    let via_ecx = c.matches(&[0x89, 0xf9]);
    c.expect(&[0x48, 0x69, if via_ecx { 0xc9 } else { 0xc0 }])?;
    let m = c.u32()?;
    if m > i32::MAX as u32 {
        return None;
    }
    c.expect(&[0x48, 0xc1, if via_ecx { 0xe9 } else { 0xe8 }, 32])?;
    let (shift, reg, rem) = if via_ecx {
        c.expect(&[0x89, 0xfa, 0x29, 0xca, 0xd1, 0xea, 0x01, 0xca, 0xc1, 0xea])?;
        (c.u8()?, 0, Some((&[0x6b, 0xca][..], &[0x29, 0xc8][..])))
    } else {
        let saved = c.matches(&[0x89, 0xf9]);
        if saved && c.matches(&[0x29, 0xc1, 0xd1, 0xe9, 0x01, 0xc1, 0xc1, 0xe9]) {
            (c.u8()?, 7, Some((&[0x6b, 0xc1][..], &[0x29, 0xc7][..])))
        } else {
            c.expect(&[0x29, 0xc7, 0xd1, 0xef, 0x01])?;
            let reg = match c.u8()? {
                0xf8 if !saved => 0,
                0xc7 => 7,
                _ => return None,
            };
            c.expect(&[0xc1, 0xe8 + reg])?;
            let s = c.u8()?;
            if !saved {
                (s, reg, None)
            } else if reg == 7 {
                (
                    s,
                    0,
                    Some((&[0x6b, 0xc7][..], &[0xf7, 0xd8, 0x01, 0xc8][..])),
                )
            } else {
                return None;
            }
        }
    };
    let d = corrected(m, shift.into())?;
    if let Some((mul, sub)) = rem {
        c.expect(mul)?;
        if c.u8()? as i8 as i32 as u32 != d {
            return None;
        }
        c.expect(sub)?;
        Some((reg, format!("(x % {d})")))
    } else {
        Some((reg, format!("(x / {d})")))
    }
}

fn count_test(mut c: Code) -> Option<String> {
    let s = if c.matches(&[0x83, 0xc7]) {
        format!("x.wrapping_add({})", c.u8()? as i8 as i32 as u32)
    } else if c.matches(&[0x81, 0xf7]) {
        format!("(x ^ {})", literal(c.u32()?))
    } else if c.matches(&[0xc1, 0xc7]) {
        let n = c.u8()? & 31;
        c.expect(&[0xff, 0xc7])?;
        format!("x.rotate_left({n}).wrapping_add(1)")
    } else {
        "x".into()
    };
    // Parallel bit counts accumulated in pairs, nibbles, then bytes.
    c.expect(&[
        0x89, 0xf8, 0xd1, 0xe8, 0x25, 0x55, 0x55, 0x55, 0x55, 0x29, 0xc7,
    ])?;
    c.expect(&[
        0x89, 0xf8, 0x25, 0x33, 0x33, 0x33, 0x33, 0xc1, 0xef, 2, 0x81, 0xe7, 0x33, 0x33, 0x33,
        0x33, 0x01, 0xc7,
    ])?;
    c.expect(&[
        0x89, 0xf8, 0xc1, 0xe8, 4, 0x01, 0xf8, 0x25, 15, 15, 15, 15, 0x69, 0xc0, 1, 1, 1, 1, 0xc1,
        0xe8, 24, 0x83, 0xf8,
    ])?;
    let k = c.u8()? as i8 as i32 as u32;
    c.expect(&[0x0f])?;
    let op = match c.u8()? {
        0x93 => ">=",
        0x92 => "<",
        0x94 => "==",
        0x95 => "!=",
        0x96 => "<=",
        0x97 => ">",
        _ => return None,
    };
    c.expect(&[0xc0, 0xc3])?;
    c.finish()?;
    Some(scalar(
        "x: u32",
        "bool",
        format!("{s}.count_ones() {op} {k}"),
    ))
}
pub(super) fn intel(mut c: Code) -> Option<String> {
    // LEA without a base register, followed by a flag-independent bit mask.
    if c.matches(&[0x8d, 4]) {
        let sib = c.u8()?;
        if sib & 63 != 0x3d {
            return None;
        }
        let scale = 1u32 << (sib >> 6);
        let bias = c.u32()?;
        let op = match c.u8()? {
            0x0d => "|",
            0x25 => "&",
            0x35 => "^",
            _ => return None,
        };
        let mask = c.u32()?;
        c.expect(&[0xc3])?;
        c.finish()?;
        let mut x = scaled("x", scale);
        if bias != 0 {
            x = format!("({x}).wrapping_add({bias})")
        }
        return Some(word(format!("{x} {op} {}", literal(mask))));
    }
    if let Some(out) = count_test(c) {
        return Some(out);
    }
    let (r, x) = if c.matches(&[0x89, 0xf8, 0xf7, 0xd0]) {
        (0, "(!x)".to_owned())
    } else if c.matches(&[0xf7, 0xd7]) {
        (7, "(!x)".to_owned())
    } else if c.bytes.starts_with(&[0x69, 0xc7]) {
        if i32::from_le_bytes(c.bytes.get(2..6)?.try_into().ok()?) >= 0 {
            return None;
        }
        (7, "x".to_owned())
    } else {
        quotient(&mut c)?
    };
    let expr = if c.matches(&[0x69, 0xc0 + r]) {
        scaled(&x, c.u32()?)
    } else if r != 0 {
        return None;
    } else if c.matches(&[0x05]) {
        format!("{x}.wrapping_add({})", c.u32()?)
    } else if c.matches(&[0x35]) {
        format!("{x} ^ {}", literal(c.u32()?))
    } else if c.matches(&[0xc1, 0xc0]) {
        format!("{x}.rotate_left({})", c.u8()? & 31)
    } else if c.matches(&[0xc1, 0xc8]) {
        format!("{x}.rotate_right({})", c.u8()? & 31)
    } else {
        x.trim_start_matches('(').trim_end_matches(')').to_owned()
    };
    c.expect(&[0xc3])?;
    c.finish()?;
    Some(word(expr))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn constant_division_requires_a_proof() {
        for d in [7u32, 19, 31, 97, 487, 65521] {
            let s = d.ilog2();
            let scale = 1u128 << (33 + s);
            let m = scale.div_ceil(d as u128) as u32;
            assert_eq!(corrected(m, s), Some(d));
            assert_ne!(corrected(m - 1, s), Some(d));
        }
    }
    #[test]
    fn validate_count_sequence() {
        let mut a = [
            0x1e270000, 0x0e205800, 0x0e31b800, 0x1e260008, 0x11083100, 0xd65f03c0,
        ];
        assert!(arm(&a).unwrap().contains("count_ones().wrapping_add(524)"));
        a[2] ^= 1;
        assert!(arm(&a).is_none());
    }
}

#[cfg(test)]
mod x64_tests {
    use super::*;
    fn lift(bytes: &[u8]) -> Option<String> {
        intel(Code { bytes, at: 0 })
    }
    #[test]
    fn check_full_reciprocal_and_mul_sign() {
        let a = [
            0x89, 0xf8, 0x48, 0x69, 0xc0, 0x25, 0x49, 0x92, 0x24, 0x48, 0xc1, 0xe8, 32, 0x29, 0xc7,
            0xd1, 0xef, 0x01, 0xf8, 0xc1, 0xe8, 2, 5, 0x65, 1, 0, 0, 0xc3,
        ];
        assert!(lift(&a).unwrap().contains("(x / 7).wrapping_add(357)"));
        for (i, v) in [(8, 0xa4), (5, 0x24), (21, 32), (27, 0x90)] {
            let mut b = a;
            b[i] = v;
            assert!(lift(&b).is_none())
        }
        for n in 0..a.len() {
            assert!(lift(&a[..n]).is_none())
        }
    }
    #[test]
    fn complement_is_a_word() {
        assert_eq!(
            lift(&[0x89, 0xf8, 0xf7, 0xd0, 0xc1, 0xc0, 27, 0xc3]),
            Some(word("(!x).rotate_left(27)"))
        );
        assert!(lift(&[0x89, 0xf8, 0xf7, 0xd0, 0xc1, 0xc0, 27, 0xc3, 0x01]).is_none());
    }
}
