//! Combine guards with bounded scalar loops or a tagged record load.
//! Extract constants only after validating all branch destinations.
use super::*;
fn tagged(base: u64, tag: u32) -> Option<String> {
    let tag = u8::try_from(tag).ok()?;
    let ty = format!("TaggedLimit{base:X}");
    let mut out = scalar(
        &format!("record: &{ty}, value: u32"),
        "bool",
        format!("record.tag == {tag} && value > record.limit"),
    );
    write!(
        out,
        "\n#[repr(C)]\npub struct {ty} {{\n    pub limit: u32,\n    pub tag: u8,\n}}\n"
    )
    .ok()?;
    Some(out)
}
fn fold(bound: u32, err: u32, seed: u32, rot: u32, k: u32) -> String {
    scalar("n: u32","u32",format!("if n > {bound} {{ return {err}; }}\n    let mut value = {seed}u32;\n    for _ in 0..n {{\n        value = value.rotate_left({rot}) ^ {k};\n    }}\n    value"))
}
pub(super) fn arm(base: u64, a: &[u32]) -> Option<String> {
    if let [0x39401008, 0xb9400009, cmp, 0x7a490020, 0x1a9f97e0, 0xd65f03c0] = a {
        if cmp & !(255 << 10) == 0x7100011f {
            return tagged(base, (cmp >> 10) & 255);
        }
    }
    let [limit, 0x6b09001f, 0x54000069, early, 0xd65f03c0, 0x2a0003e8, 0x340000e0, seed, key, eor, 0x71000508, 0x54ffffc1, 0xd65f03c0, empty, 0xd65f03c0] =
        a
    else {
        return None;
    };
    if seed != empty || eor & !(31 << 10) != 0x4ac00120 {
        return None;
    }
    let mov = |x: u32, r: u32| (x & !(65535 << 5) == (0x52800000 | r)).then_some((x >> 5) & 65535);
    Some(fold(
        mov(*limit, 9)?,
        mov(*early, 0)?,
        mov(*seed, 0)?,
        (32 - ((eor >> 10) & 31)) & 31,
        mov(*key, 9)?,
    ))
}
fn step(c: &mut Code) -> Option<(u32, u32)> {
    c.expect(&[0xc1, 0xc0])?;
    let rot = u32::from(c.u8()? & 31);
    let k = if c.matches(&[0x83, 0xf0]) {
        c.u8()? as i8 as u32
    } else {
        c.expect(&[0x35])?;
        c.u32()?
    };
    Some((rot, k))
}
pub(super) fn intel(base: u64, mut c: Code) -> Option<String> {
    if c.matches(&[0x80, 0x7f, 4]) {
        let tag = c.u8()?;
        c.expect(&[15, 0x94, 0xc1, 0x3b, 0x37, 15, 0x97, 0xc0, 0x20, 0xc8, 0xc3])?;
        c.finish()?;
        return tagged(base, tag.into());
    }
    let err = c.imm32(0)?;
    c.expect(&[0x81, 0xff])?;
    let limit = c.u32()?;
    let end = c.jump(0x77)?;
    c.expect(&[0x85, 0xff])?;
    let empty = c.jump(0x74)?;
    c.expect(&[0x89, 0xf9, 0x83, 0xe1])?;
    let stride = c.u8()?.checked_add(1)?;
    if !matches!(stride, 2 | 4 | 8 | 16) {
        return None;
    }
    let seed = c.imm32(0)?;
    c.expect(&[0x83, 0xff, stride])?;
    let rest = c.jump(0x72)?;
    c.expect(&[0x81, 0xe7])?;
    let mask = c.u32()?;
    // Bits proven zero by the early guard can be omitted from the mask.
    let active = u32::MAX.checked_shr(limit.leading_zeros()).unwrap_or(0);
    if mask & active != active & !(u32::from(stride) - 1) {
        return None;
    }
    c.pad();
    let head = c.at;
    let op = step(&mut c)?;
    for _ in 1..stride {
        if step(&mut c)? != op {
            return None;
        }
    }
    c.expect(&[0x83, 0xc7, stride.wrapping_neg()])?;
    if c.jump(0x75)? != head {
        return None;
    }
    c.expect(&[0x85, 0xc9])?;
    if c.jump(0x74)? != end {
        return None;
    }
    c.pad();
    c.check(rest)?;
    if step(&mut c)? != op {
        return None;
    }
    c.expect(&[0xff, 0xc9])?;
    if c.jump(0x75)? != rest {
        return None;
    }
    c.check(end)?;
    c.expect(&[0xc3])?;
    c.check(empty)?;
    if c.imm32(0)? != seed {
        return None;
    }
    c.expect(&[0xc3])?;
    c.finish()?;
    Some(fold(limit, err, seed, op.0, op.1))
}
#[test]
fn guarded_rotation_checks_exit_and_seed() {
    let mut a = [
        0x5284e209, 0x6b09001f, 0x54000069, 0x528009a0, 0xd65f03c0, 0x2a0003e8, 0x340000e0,
        0x528000e0, 0x52800f69, 0x4ac06d20, 0x71000508, 0x54ffffc1, 0xd65f03c0, 0x528000e0,
        0xd65f03c0,
    ];
    assert!(arm(0, &a).unwrap().contains("rotate_left(5) ^ 123"));
    for j in [2, 6, 10, 11, 13] {
        a[j] ^= 32;
        assert!(arm(0, &a).is_none());
        a[j] ^= 32
    }
}
