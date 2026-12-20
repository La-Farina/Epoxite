// Complete ARM64 return paths. Decode operands and table addresses from
// the image. No external program, symbol or address list is consulted.
use super::*;
const RET: u32 = 0xd65f03c0;
const ZERO: u32 = 0x2a1f03e0;
const ONE: u32 = 0x52800020;

pub(in super::super) fn adr(pc: u64, op: u32, reg: u32) -> Option<u64> {
    if op & 0x1f00001f != 0x10000000 | reg {
        return None;
    }
    let imm = (((op >> 5) & 0x7ffff) << 2) | ((op >> 29) & 3);
    let delta = ((imm as i32) << 11 >> 11) as i64;
    if op >> 31 == 1 {
        (pc & !4095).checked_add_signed(delta * 4096)
    } else {
        pc.checked_add_signed(delta)
    }
}
pub(in super::super) fn address(pc: u64, a: u32, b: u32, reg: u32) -> Option<u64> {
    if a == 0xd503201f && b >> 31 == 0 {
        return adr(pc.checked_add(4)?, b, reg);
    }
    if a >> 31 != 1 || b & !0x3ffc00 != 0x91000000 | (reg << 5) | reg {
        return None;
    }
    adr(pc, a, reg)?.checked_add(imm12(b) as u64)
}
fn powers(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    // (x ^ (x-1)) > (x-1) iff x is a nonzero power of two.
    // RBIT/CLZ maps that one bit to an index. The unsigned branch bounds it.
    let [0x51000408, 0x4a080009, 0x6b08013f, 0x54000129, 0x5ac00008, 0x5ac01108, cmp, 0x540000a8, p, q, 0xb8685920, RET, def, RET] =
        *a
    else {
        return None;
    };
    if cmp & !0x3ffc00 != 0x7100011f || imm12(cmp) > 31 || def & !0x1fffe0 != 0x52800000 {
        return None;
    }
    let table = address(pc.checked_add(32)?, p, q, 9)?;
    let mut cases = Vec::new();
    for i in 0..=imm12(cmp) {
        let addr = table.checked_add(4 * u64::from(i))?;
        let raw = owned::read_only(im, addr, 4)?;
        let value = u32::from_le_bytes(raw.try_into().ok()?);
        cases.push((1u32 << i, 1u32 << i, value));
    }
    dispatch::cases(&cases, imm16(def))
}

fn immediate(op: u32, base: u32) -> Option<u32> {
    (op & !0x1fffe0 == base).then(|| imm16(op))
}
pub(super) fn simple(a: &[u32]) -> Option<String> {
    match *a {
        [test, set, RET]
            if test & !0x7c00 == 0x7200001f
                && imm12(test) < 31
                && matches!(set, 0x1a9f17e0 | 0x1a9f07e0) =>
        {
            let mask = (2u32 << imm12(test)) - 1;
            let cmp = if set == 0x1a9f17e0 { "==" } else { "!=" };
            Some(scalar("x: u32", "bool", format!("x & {mask} {cmp} 0")))
        }
        // Equality of 32-bit words has no signedness information. Keep a
        // consistent concrete signature across backends for plain inequality.
        [0x6b01001f | 0x6b00003f, 0x1a9f07e0, RET] => {
            Some(scalar("x: i32, y: i32", "bool", "x != y"))
        }
        [0x34000081, 0x1ac10808, 0x1b018100, RET, ZERO, RET] => {
            Some(pair("x.checked_rem(y).unwrap_or(0)"))
        }
        [positive, 0x7100001f, negative, 0x1a8803e8, 0x3100041f, 0x1a89c100, RET]
        | [positive, 0x7100001f, negative, 0x1a8803e8, 0x1a89a100, RET] => {
            let p = immediate(positive, 0x52800008)?;
            let n = immediate(negative, 0x52800009)?;
            Some(word(format!("match x {{\n        0 => 0,\n        1..=0x7fff_ffff => {p},\n        _ => {n},\n    }}")))
        }
        // Carry from (x - end) + width marks the half-open interval.
        [end, start, cmn, 0x1a9f27e8, 0x1a893001, 0x2a0803e0, RET]
            if end & !0x3ffc00 == 0x51000008
                && start & !0x3ffc00 == 0x51000009
                && cmn & !0x3ffc00 == 0x3100011f =>
        {
            let (lo, hi) = (imm12(start), imm12(end));
            if lo >= hi || hi - lo != imm12(cmn) {
                return None;
            }
            Some(scalar(
                "x: u32",
                "Result<u32, u32>",
                format!("if ({lo}..{hi}).contains(&x) {{ Ok(x - {lo}) }} else {{ Err(x) }}"),
            ))
        }
        // For n>=2 the instructions compute n + 1 + 2(n-2) + (n-2)(n-3)/2.
        // Multiplication must be widened before shifting, including n=MAX.
        [0x34000180, 0x7100041f, 0x54000061, 0x2a1f03e8, 0x14000007, 0x51000808, 0x51000c09, 0x9ba97d09, 0x531f7908, 0x8b490508, 0x11000508, 0x0b080000 | 0x0b000100, RET]
        | [0x34000180, 0x7100041f, 0x54000061, 0x2a1f03e8, 0x14000007, 0x51000808, 0x51000c09, 0x9ba97d09, 0xd341fd29, 0x0b080528, 0x11000508, 0x0b080000 | 0x0b000100, RET] => {
            Some(scalar(
                "n: u32",
                "u32",
                "let n = u64::from(n);\n    (n * (n + 1) / 2) as u32",
            ))
        }
        // BL's signed offset must point exactly to the current entry.
        [0xa9be7bfd, 0xa9014ff4, 0x910003fd, 0x2a1f03f3, 0x71000814, 0x54000103, 0x51000400, 0x97fffff9, 0x2a0003e8, 0x2a1403e0, 0x0b080273, 0x71000814, 0x54ffff42, add, 0xa9414ff4, 0xa8c27bfd, RET]
            if add & !0x3ffc00 == 0x11000260 =>
        {
            Some(dispatch::recurrence(imm12(add)))
        }
        [0x7100081f, 0x54000062, base, RET, 0xa9be7bfd, 0xa9014ff4, 0x910003fd, 0x2a0003f3, 0x2a1f03f4, 0x51000660, 0x97fffff6, 0x51000a73, 0x0b140014, 0x7100067f, 0x54ffff68, add, 0xa9414ff4, 0xa8c27bfd, RET]
            if add & !0x3ffc00 == 0x11000280 && immediate(base, 0x52800000)? == imm12(add) =>
        {
            Some(dispatch::recurrence(imm12(add)))
        }
        _ => None,
    }
}
fn byte_cmp(i: u32, base: u32) -> Option<u32> {
    (i & !0x3fc00 == base).then(|| imm12(i))
}
fn slices(a: &[u32]) -> Option<String> {
    let bytes = "data: &[u8]";
    let words = "data: &[u32]";
    match *a {
        [0xb40000a1, shift, 0xb8687801, ONE, RET, ZERO, RET]
            if shift & !0x3f0000 == 0xd340fc28 && (shift >> 16) & 63 > 0 =>
        {
            Some(scalar(
                words,
                "Option<u32>",
                if (shift >> 16) & 63 == 1 {
                    "data.get(data.len() / 2).copied()".to_owned()
                } else {
                    format!("data.get(data.len() >> {}).copied()", (shift >> 16) & 63)
                },
            ))
        }
        [0xaa0003e8, ZERO, 0xb40000e1, 0x8b010908, 0xd1001108, 0xb4000068, 0xb9400101, ONE, RET, RET] => {
            Some(scalar(words, "Option<u32>", "data.last().copied()"))
        }
        [0xaa0103e8, 0x8b080009, 0xf100011f, 0xd1000529, 0xfa401924, 0x1a9f07e0, 0x54000040, 0x39400121, RET] => {
            Some(scalar(bytes, "Option<u8>", "data.last().copied()"))
        }
        [0xd37ef429, 0xaa0903e8, 0xb4000089, 0xb840440a, 0xd1001109, 0x35ffff8a, 0xf100011f, 0x1a9f17e0, RET] => {
            Some(scalar(words, "bool", "data.iter().all(|&item| item != 0)"))
        }
        [0xb4000161, 0xaa0103e8, 0xaa0003e9, 0xaa1f03e1, ONE, 0x3861692a, cmp, 0x540000a0, 0x91000421, 0xeb01011f, 0x54ffff61, 0xaa1f03e0, RET]
        | [0xb40001c1, 0xaa0103e8, 0xaa0003e9, 0xaa1f03e1, ONE, 0x3861692a, cmp, 0x540000c0, 0x91000421, 0xeb01011f, 0x54ffff61, 0xaa1f03e0, 0xaa0803e1, RET, 0xaa1f03e0, RET] => {
            Some(scalar(
                bytes,
                "Option<usize>",
                format!(
                    "data.iter().position(|&byte| byte == {})",
                    byte_cmp(cmp, 0x7100015f)?
                ),
            ))
        }
        [0xaa0003e8, ONE, 0xd1000509, 0xb40000e1, 0x3861692a, 0xd1000428, 0xaa0803e1, cmp, 0x54ffff61, 0x14000002, 0xaa1f03e0, 0xaa0803e1, RET] => {
            Some(scalar(
                bytes,
                "Option<usize>",
                format!(
                    "data.iter().rposition(|&byte| byte == {})",
                    byte_cmp(cmp, 0x7100015f)?
                ),
            ))
        }
        [k, 0xaa0103e9, 0xf100083f, 0x540000a3, 0x7840140a, 0xd1000521, 0x6b08015f, 0x54ffff41, 0xf100053f, 0x1a9f97e0, RET]
        | [0xf100083f, 0x54000062, ZERO, RET, 0x79400009, k, 0x6b08013f, 0x54000061, ONE, RET, 0x91000409, 0xf100083f, 0x1a9f97e0, 0x54fffec9, 0x7840152a, 0xd1000421, 0x6b08015f, 0x54ffff41, 0x17fffff1] => {
            window(immediate(k, 0x52800008)?)
        }
        [0xf100083f, 0x54000062, 0x2a1f03e8, 0x14000009, k, 0x78401408, 0x6b09011f, 0x1a9f17e8, 0x54000080, 0xf100083f, 0xd1000421, 0x54ffff48, 0x2a0803e0, RET] => {
            window(immediate(k, 0x52800009)?)
        }
        [k, limit, 0x9a883029, 0x2a1f03e8, 0xb40000a1, 0xb840440a, 0xf1000529, 0x0b080148, 0x54ffffa1, 0x2a0803e0, RET]
            if limit & !0x3ffc00 == 0xf100003f && immediate(k, 0x52800008)? == imm12(limit) =>
        {
            Some(scalar(
                words,
                "u32",
                format!(
                    "data.iter().take({}).copied().fold(0, u32::wrapping_add)",
                    imm12(limit)
                ),
            ))
        }
        [0x2a1f03e8, 0xb40000c1, 0xb8404409, 0x6b08013f, 0x1a888128, 0xf1000421, 0x54ffff81, 0x2a0803e0, RET] => {
            Some(scalar(
                words,
                "u32",
                "data.iter().copied().max().unwrap_or(0)",
            ))
        }
        [0xaa1f03e8, 0xb40000c1, 0x38401409, cmp, 0x9a881508, 0xf1000421, 0x54ffff81, 0x2a0803e0, RET] => {
            Some(scalar(
                bytes,
                "u32",
                format!(
                    "data.iter().filter(|&&byte| byte == {}).count() as u32",
                    byte_cmp(cmp, 0x7100013f)?
                ),
            ))
        }
        [0x2a1f03e8, 0xb40000e1, 0xb8404409, 0x7200013f, 0x1a9f0129, 0xf1000421, 0x0b080128, 0x54ffff61, 0x2a0803e0, RET] => {
            Some(even_sum())
        }
        [0xf100003f, 0x1a9f07ea, 0x9a800409, 0xb40001a1, 0x39400008, 0xb4000181, 0xf100043f, 0x54000140, 0xcb0a002a, 0x3840152b, 0x12001d08, 0x6b0b011f, 0x1a8b8108, 0xf100054a, 0x54ffff61, 0x14000002, 0xb5fffec1, 0xf100003f, 0x2a0803e1, 0x1a9f07e0, RET]
        | [0xaa0103e8, 0xb4000181, 0x38401401, 0xf1000509, 0x52800028, 0x54000100, 0x3840140a, 0x12001c2b, 0x6b0a017f, 0x1a8a8161, 0xf1000529, 0x54ffff61, 0x14000001, 0x12000100, RET]
        | [0xf100003f, 0x1a9f07ea, 0x9a800409, 0xb4000181, 0x39400008, 0xf100043f, 0x54000120, 0xcb0a002a, 0x3840152b, 0x12001d08, 0x6b0b011f, 0x1a8b8108, 0xf100054a, 0x54ffff61, 0x14000001, 0xf100003f, 0x2a0803e1, 0x1a9f07e0, RET]
        | [0xb4000161, 0x38401408, 0xf1000429, 0x54000100, 0x3840140a, 0x12001d08, 0x6b0a011f, 0x1a8a8108, 0xf1000529, 0x54ffff61, 0x14000001, 0xf100003f, 0x2a0803e1, 0x1a9f07e0, RET] => {
            Some(scalar(bytes, "Option<u8>", "data.iter().copied().max()"))
        }
        [0x52800088, 0xf100003f, 0x9a8803e9, 0x9a8003e8, 0xb4000221, 0xeb01093f, 0x54000160, 0x8b09000b, 0xcb490829, 0xaa0b03ea, 0xb940010c, 0xb840454d, 0x6b0d019f, 0x9a888168, 0xf1000529, 0xaa0a03eb, 0x54ffff41, 0xb40000c8, 0xb9400101, ONE, RET, 0xaa1f03e8, 0xb5ffff88, ZERO, RET]
        | [0xb4000221, 0xf100042a, 0x54000180, 0x91001009, 0xb9400008, 0x9240f54a, 0xaa0903eb, 0xb840456c, 0x6b0c011f, 0x1a8c3108, 0x9a808120, 0xf100054a, 0xaa0b03e9, 0x54ffff41, 0xb9400001, ONE, RET, ZERO, RET] => {
            Some(scalar(words, "Option<u32>", "data.iter().copied().min()"))
        }
        _ => None,
    }
}
fn window(k: u32) -> Option<String> {
    let n = paths::literal(&(k as u16).to_le_bytes());
    Some(scalar(
        "data: &[u8]",
        "bool",
        format!("data.windows(2).any(|pair| pair == {n})"),
    ))
}
pub(super) fn even_sum() -> String {
    scalar(
        "data: &[u32]",
        "u32",
        "data.iter().copied().filter(|x| x & 1 == 0).fold(0, u32::wrapping_add)",
    )
}
pub(super) fn recover(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    simple(a)
        .or_else(|| slices(a))
        .or_else(|| powers(im, pc, a))
}

// Remove a balanced x29/x30 frame for otherwise stack-free leaf patterns.
// A branch can target the restore but must never bypass it. Rebase relative
// branches, and keep the original PC for each table address instruction.
fn unframe(a: &[u32]) -> Option<Vec<u32>> {
    const POP: u32 = 0xa8c17bfd;
    if !a.starts_with(&[0xa9bf7bfd, 0x910003fd]) || !a.ends_with(&[POP, RET]) || a.len() > 128 {
        return None;
    }
    let mut offset = vec![0; a.len()];
    let mut out = Vec::new();
    let mut jumps = Vec::new();
    for (i, &w) in a.iter().enumerate().skip(2) {
        offset[i] = out.len();
        if w == POP {
            if a.get(i + 1) != Some(&RET) {
                return None;
            }
            continue;
        }
        if w == RET && a[i - 1] != POP {
            return None;
        }
        if w & 0x1f000000 == 0x10000000 && out.len() != i - 2 {
            return None;
        }
        if w & 0xfc000000 == 0x94000000 || w & 0x7e000000 == 0x36000000 {
            return None;
        }
        let cond = w & 0xff000010 == 0x54000000 || w & 0x7e000000 == 0x34000000;
        if cond || w & 0xfc000000 == 0x14000000 {
            let delta = if cond {
                (w as i32) << 8 >> 13
            } else {
                (w as i32) << 6 >> 6
            };
            let t = i.checked_add_signed(delta as isize)?;
            if t < 2 || *a.get(t)? == RET {
                return None;
            }
            jumps.push((out.len(), t, cond));
        }
        out.push(w)
    }
    for (i, t, cond) in jumps {
        let d = (offset[t] as i32 - i as i32) as u32;
        out[i] = if cond {
            (out[i] & !0xffffe0) | ((d & 0x7ffff) << 5)
        } else {
            0x14000000 | (d & 0x3ffffff)
        }
    }
    Some(out)
}
pub(super) fn leaf(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let s = unframe(a)?;
    if s == [0x4b0003e8, 0x0a080000, RET] {
        return Some(word("x & x.wrapping_neg()"));
    }
    recover(im, pc.checked_add(8)?, &s)
        .or_else(|| scalar_arm(&s))
        .or_else(|| dispatch::arm(&s))
        .or_else(|| collections::arm(&s))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_branch_can_skip_restoration() {
        let mut a = [
            0xa9bf7bfd, 0x910003fd, 0x340000a1, 0x1ac10808, 0x1b018100, 0xa8c17bfd, RET, ZERO,
            0xa8c17bfd, RET,
        ];
        assert!(simple(&unframe(&a).unwrap())
            .unwrap()
            .contains("checked_rem"));
        a[2] = 0x34000081;
        assert!(unframe(&a).is_none());
    }
    #[test]
    fn range_must_be_consistent() {
        let mut a = [
            0x5100e808, 0x5100c009, 0x3100291f, 0x1a9f27e8, 0x1a893001, 0x2a0803e0, RET,
        ];
        assert!(simple(&a).unwrap().contains("48..58"));
        a[1] += 1 << 10;
        assert!(simple(&a).is_none());
        a[0] += 1 << 10;
        assert!(simple(&a).unwrap().contains("49..59"));
    }
    #[test]
    fn signed_page_delta_and_add_register() {
        assert_eq!(address(0x211c, 0xf0ffffe9, 0x91000529, 9), Some(0x1001));
        assert_eq!(address(0x211c, 0xf0ffffe9, 0x91000549, 9), None);
        assert_eq!(address(0xffc, 0xf0ffffe9, 0x91000529, 9), None);
    }
}
