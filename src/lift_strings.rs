//! Rust standard iterator lowering. Match independent object-code samples
//! and validate the relocated line iterator and Unicode data separately.
use super::*;
#[path = "lift_patterns.rs"]
mod patterns;
use patterns::*;
pub(super) fn at<'a>(im: &'a Image, pc: u64, n: usize) -> Option<&'a [u8]> {
    im.ranges.iter().find_map(|&(base, d, flags)| {
        if flags & 1 == 0 {
            return None;
        }
        let off = usize::try_from(pc.checked_sub(base)?).ok()?;
        d.get(off..off.checked_add(n)?)
    })
}
pub(super) fn word(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(i..i.checked_add(4)?)?.try_into().ok()?,
    ))
}
pub(super) fn page(pc: u64, w: u32) -> Option<u64> {
    if w & 0x9f000000 != 0x90000000 {
        return None;
    }
    let k = (((w >> 5) & 0x7ffff) << 2) | ((w >> 29) & 3);
    (pc & !4095).checked_add_signed(i64::from((k << 11) as i32) * 2)
}
pub(super) fn rel(pc: u64, w: u32) -> Option<u64> {
    if w & 0xfc000000 != 0x94000000 {
        return None;
    }
    pc.checked_add_signed(i64::from((w << 6) as i32 >> 4))
}
fn check(got: &[u8], orig: &[u8], slots: &[usize]) -> bool {
    let mut i = 0;
    for &p in slots {
        if got.get(i..p) != orig.get(i..p) {
            return false;
        }
        i = p + 4;
    }
    got.get(i..) == orig.get(i..)
}
fn verify_table(im: &Image, addr: u64) -> Option<()> {
    let target = im.literal(addr, 8)?;
    for i in 0..256 {
        let expected = match i {
            0..=10 | 40 | 41 | 47 | 95 => 2,
            133 | 160 => 1,
            _ => 0,
        };
        if im.constant(target.checked_add(i)?, 1)? != expected {
            return None;
        }
    }
    Some(())
}
fn iterator(im: &Image, pc: u64) -> Option<()> {
    if im.abi == 0 {
        let b = at(im, pc, AARCH64_ITER.len())?;
        if !check(b, AARCH64_ITER, &[0xac, 0x108, 0x1b4, 0x1b8, 0x1c8]) {
            return None;
        }
        for j in [0xac, 0x108, 0x1c8] {
            at(im, rel(pc + j as u64, word(b, j)?)?, 4)?;
        }
        let a = word(b, 0x1b4)?;
        let c = word(b, 0x1b8)?;
        if !(a & 0x9f00001f == 0x90000003 && c & 0xffc003ff == 0x91000063
            || a == 0xd503201f && c & 0x9f00001f == 0x10000003)
        {
            return None;
        }
    } else {
        let b = at(im, pc, X86_64_ITER.len())?;
        if !check(b, X86_64_ITER, &[0xa9, 0xef, 0x17f, 0x18f]) {
            return None;
        }
        for j in [0xa9, 0xef, 0x17f, 0x18f] {
            im.literal(
                (pc + j as u64 + 4).checked_add_signed(word(b, j)? as i32 as i64)?,
                8,
            )?;
        }
    }
    Some(())
}
pub(super) fn model(im: &Image, f: &Function) -> Option<Model> {
    if im.b.raw || im.b.truncated || im.abi > 1 || !im.unlinked.is_empty() {
        return None;
    }
    let arm = im.abi == 0;
    let (width, lines, words) = if arm {
        (AARCH64_WIDTH, AARCH64_LINES, AARCH64_WORDS)
    } else {
        (X86_64_WIDTH, X86_64_LINES, X86_64_WORDS)
    };
    let n = f.size;
    if n == 16 || n == 18 {
        return characters(im, f);
    }
    if ![width.len(), lines.len(), words.len()].contains(&n) {
        return None;
    }
    let pc = f.address;
    let b = at(im, pc, n)?;
    let expr = if n == words.len() {
        let slot = if arm {
            if !check(b, words, &[0, 12]) {
                return None;
            }
            let a = word(b, 0)?;
            let d = word(b, 12)?;
            if a & 31 != 11 || d & 0xffc003ff != 0xf940016b {
                return None;
            }
            page(pc, a)?.checked_add(u64::from(d >> 10 & 4095) * 8)?
        } else {
            if !check(b, words, &[20]) {
                return None;
            }
            (pc + 24).checked_add_signed(word(b, 20)? as i32 as i64)?
        };
        verify_table(im, slot)?;
        "text.split_whitespace().count()"
    } else {
        let max = n == width.len();
        let offsets: &[usize] = match (arm, max) {
            (true, true) => &[56, 104],
            (true, false) => &[60],
            (false, true) => &[81, 155, 193],
            _ => &[100],
        };
        if !check(b, if max { width } else { lines }, offsets) {
            return None;
        }
        let mut target = None;
        for &off in offsets {
            let p = pc.checked_add(off as u64)?;
            let w = word(b, off)?;
            let to = if arm {
                rel(p, w)?
            } else {
                p.checked_add(4)?.checked_add_signed(w as i32 as i64)?
            };
            if target.replace(to).is_some_and(|x| x != to) {
                return None;
            }
        }
        iterator(im, target?)?;
        if max {
            "text.lines().map(str::len).max().unwrap_or_default()"
        } else {
            "text.lines().count()"
        }
    };
    Some(Model::new(
        format!("(text: &str) -> usize {{\n    {expr}\n}}\n"),
        "Rust iterator instruction profile with linked data or helper check",
    ))
}

fn characters(im: &Image, f: &Function) -> Option<Model> {
    let pc = f.address;
    let b = at(im, pc, f.size)?;
    let targets = if im.abi == 0 {
        if b.len() != 16 || word(b, 0)? != 0xf100803f || word(b, 4)? != 0x54000042 {
            return None;
        }
        let jump = |i: usize| {
            let w = word(b, i)?;
            if w >> 26 != 5 {
                return None;
            }
            rel(pc + i as u64, w | 0x80000000)
        };
        [jump(8)?, jump(12)?]
    } else {
        if b.len() != 18
            || b[..8] != [0x48, 0x83, 0xfe, 0x20, 0x73, 6, 0xff, 0x25]
            || b[12..14] != [0xff, 0x25]
        {
            return None;
        }
        let jump = |i: usize| {
            im.literal(
                (pc + i as u64 + 4).checked_add_signed(word(b, i)? as i32 as i64)?,
                8,
            )
        };
        [jump(8)?, jump(14)?]
    };
    for (addr, key) in targets
        .into_iter()
        .zip(["char_count_general_case", "do_count_chars"])
    {
        let name = &im.b.funcs.iter().find(|f| f.address == addr)?.name;
        if !name.contains("4core3str5count") || !name.contains(key) {
            return None;
        }
    }
    Some(Model::new(
        "(text: &str) -> usize {\n    text.chars().count()\n}\n".into(),
        "two named core::str character-count targets",
    ))
}
