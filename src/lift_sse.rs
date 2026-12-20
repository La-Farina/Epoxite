//! LLVM's two-accumulator SSE2 loops and their scalar tails.
use super::*;
pub(super) fn rip(c: &mut Code, base: u64) -> Option<u64> {
    let off = c.u32()? as i32;
    base.checked_add(c.at as u64)?
        .checked_add_signed(off as i64)
}
fn lanes(c: &mut Code, im: &Image, base: u64) -> Option<u32> {
    let addr = rip(c, base)?;
    if addr % 16 != 0 {
        return None;
    }
    let k = im.constant(addr, 4)?;
    for n in 1..4 {
        if im.constant(addr.checked_add(4 * n)?, 4)? != k {
            return None;
        }
    }
    Some(k as u32)
}
fn back(c: &mut Code, head: usize) -> Option<()> {
    (c.jump(0x75)? == head).then_some(())
}
fn fold_op(c: &mut Code) -> Option<u8> {
    c.expect(&[0x66, 15])?;
    match c.u8()? {
        op @ (0xfe | 0xef | 0xeb) => Some(op),
        _ => None,
    }
}
pub(super) fn fold(mut c: Code, im: &Image, base: u64) -> Option<String> {
    c.expect(&[0x48, 0x85, 0xf6])?;
    let empty = c.jump(0x74)?;
    c.expect(&[0x48, 0x83, 0xfe, 8])?;
    let wide = c.jump(0x73)?;
    c.expect(&[0x31, 0xc9, 0x31, 0xc0])?;
    let scalar_start = c.jump(0xeb)?;
    c.check(empty)?;
    c.expect(&[0x31, 0xc0, 0xc3])?;
    c.check(wide)?;
    c.expect(&[0x48, 0xb9, 0xf8, 255, 255, 255, 255, 255, 255])?;
    let (op, ty, expr, extra) = match c.u8()? {
        0x7f => {
            c.expect(&[
                0x48, 0x21, 0xf1, 0x66, 15, 0xef, 0xc9, 0x31, 0xc0, 0x66, 15, 0xef, 0xd2, 0x66, 15,
                0xef, 0xc0,
            ])?;
            c.pad();
            let head = c.at;
            c.expect(&[
                0x66, 15, 0x6e, 0x1c, 7, 0x66, 15, 0x6e, 0x64, 7, 4, 0x66, 15, 0x60, 0xd9, 0x66,
                15, 0x61, 0xd9,
            ])?;
            let op = fold_op(&mut c)?;
            c.expect(&[
                0xd3, 0x66, 15, 0x60, 0xe1, 0x66, 15, 0x61, 0xe1, 0x66, 15, op, 0xc4, 0x48, 0x83,
                0xc0, 8, 0x48, 0x39, 0xc1,
            ])?;
            back(&mut c, head)?;
            c.expect(&[0x66, 15, op, 0xc2])?;
            (op, 8, "u32::from(item)".to_owned(), None)
        }
        0x1f => {
            c.expect(&[
                0x48, 0x21, 0xf1, 0x48, 0x8d, 4, 0xb5, 0, 0, 0, 0, 0x48, 0x83, 0xe0, 0xe0, 0x66,
                15, 0xef, 0xc0, 0x31, 0xd2,
            ])?;
            let k = if c.matches(&[0x66, 15, 0x6f, 0x15]) {
                Some(lanes(&mut c, im, base)?)
            } else {
                None
            };
            c.expect(&[0x66, 15, 0xef, 0xc9])?;
            c.pad();
            let head = c.at;
            let (op, expr, extra) = if let Some(k) = k {
                c.expect(&[0xf3, 15, 0x6f, 0x1c, 0x17])?;
                if c.matches(&[0xf3, 15, 0x6f, 0x64, 0x17, 16, 0x66, 15]) {
                    let m = c.u8()?;
                    let sym = match m {
                        0xfe => format!("item.wrapping_add({k})"),
                        0xdb => format!("item & {k}"),
                        0xeb => format!("item | {k}"),
                        0xef => format!("item ^ {k}"),
                        _ => return None,
                    };
                    c.expect(&[0xda])?;
                    let op = fold_op(&mut c)?;
                    c.expect(&[0xcb, 0x66, 15, m, 0xe2, 0x66, 15, op, 0xc4])?;
                    (op, sym, Some((m, k)))
                } else {
                    c.expect(&[
                        0x66, 15, 0xfe, 0xcb, 0xf3, 15, 0x6f, 0x5c, 0x17, 16, 0x66, 15, 0xfe, 0xc3,
                        0x66, 15, 0xfe, 0xca, 0x66, 15, 0xfe, 0xc2,
                    ])?;
                    (0xfe, format!("item.wrapping_add({k})"), Some((0, k)))
                }
            } else {
                c.expect(&[0xf3, 15, 0x6f, 0x14, 0x17])?;
                let op = fold_op(&mut c)?;
                c.expect(&[0xca, 0xf3, 15, 0x6f, 0x54, 0x17, 16, 0x66, 15, op, 0xc2])?;
                (op, "item".to_owned(), None)
            };
            c.expect(&[0x48, 0x83, 0xc2, 32, 0x48, 0x39, 0xd0])?;
            back(&mut c, head)?;
            c.expect(&[0x66, 15, op, 0xc1])?;
            (op, 32, expr, extra)
        }
        _ => return None,
    };
    c.expect(&[
        0x66, 15, 0x70, 0xc8, 0xee, 0x66, 15, op, 0xc8, 0x66, 15, 0x70, 0xc1, 0x55, 0x66, 15, op,
        0xc1, 0x66, 15, 0x7e, 0xc0,
    ])?;
    let check = c.jump(0xeb)?;
    c.check(scalar_start)?;
    let (mem, reg, combine) = match op {
        0xfe => (3, 1, "u32::wrapping_add"),
        0xef => (0x33, 0x31, "|acc, item| acc ^ item"),
        0xeb => (11, 9, "|acc, item| acc | item"),
        _ => return None,
    };
    if ty == 8 {
        c.expect(&[15, 0xb6, 0x14, 15, reg, 0xd0])?
    } else if let Some((m, k)) = extra {
        c.expect(&[0x8b, 0x14, 0x8f])?;
        if m == 0 {
            c.expect(&[1, 0xd0])?;
        }
        let dst = match m {
            0 => 0xc0,
            0xfe => 0xc2,
            0xdb => 0xe2,
            0xeb => 0xca,
            0xef => 0xf2,
            _ => return None,
        };
        let scalar = if c.matches(&[0x83, dst]) {
            c.u8()? as i8 as u32
        } else {
            c.expect(&[0x81, dst])?;
            c.u32()?
        };
        if k != scalar {
            return None;
        }
        if m != 0 {
            c.expect(&[reg, 0xd0])?
        }
    } else {
        c.expect(&[mem, 4, 0x8f])?
    }
    c.expect(&[0x48, 0xff, 0xc1])?;
    c.check(check)?;
    c.expect(&[0x48, 0x39, 0xce])?;
    back(&mut c, scalar_start)?;
    c.expect(&[0xc3])?;
    c.finish()?;
    let items = if expr == "item" {
        "data.iter().copied()".into()
    } else {
        format!("data.iter().map(|&item| {expr})")
    };
    Some(scalar(
        &format!("data: &[u{ty}]"),
        "u32",
        format!("{items}.fold(0, {combine})"),
    ))
}
pub(super) fn executable<'a>(im: &'a Image, pc: u64) -> Option<&'a [u8]> {
    im.ranges.iter().find_map(|&(base, data, flags)| {
        if flags & 7 == 5 {
            data.get(usize::try_from(pc.checked_sub(base)?).ok()?..)
        } else {
            None
        }
    })
}
fn call(c: &mut Code, im: &Image, base: u64) -> Option<u64> {
    let t = if c.matches(&[255, 0x15]) {
        *im.relocations.get(&rip(c, base)?)?
    } else {
        c.matches(&[0x67]);
        c.expect(&[0xe8])?;
        rip(c, base)?
    };
    executable(im, t)?.first()?;
    Some(t)
}
fn alloc(c: &mut Code, im: &Image, base: u64) -> Option<()> {
    let mut pc = call(c, im, base)?;
    for _ in 0..3 {
        let mut op = Code {
            bytes: executable(im, pc)?,
            at: 0,
        };
        if op.matches(&[0xe9]) {
            pc = rip(&mut op, pc)?;
            continue;
        }
        // 0 < alignment = 4 <= min(16, byte length) on every path here.
        op.expect(&[
            0x48, 0x89, 0xfa, 0x48, 0x83, 0xfe, 17, 15, 0x92, 0xc0, 0x48, 0x39, 0xfe, 15, 0x96,
            0xc1, 0x84, 0xc8, 0x74, 9, 0x48, 0x89, 0xd7, 255, 0x25,
        ])?;
        return (im.slots.get(&rip(&mut op, pc)?)? == "malloc").then_some(());
    }
    None
}
pub(super) fn owned(mut c: Code, im: &Image, base: u64) -> Option<String> {
    if im.b.raw || !im.unlinked.is_empty() {
        return None;
    }
    let boxed = c.matches(&[0x53, 0x89, 0xfb]);
    let mut empty = 0;
    if !boxed {
        c.expect(&[
            0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x53, 0x50, 0x48, 0x89, 0xd3, 0x49, 0x89, 0xfe,
            0x48, 0x85, 0xd2,
        ])?;
        empty = c.jump(0x74)?;
        c.expect(&[0x49, 0x89, 0xf7, 0x4c, 0x8d, 0x24, 0x9d, 0, 0, 0, 0])?;
    }
    if *executable(im, call(&mut c, im, base)?)?.first()? != 0xc3 {
        return None;
    }
    if boxed {
        c.expect(&[0xbf, 4, 0, 0, 0, 0xbe, 4, 0, 0, 0])?
    } else {
        c.expect(&[0xbe, 4, 0, 0, 0, 0x4c, 0x89, 0xe7])?
    }
    alloc(&mut c, im, base)?;
    c.expect(&[0x48, 0x85, 0xc0])?;
    let error = c.jump(0x74)?;
    let mut error_done = false;
    let out = if boxed {
        c.expect(&[0x89, 0x18, 0x5b, 0xc3])?;
        c.check(error)?;
        c.expect(&[0xbf, 4, 0, 0, 0, 0xbe, 4, 0, 0, 0])?;
        scalar("value: u32", "Box<u32>", "Box::new(value)")
    } else {
        c.expect(&[0x48, 0x83, 0xfb, 8])?;
        let wide = c.jump(0x73)?;
        c.expect(&[0x31, 0xc9])?;
        let tail = c.jump(0xeb)?;
        c.check(empty)?;
        c.expect(&[0xb8, 4, 0, 0, 0])?;
        let out = c.jump(0xeb)?;
        c.check(wide)?;
        c.expect(&[
            0x48, 0xb9, 0xf8, 255, 255, 255, 255, 255, 255, 31, 0x48, 0x21, 0xd9, 0x49, 0x83, 0xe4,
            0xe0, 0x31, 0xd2, 0x66, 15, 0x6f, 5,
        ])?;
        let k = lanes(&mut c, im, base)?;
        c.pad();
        let head = c.at;
        c.expect(&[
            0xf3, 0x41, 15, 0x6f, 12, 0x17, 0xf3, 0x41, 15, 0x6f, 0x54, 0x17, 16, 0x66, 15, 0xfe,
            0xc8, 0x66, 15, 0xfe, 0xd0, 0xf3, 15, 0x7f, 12, 16, 0xf3, 15, 0x7f, 0x54, 16, 16, 0x48,
            0x83, 0xc2, 32, 0x49, 0x39, 0xd4,
        ])?;
        back(&mut c, head)?;
        if c.matches(&[0x48, 0x39, 0xcb]) {
            if c.jump(0x74)? != out {
                return None;
            }
            c.check(tail)?;
            c.expect(&[0xba])?;
            if c.u32()? != k {
                return None;
            }
            c.pad();
            let rem = c.at;
            c.expect(&[
                0x41, 0x8b, 0x34, 0x8f, 1, 0xd6, 0x89, 0x34, 0x88, 0x48, 0xff, 0xc1, 0x48, 0x39,
                0xcb,
            ])?;
            back(&mut c, rem)?;
        } else {
            let check = c.jump(0xeb)?;
            c.check(error)?;
            c.expect(&[0xbf, 4, 0, 0, 0, 0x4c, 0x89, 0xe6])?;
            call(&mut c, im, base)?;
            error_done = true;
            c.check(tail)?;
            c.expect(&[0x41, 0x8b, 0x14, 0x8f, 0x83, 0xc2])?;
            if c.u8()? as i8 as u32 != k {
                return None;
            }
            c.expect(&[0x89, 0x14, 0x88, 0x48, 0xff, 0xc1])?;
            c.check(check)?;
            c.expect(&[0x48, 0x39, 0xcb])?;
            back(&mut c, tail)?;
        }
        c.check(out)?;
        c.expect(&[
            0x49, 0x89, 0x1e, 0x49, 0x89, 0x46, 8, 0x49, 0x89, 0x5e, 16, 0x4c, 0x89, 0xf0, 0x48,
            0x83, 0xc4, 8, 0x5b, 0x41, 0x5c, 0x41, 0x5e, 0x41, 0x5f, 0xc3,
        ])?;
        if !error_done {
            c.check(error)?;
            c.expect(&[0xbf, 4, 0, 0, 0, 0x4c, 0x89, 0xe6])?;
        }
        scalar(
            "data: &[u32]",
            "Vec<u32>",
            format!("data.iter().map(|&item| item.wrapping_add({k})).collect()"),
        )
    };
    if !error_done {
        call(&mut c, im, base)?;
    }
    c.finish()?;
    Some(out)
}
