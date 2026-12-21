//! Small bounded dispatch tables. Prove the index bound before reading
//! immutable entries. Resolve a relative jump only to a fully decoded return.
use super::*;

pub(super) fn cases(selector: &str, values: &[String], default: &str) -> String {
    let mut text = format!("match {selector} {{\n");
    for (i, v) in values.iter().enumerate() {
        if v != default {
            writeln!(text, "        {i} => {v},").unwrap();
        }
    }
    write!(text, "        _ => {default},\n    }}").unwrap();
    word(text)
}

fn lookup(im: &Image, table: u64, last: u32, other: &str) -> Option<String> {
    if !(1..=63).contains(&last) {
        return None;
    }
    let mut data = Vec::new();
    for i in 0..=last {
        data.push(
            im.constant(table.checked_add(u64::from(i) * 4)?, 4)?
                .to_string(),
        );
    }
    Some(cases("x", &data, other))
}

pub(super) fn arm(im: &Image, pc: u64, a: &[u32]) -> Option<String> {
    let &[cmp, 0x540000a8, hi, lo, 0xb8605900, 0xd65f03c0, add, 0xd65f03c0] = a else {
        return None;
    };
    if cmp & !0x3ffc00 != 0x7100001f || add & !0x3ffc00 != 0x11000000 {
        return None;
    }
    let table = select::address(pc.checked_add(8)?, hi, lo, 8)?;
    lookup(
        im,
        table,
        imm12(cmp),
        &format!("x.wrapping_add({})", imm12(add)),
    )
}

// EAX starts as the original u32. Only a small pure ALU expression and a
// return are allowed at a target, including a direct return for identity.
// Follow a small linear sequence within a table arm. Only EAX initially
// contains the selector and ECX must be defined before use. Represent each
// value by its coefficient modulo 2^32, never by a sample input.
fn factor(mut c: Code) -> Option<u32> {
    let mut regs = [Some(1u32), None];
    for _ in 0..10 {
        let op = c.u8()?;
        if op == 0xc3 {
            return regs[0];
        }
        let m = c.u8()?;
        let (r, s) = (usize::from((m >> 3) & 7), usize::from(m & 7));
        if op == 0x8d {
            if m & 0xc7 != 4 || r > 1 {
                return None;
            }
            let sib = c.u8()?;
            let base = match sib & 7 {
                5 if c.u32()? == 0 => 0,
                k => (*regs.get(k as usize)?)?,
            };
            let index = (*regs.get(usize::from(sib >> 3 & 7))?)?;
            regs[r] = Some(base.wrapping_add(index << (sib >> 6)));
        } else {
            if m >> 6 != 3 || s > 1 {
                return None;
            }
            let x = || regs[s];
            let y = || *regs.get(r)?;
            regs[s] = Some(match op {
                0x89 => y()?,
                0x01 => x()?.wrapping_add(y()?),
                0x29 => x()?.wrapping_sub(y()?),
                0xc1 if r == 4 => x()? << (c.u8()? & 31),
                0xd1 if r == 4 => x()? << 1,
                _ => return None,
            })
        }
    }
    None
}

fn finish(mut c: Code) -> Option<String> {
    if c.matches(&[0xc3]) {
        return Some("x".into());
    }
    if let Some(k) = factor(c) {
        return Some(format!("x.wrapping_mul({k})"));
    }
    let (kind, k) = match c.u8()? {
        0x83 => {
            let op = c.u8()?;
            if !matches!(op, 0xc0 | 0xf0 | 0xe8) {
                return None;
            }
            (op, c.u8()? as i8 as u32)
        }
        0x05 => (0xc0, c.u32()?),
        0x35 => (0xf0, c.u32()?),
        0x2d => (0xe8, c.u32()?),
        0x69 => {
            c.expect(&[0xc0])?;
            (1, c.u32()?)
        }
        0x6b => {
            c.expect(&[0xc0])?;
            (1, c.u8()? as i8 as u32)
        }
        0xb8 => (2, c.u32()?),
        _ => return None,
    };
    c.expect(&[0xc3])?;
    Some(match kind {
        0xc0 => format!("x.wrapping_add({k})"),
        0xe8 => format!("x.wrapping_sub({k})"),
        0xf0 => format!("x ^ {k}"),
        1 => format!("x.wrapping_mul({k})"),
        2 => k.to_string(),
        _ => return None,
    })
}

pub(super) fn x86(mut c: Code, im: &Image, pc: u64) -> Option<String> {
    c.expect(&[0x89, 0xf8])?;
    if c.matches(&[0x83, 0xff]) {
        let n = c.u8()?;
        let miss = c.jump(0x77)?;
        c.expect(&[0x89, 0xc0, 0x48, 0x8d, 0x0d])?;
        let offset = c.u32()? as i32;
        let table = pc
            .checked_add(c.at as u64)?
            .checked_add_signed(offset.into())?;
        c.expect(&[0x8b, 4, 0x81, 0xc3])?;
        c.check(miss)?;
        return lookup(im, table, n.into(), &finish(c)?);
    }
    c.expect(&[0x89, 0xf9])?;
    let (selector, last) = if c.matches(&[0x83, 0xe1]) {
        let mask = c.u8()?;
        if mask == 0 || mask > 63 || !(mask + 1).is_power_of_two() {
            return None;
        }
        (format!("x & {mask}"), u32::from(mask))
    } else {
        c.expect(&[0xc1, 0xe9])?;
        let n = c.u8()?;
        if !(26..=31).contains(&n) {
            return None;
        }
        (format!("x >> {n}"), u32::MAX >> n)
    };
    c.expect(&[0x48, 0x8d, 0x15])?;
    let offset = c.u32()? as i32;
    let table = pc
        .checked_add(c.at as u64)?
        .checked_add_signed(offset.into())?;
    c.expect(&[0x48, 0x63, 0x0c, 0x8a, 0x48, 1, 0xd1, 0xff, 0xe1])?;
    let mut values = Vec::new();
    for index in 0..=last {
        let offset = im.constant(table.checked_add(u64::from(index) * 4)?, 4)? as i32;
        let dst = table.checked_add_signed(offset.into())?.checked_sub(pc)?;
        let at = usize::try_from(dst).ok()?;
        if at < c.at || at >= c.bytes.len() {
            return None;
        }
        values.push(finish(Code { bytes: c.bytes, at })?);
    }
    Some(cases(&selector, &values, &values[last as usize]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_proven_return_finishes_a_case() {
        let read = |bytes: &[u8]| finish(Code { bytes, at: 0 });
        assert_eq!(
            read(&[0x6b, 0xc0, 7, 0xc3]).as_deref(),
            Some("x.wrapping_mul(7)")
        );
        assert_eq!(
            read(&[0x83, 0xc0, 255, 0xc3]).as_deref(),
            Some("x.wrapping_add(4294967295)")
        );
        assert!(read(&[0x6b, 0xc1, 7, 0xc3]).is_none());
        assert!(read(&[0x83, 0xc0, 1, 0xcc]).is_none());
        assert!(read(&[0x05, 1, 0, 0]).is_none());
    }
}

#[test]
fn scaled_dispatch_requires_a_defined_register() {
    let run = |bytes: &[u8]| factor(Code { bytes, at: 0 });
    assert_eq!(run(&[0x8d, 0x0c, 0x80, 0x8d, 0x04, 0x48, 0xc3]), Some(11));
    assert_eq!(run(&[0x01, 0xc8, 0xc3]), None);
    assert_eq!(run(&[0x8d, 0x04, 0x80]), None);
}
