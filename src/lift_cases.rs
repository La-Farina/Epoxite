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
fn finish(mut c: Code) -> Option<String> {
    if c.matches(&[0xc3]) {
        return Some("x".into());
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
