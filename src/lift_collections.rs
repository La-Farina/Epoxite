// Validate the bounds, pointer arithmetic and both return paths together.
// Options of borrowed slices use a null pointer for None. In a String
// the signed-byte test at the split excludes UTF-8 continuation bytes.
use super::*;
const RET: u32 = 0xd65f03c0;
fn split(text: bool, suffix: bool) -> String {
    let (arg, t) = if text {
        ("text", "str")
    } else {
        ("data", "[u8]")
    };
    let range = if suffix { "index.." } else { "..index" };
    scalar(
        &format!("{arg}: &{t}, index: usize"),
        &format!("Option<&{t}>"),
        format!("{arg}.get({range})"),
    )
}
fn boundary() -> String {
    scalar(
        "text: &str, index: usize",
        "bool",
        "text.is_char_boundary(index)",
    )
}
fn pop(bits: u8) -> String {
    scalar(
        &format!("data: &mut Vec<u{bits}>"),
        &format!("Option<u{bits}>"),
        "data.pop()",
    )
}
fn pop_char() -> String {
    scalar("text: &mut String", "Option<char>", "text.pop()")
}
fn middle(bits: u8) -> String {
    scalar(
        &format!("data: &[u{bits}]"),
        &format!("Option<u{bits}>"),
        "data.get(data.len() / 2).copied()",
    )
}
fn position(b: u8) -> String {
    scalar(
        "data: &[u8]",
        "Option<usize>",
        format!("data.iter().rposition(|&byte| byte == {b})"),
    )
}
fn ordered(op: &str) -> String {
    scalar(
        "data: &[u32]",
        "bool",
        format!("data.windows(2).all(|pair| pair[0] {op} pair[1])"),
    )
}
fn take(count: usize, op: &str) -> String {
    scalar(
        "data: &[u32]",
        "u32",
        format!("data.iter().take({count}).copied().fold(0, {op})"),
    )
}
fn reverse(rotation: u8) -> String {
    scalar(
        "data: &[u32]",
        "u32",
        format!("data.iter().rev().fold(0u32, |acc, &item| acc.rotate_left({rotation}) ^ item)"),
    )
}

fn bounded_x86(mut c: Code) -> Option<String> {
    c.expect(&[0x48, 0x85, 0xf6])?;
    let empty = c.jump(0x74)?;
    let result = if c.matches(&[0x8b, 7]) {
        // An unrolled take(k) has one early exit per access after the first.
        let mut join = None;
        let mut n = 1;
        let mut op = None;
        while n <= 32 && c.matches(&[0x48, 0x83, 0xfe]) {
            if c.u8()? != n {
                return None;
            }
            let t = c.jump(0x74)?;
            if *join.get_or_insert(t) != t {
                return None;
            }
            let instruction = c.u8()?;
            if *op.get_or_insert(instruction) != instruction {
                return None;
            }
            c.expect(&[0x47, 4 * n])?;
            n += 1;
        }
        c.check(join?)?;
        take(
            n as usize,
            match op? {
                3 => "u32::wrapping_add",
                0x33 => "|a, b| a ^ b",
                0x0b => "|a, b| a | b",
                _ => return None,
            },
        )
    } else if c.matches(&[0x48, 0x83, 0xe6, 0xfe]) {
        let w = if c.matches(&[0x8b, 0x14, 0x77]) {
            32
        } else {
            c.expect(&[0x0f, 0xb7, 0x14, 0x37])?;
            16
        };
        if c.imm32(0)? != 1 {
            return None;
        }
        middle(w)
    } else {
        c.expect(&[0x48, 0xc1, 0xe6, 2, 0x31, 0xc0])?;
        c.pad();
        let head = c.at;
        let rotation = if c.matches(&[0xc1, 0xc0]) {
            c.u8()? & 31
        } else {
            c.expect(&[0xc1, 0xc8])?;
            c.u8()?.wrapping_neg() & 31
        };
        c.expect(&[0x33, 0x44, 0x37, 0xfc, 0x48, 0x83, 0xc6, 0xfc])?;
        if c.jump(0x75)? != head {
            return None;
        }
        reverse(rotation)
    };
    c.expect(&[0xc3])?;
    c.check(empty)?;
    if c.imm32(0)? != 0 {
        return None;
    }
    c.expect(&[0xc3])?;
    c.finish()?;
    Some(result)
}
fn search_x86(mut c: Code) -> Option<String> {
    let out = if c.matches(&[0x31, 0xc0]) {
        c.pad();
        let head = c.at;
        c.expect(&[0x48, 0x85, 0xf6])?;
        let empty = c.jump(0x74)?;
        c.expect(&[0x48, 0x8d, 0x56, 0xff, 0x80, 0x7c, 0x37, 0xff])?;
        let value = c.u8()?;
        c.expect(&[0x48, 0x89, 0xd6])?;
        if c.jump(0x75)? != head || c.imm32(0)? != 1 {
            return None;
        }
        c.expect(&[0xc3])?;
        c.check(empty)?;
        position(value)
    } else if c.matches(&[0x48, 0x83, 0xc7, 4]) {
        c.pad();
        let head = c.at;
        c.expect(&[0x48, 0x89, 0xf0, 0x48, 0x83, 0xfe, 2])?;
        let end = c.jump(0x72)?;
        c.expect(&[
            0x48, 0x8d, 0x70, 0xff, 0x8b, 0x4f, 0xfc, 0x48, 0x8d, 0x57, 4, 0x3b, 0x0f, 0x48, 0x89,
            0xd7,
        ])?;
        let op = match c.u8()? {
            0x76 => "<=",
            0x72 => "<",
            0x77 => ">",
            0x73 => ">=",
            0x74 => "==",
            0x75 => "!=",
            _ => return None,
        };
        if c.rel(false)? != head {
            return None;
        }
        c.check(end)?;
        c.expect(&[0x48, 0x83, 0xf8, 2, 0x0f, 0x92, 0xc0])?;
        ordered(op)
    } else {
        c.expect(&[0x48, 0x83, 0xfe, 2])?;
        let head = c.jump(0x73)?;
        c.expect(&[0x31, 0xc0, 0xc3])?;
        c.pad();
        c.check(head)?;
        c.expect(&[0x0f, 0xb7, 0x0f, 0x81, 0xf9])?;
        let pair = u16::try_from(c.u32()?).ok()?.to_le_bytes();
        c.expect(&[0x0f, 0x94, 0xc0, 0x66, 0x81, 0xf9])?;
        c.expect(&pair)?;
        let hit = c.jump(0x74)?;
        c.expect(&[
            0x48, 0xff, 0xc7, 0x48, 0x8d, 0x4e, 0xff, 0x48, 0x83, 0xfe, 2, 0x48, 0x89, 0xce,
        ])?;
        if c.jump(0x77)? != head {
            return None;
        }
        c.check(hit)?;
        scalar(
            "data: &[u8]",
            "bool",
            format!(
                "data.windows(2).any(|pair| pair == {})",
                paths::literal(&pair)
            ),
        )
    };
    c.expect(&[0xc3])?;
    c.finish()?;
    Some(out)
}
fn slices_x86(mut c: Code) -> Option<String> {
    let out = if c.matches(&[0x31, 0xc0, 0x48, 0x39, 0xf2, 0x48, 0x0f, 0x46, 0xc7]) {
        split(false, false)
    } else if c.matches(&[
        0x48, 0x8d, 0x0c, 0x17, 0x31, 0xc0, 0x48, 0x29, 0xd6, 0x48, 0x0f, 0x43, 0xc1, 0x48, 0x89,
        0xf2,
    ]) {
        split(false, true)
    } else if c.matches(&[0x48, 0x85, 0xd2]) {
        let zero = c.jump(0x74)?;
        c.expect(&[0x48, 0x39, 0xf2])?;
        let end = c.jump(0x73)?;
        c.expect(&[0x80, 0x3c, 0x17, 0xc0, 0x0f, 0x9d, 0xc0, 0xc3])?;
        c.check(zero)?;
        c.expect(&[0xb0, 1, 0xc3])?;
        c.check(end)?;
        c.expect(&[0x0f, 0x94, 0xc0])?;
        boundary()
    } else {
        let suffix = c.matches(&[0x48, 0x89, 0xd1, 0x48, 0x89, 0xf2]);
        c.expect(&[
            0x48,
            0x89,
            0xf8,
            0x48,
            0x85,
            if suffix { 0xc9 } else { 0xd2 },
        ])?;
        let zero = c.jump(0x74)?;
        c.expect(&[0x48, 0x39, if suffix { 0xca } else { 0xf2 }])?;
        let edge = c.jump(if suffix { 0x76 } else { 0x73 })?;
        c.expect(&[0x80, 0x3c, if suffix { 8 } else { 16 }, 0xc0])?;
        let good = c.jump(0x7d)?;
        let bad = c.at;
        c.expect(&[0x31, 0xc0, 0xc3])?;
        c.check(edge)?;
        if c.jump(0x75)? != bad || good != zero {
            return None;
        }
        if suffix {
            c.check(good)?;
            c.expect(&[0x48, 0x29, 0xca, 0x48, 0x01, 0xc8])?;
        } else {
            if c.jump(0xeb)? != good || good != bad + 2 {
                return None;
            }
            c.finish()?;
            return Some(split(true, false));
        }
        split(true, true)
    };
    c.expect(&[0xc3])?;
    c.finish()?;
    Some(out)
}
fn pop_x86(mut c: Code) -> Option<String> {
    // Require a length decrement and the matching negative displacement,
    // element scale and payload register. Never type a bare +16 store as Vec.
    c.expect(&[0x48, 0x8b, 0x47, 16, 0x48, 0x85, 0xc0])?;
    let empty = c.jump(0x74)?;
    c.expect(&[
        0x48, 0x8d, 0x48, 0xff, 0x48, 0x89, 0x4f, 16, 0x48, 0x8b, 0x4f, 8,
    ])?;
    let bits = if c.matches(&[0x0f, 0xb6, 0x54, 1, 0xff]) {
        if c.jump(0xeb)? != empty {
            return None;
        }
        c.check(empty)?;
        c.expect(&[0x48, 0x85, 0xc0, 0x0f, 0x95, 0xc0])?;
        8
    } else {
        let w = if c.matches(&[0x0f, 0xb7, 0x54, 0x41, 0xfe, 0x66, 0xb8, 1, 0]) {
            16
        } else {
            c.expect(&[0x8b, 0x54, 0x81, 0xfc])?;
            if c.imm32(0)? != 1 {
                return None;
            }
            32
        };
        c.expect(&[0xc3])?;
        c.check(empty)?;
        c.expect(&[0x31, 0xc0])?;
        w
    };
    c.expect(&[0xc3])?;
    c.finish()?;
    Some(pop(bits))
}
// Reverse UTF-8 decoding. Verify the empty sentinel, signed lead-byte
// decisions, masks, character width selection and final length write.
fn utf_pop(mut c: Code) -> Option<String> {
    c.expect(&[0x48, 0x8b, 0x4f, 16, 0x48, 0x85, 0xc9])?;
    let empty = c.jump(0x74)?;
    c.expect(&[
        0x4c, 0x8b, 0x47, 8, 0x41, 0x0f, 0xbe, 0x44, 8, 0xff, 0x85, 0xc0,
    ])?;
    let multi = c.jump(0x78)?;
    let decrement = |c: &mut Code, n: u32| {
        c.expect(&[0x48, 0xc7, 0xc6])?;
        (c.u32()? == n.wrapping_neg()).then_some(())
    };
    decrement(&mut c, 1)?;
    let save = c.jump(0xeb)?;
    c.check(empty)?;
    if c.imm32(0)? != 0x110000 {
        return None;
    }
    c.expect(&[0xc3])?;
    c.check(multi)?;
    c.expect(&[0x41, 0x0f, 0xb6, 0x54, 8, 0xfe, 0x80, 0xfa, 0xc0])?;
    let two = c.jump(0x7d)?;
    c.expect(&[0x41, 0x0f, 0xb6, 0x74, 8, 0xfd, 0x40, 0x80, 0xfe, 0xbf])?;
    let three = c.jump(0x7f)?;
    c.expect(&[
        0x45, 0x0f, 0xb6, 0x44, 8, 0xfc, 0x41, 0x83, 0xe0, 7, 0x41, 0xc1, 0xe0, 6, 0x83, 0xe6, 63,
        0x44, 9, 0xc6,
    ])?;
    let combine = c.jump(0xeb)?;
    c.check(two)?;
    c.expect(&[0x83, 0xe2, 31])?;
    let low = c.jump(0xeb)?;
    c.check(three)?;
    c.expect(&[0x83, 0xe6, 15])?;
    c.check(combine)?;
    c.expect(&[0xc1, 0xe6, 6, 0x83, 0xe2, 63, 9, 0xf2])?;
    c.check(low)?;
    c.expect(&[0x89, 0xd6, 0xc1, 0xe6, 6, 0x83, 0xe0, 63, 9, 0xf0])?;
    for (n, limit) in [(1, 2), (2, 32)] {
        decrement(&mut c, n)?;
        c.expect(&[0x83, 0xfa, limit])?;
        if c.jump(0x72)? != save {
            return None;
        }
    }
    c.expect(&[
        0x31, 0xf6, 0x81, 0xfa, 0, 4, 0, 0, 0x40, 0x0f, 0x92, 0xc6, 0x48, 0x83, 0xce, 0xfc,
    ])?;
    c.check(save)?;
    c.expect(&[0x48, 1, 0xce, 0x48, 0x89, 0x77, 16, 0xc3])?;
    c.finish()?;
    Some(pop_char())
}
pub(super) fn x86(c: Code) -> Option<String> {
    bounded_x86(c)
        .or_else(|| search_x86(c))
        .or_else(|| slices_x86(c))
        .or_else(|| pop_x86(c))
        .or_else(|| utf_pop(c))
}

fn arm_take(a: &[u32]) -> Option<String> {
    let [zero, 0xaa0003e8, 0xb9400000, body @ .., RET, 0x2a1f03e0, RET] = a else {
        return None;
    };
    if *zero != 0xb4000001 | ((a.len() as u32 - 2) << 5) {
        return None;
    }
    let mut at = 0;
    for n in 1..=31u32 {
        if *body.get(at)? != 0xf100003f | (n << 10) {
            return None;
        }
        at += 1;
        if n > 1 {
            if *body.get(at)? != 0x0b000120 {
                return None;
            }
            at += 1;
        }
        if *body.get(at)? != 0x54000000 | (((body.len() - at) as u32) << 5) {
            return None;
        }
        at += 1;
        let load = *body.get(at)?;
        at += 1;
        if load == 0xb9400108 | (n << 10) && body[at..] == [0x0b000100] {
            return Some(take(n as usize + 1, "u32::wrapping_add"));
        }
        if load != 0xb9400109 | (n << 10) {
            return None;
        }
    }
    None
}
// Reverse UTF-8 decode with a 0x110000 None niche. Infer the scratch
// registers, then require distinct live roles and all four width paths.
fn arm_utf_pop(a: &[u32]) -> Option<String> {
    if a.len() != 41 {
        return None;
    }
    let [len, byte, ptr, second, third, fourth] = [0, 2, 3, 6, 9, 14].map(|i| wreg(a[i], 0));
    let roles = [len, byte, ptr, second, third, fourth];
    if !roles.iter().all(|r| (1..=17).contains(r))
        || roles.iter().collect::<BTreeSet<_>>().len() != roles.len()
    {
        return None;
    }
    let reg = |op: u32, d: u32, n: u32, m: u32| op | d | (n << 5) | (m << 16);
    let load = |d: u32, k: u32| 0x38c00000 | ((512 - k) << 12) | (ptr << 5) | d;
    let branch =
        |at: u32, to: u32, cond: u32| 0x54000000 | ((to.wrapping_sub(at) & 0x7ffff) << 5) | cond;
    let compare = |n: u32, k: u32| 0x7100001f | (n << 5) | (k << 10);
    let mask = |d: u32, n: u32, bits: u32| 0x12000000 | ((bits - 1) << 10) | (n << 5) | d;
    // Load length and data. A nonnegative last byte is already a scalar.
    if a[..6]
        != [
            0xf9400800 | len,
            0xb4000000 | (17 << 5) | len,
            0xf9400400 | byte,
            reg(0x8b000000, ptr, byte, len),
            load(byte, 1),
            0x36f80000 | (24 << 5) | byte,
        ]
    {
        return None;
    }
    // Select the start byte by distinguishing continuation bytes from
    // ASCII and leading bytes. Preserve the sentinel for an empty string.
    if a[6..20]
        != [
            load(second, 2),
            0x3101001f | (second << 5),
            branch(8, 20, 10),
            load(third, 3),
            mask(second, second, 8),
            0x3101041f | (third << 5),
            branch(12, 22, 12),
            mask(third, third, 8),
            0x385fc000 | (ptr << 5) | fourth,
            mask(ptr, third, 6),
            0x331a0800 | (fourth << 5) | ptr,
            0x14000006,
            0x52a00220,
            RET,
        ]
    {
        return None;
    }
    // Assemble the payload in six-bit groups and choose a byte count.
    if a[20..34]
        != [
            mask(ptr, second, 5),
            0x14000004,
            mask(ptr, third, 4),
            mask(second, second, 6),
            reg(0x2a001800, ptr, second, ptr),
            mask(byte, byte, 6),
            compare(ptr, 2),
            reg(0x2a001800, byte, byte, ptr),
            branch(28, 34, 2),
            0x92800000 | ptr,
            reg(0x8b000000, len, ptr, len),
            0xf9000800 | len,
            0x2a0003e0 | (byte << 16),
            RET,
        ]
    {
        return None;
    }
    if a[34..]
        != [
            compare(ptr, 1024),
            0x92800060 | second,
            0x92800020 | third,
            reg(0x9a802400, second, second, second),
            compare(ptr, 32),
            reg(0x9a803000, ptr, third, second),
            0x17fffff6,
        ]
    {
        return None;
    }
    Some(pop_char())
}
pub(super) fn arm(a: &[u32]) -> Option<String> {
    match *a {
        // LDRSB followed by TBZ on the sign bit continues on ASCII.
        [0xaa0103e8, 0xb4000081, 0x38c01409, 0xd1000501, 0x36ffff89, 0xf100011f, flag, RET]
            if matches!(flag, 0x1a9f17e0 | 0x1a9f07e0) =>
        {
            Some(scalar(
                "data: &[u8]",
                "bool",
                if flag == 0x1a9f17e0 {
                    "data.is_ascii()"
                } else {
                    "!data.is_ascii()"
                },
            ))
        }
        [limit, 0x54000043, read, cmp, 0x2a0803e1, 0x1a9f97e0, RET]
            if limit & !0x3ffc00 == 0xf100003f =>
        {
            let n = imm12(limit).checked_sub(1)?;
            if read != 0x39400008 | (n << 10) || cmp != 0xf100003f | (n << 10) {
                return None;
            }
            Some(scalar(
                "data: &[u8]",
                "Option<u8>",
                format!("data.get({n}).copied()"),
            ))
        }
        // Short-circuit window search, with a two-byte unaligned load
        // and a one-byte stride. Read the needle from the immediate.
        [0xf100083f, 0x54000082, 0x2a1f03e8, 0x2a0803e0, RET, needle, 0x78401408, 0x6b09011f, 0x1a9f17e8, 0x54000080, 0xf100083f, 0xd1000421, 0x54ffff48, 0x2a0803e0, RET]
            if needle & !0x1fffe0 == 0x52800009 =>
        {
            let bytes = (imm16(needle) as u16).to_le_bytes();
            Some(scalar(
                "data: &[u8]",
                "bool",
                format!(
                    "data.windows(2).any(|pair| pair == {})",
                    paths::literal(&bytes)
                ),
            ))
        }
        [0xeb01005f, 0xaa0203e1, 0x9a8083e0, RET] => Some(split(false, false)),
        [0xeb020021, 0x8b020008, 0x9a8833e0, RET] => Some(split(false, true)),
        [0xb40000e2, 0xeb01005f, 0x540000e2, 0x38e26808, 0x3101051f, 0x1a9fd7e0, RET, 0x52800020, RET, 0x1a9f17e0, RET] => {
            Some(boundary())
        }
        [0xb40000e2, 0xeb01005f, 0x540000e2, 0x38e26808, 0x3101011f, 0x5400004a, 0xaa1f03e0, 0xaa0203e1, RET, 0x54ffffa1, 0x17fffffd] => {
            Some(split(true, false))
        }
        [0xb4000142, 0xeb02003f, 0x540000c9, 0x38e26808, 0x3101011f, 0x540000aa, 0xaa1f03e0, RET, 0xeb02003f, 0x54ffffa1, 0xcb020021, 0x8b020000, RET] => {
            Some(split(true, true))
        }
        [0xf9400808, 0xb40000c8, 0xf9400409, 0xd100050a, 0xf900080a, 0x386a6921, 0x14000001, 0xf100011f, 0x1a9f07e0, RET] => {
            Some(pop(8))
        }
        [0xf9400808, 0xb40000e8, 0xf9400409, 0xd1000508, 0xf9000808, 0x52800020, load, RET, 0x2a1f03e0, RET] => {
            Some(pop(match load {
                0x78687921 => 16,
                0xb8687921 => 32,
                _ => return None,
            }))
        }
        [0xb40000c1, 0xd37ff828, 0x927ef508, 0xb8686801, 0x52800020, RET, 0x2a1f03e0, RET] => {
            Some(middle(32))
        }
        [0xaa0003e8, 0x52800020, 0xd1000509, 0xb4000101, 0x3861692a, 0xd1000428, 0xaa0803e1, cmp, 0x54ffff61, 0xaa0803e1, RET, 0xaa1f03e0, 0xaa0803e1, RET]
            if cmp & !0x3fc00 == 0x7100015f =>
        {
            Some(position(imm12(cmp) as u8))
        }
        [0x91001008, 0xaa0103e9, 0xf100083f, 0x540000c3, 0x297fad0a, 0xd1000521, 0x91001108, 0x6b0b015f, b, 0xf100093f, 0x1a9f27e0, RET]
            if b & !15 == 0x54ffff20 =>
        {
            Some(ordered(match b & 15 {
                0 => "==",
                1 => "!=",
                2 => ">=",
                3 => "<",
                8 => ">",
                9 => "<=",
                _ => return None,
            }))
        }
        [0xb4000141, 0xaa0003e8, 0xd37ef429, 0x2a1f03e0, 0xd1001108, 0xb869690a, 0xf1001129, eor, 0x54ffffa1, RET, 0x2a1f03e0, RET]
            if eor & !0x7c00 == 0x4ac00140 =>
        {
            Some(reverse((32 - ((eor >> 10) & 31) as u8) & 31))
        }
        _ => arm_take(a).or_else(|| arm_utf_pop(a)),
    }
}
