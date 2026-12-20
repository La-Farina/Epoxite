//! Borrowed record graphs, tagged payloads and standard collection access.
//! Addresses only identify distinct generated types. No host loads or casts.
use super::*;
const RET: u32 = 0xd65f03c0;

pub(super) fn nested(g: &Graph, abi: u8) -> Option<String> {
    if abi > 1 || !(4..=36).contains(&g.map.len()) {
        return None;
    }
    let mut s = State::new(abi, 32);
    s.regs.fill(None);
    let mut paths = [None; 32];
    paths[if abi == 0 { 0 } else { 7 }] = Some(0usize);
    let mut fields: [BTreeMap<u8, u8>; 3] = Default::default();
    let mut links = [None; 2];
    let mut p = Printer {
        w: 32,
        labels: BTreeMap::new(),
        used: BTreeSet::new(),
    };
    let mut at = g.start;
    let valid = |r: u8| {
        if abi == 0 {
            r < 18
        } else {
            matches!(r,0..=2|6..=11)
        }
    };
    for (&pc, i) in &g.map {
        if at != pc || i.written.iter().any(|r| !valid(*r)) {
            return None;
        }
        at = i.next;
        if matches!(i.flow, Flow::Return) {
            let depth = if links[1].is_some() { 3 } else { 2 };
            if pc != *g.map.keys().next_back()? || fields[..depth].iter().any(|f| f.len() < 2) {
                return None;
            }
            let value = s.get(0)?;
            if value.size() > 64 {
                return None;
            }
            let expr = p.value(&value, false)?;
            let outer = format!("Envelope{:X}", g.start);
            let inner = format!("Fields{:X}", g.start);
            let mut code = scalar(&format!("record: &{outer}<'_>"), "u32", expr.clone());
            let mut types = vec![format!("{outer}<'a>")];
            if depth == 3 {
                types.push(format!("Branch{:X}<'a>", g.start));
            }
            types.push(inner);
            for (level, name) in types.iter().enumerate() {
                writeln!(code, "\n#[repr(C)]\npub struct {name} {{").ok()?;
                let mut end = 0;
                for (&offset, &bits) in &fields[level] {
                    if offset < end {
                        return None;
                    }
                    if offset > end {
                        writeln!(code, "    pub padding_{end}: [u8; {}],", offset - end).ok()?
                    }
                    if bits == 64 {
                        if links.get(level)? != &Some(offset) {
                            return None;
                        }
                        let child = types.get(level + 1)?;
                        writeln!(code, "    pub inner: &'a {child},").ok()?;
                    } else {
                        let field = format!("field_{offset}");
                        let q = format!("record.{}", "inner.".repeat(level));
                        if !expr.match_indices(&format!("{q}{field}")).any(|(idx, t)| {
                            !expr
                                .as_bytes()
                                .get(idx + t.len())
                                .is_some_and(u8::is_ascii_digit)
                        }) {
                            return None;
                        }
                        writeln!(code, "    pub {field}: u{bits},").ok()?;
                    }
                    end = offset.checked_add(bits / 8)?;
                }
                code.push_str("}\n");
            }
            return Some(code);
        }
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        if let Some(l) = i.load {
            if l.post != 0
                || l.index.is_some()
                || !(0..=224).contains(&l.offset)
                || !matches!(l.bits, 8 | 16 | 32 | 64)
                || l.offset % (l.bits / 8) as i64 != 0
            {
                return None;
            }
            let level = paths[l.base as usize]?;
            let off = l.offset as u8;
            if l.bits == 64 {
                if links.get_mut(level)?.replace(off).is_some()
                    || l.op.is_some()
                    || l.pair.is_some()
                    || fields[level].insert(off, 64).is_some()
                {
                    return None;
                }
                paths[l.dst as usize] = Some(level + 1);
                s.regs[l.dst as usize] = None;
                continue;
            }
            if l.bits != 32 && (l.op.is_some() || i.text.contains("& !mask(")) {
                return None;
            }
            for (j, d) in std::iter::once(l.dst).chain(l.pair).enumerate() {
                let off = off + 4 * j as u8;
                if fields[level]
                    .insert(off, l.bits)
                    .is_some_and(|v| v != l.bits)
                {
                    return None;
                }
                let key = Local(level as u64, off);
                let mut label = format!("record.{}field_{off}", "inner.".repeat(level));
                if l.bits < 32 {
                    label = format!("u32::from({label})")
                }
                p.labels.insert(key.clone(), label);
                paths[d as usize] = None;
                s.regs[d as usize] = Some(if let Some(op) = l.op {
                    simplify(op, s.get(d)?, key, 32)
                } else {
                    key
                });
            }
        } else {
            if !matches!(i.action, Action::Assign(Some(_), 32, ..) | Action::Nop) {
                return None;
            }
            s.run(i)?;
            for &d in &i.written {
                paths[d as usize] = None
            }
        }
    }
    None
}
fn default(k: u32) -> String {
    scalar("value: Option<u32>", "u32", format!("value.unwrap_or({k})"))
}
fn tag(pc: u64, mul: u32) -> String {
    let ty = format!("Tagged{pc:X}");
    format!("(item: &{ty}) -> u32 {{\n    match *item {{\n        {ty}::Case0(v) => v.wrapping_add(1),\n        {ty}::Case1(v) => v.wrapping_mul({mul}),\n        {ty}::Other(v) => v,\n    }}\n}}\n\n// Inferred tag and payload. Other groups all remaining tag values.\n#[derive(Clone, Copy, Debug)]\npub enum {ty} {{ Case0(u32), Case1(u32), Other(u32) }}\n")
}
fn truncate(n: Option<u32>) -> String {
    // This layout does not establish the element type. Don't invent a stride.
    let (param, x): (&str, String) =
        n.map_or((", limit: usize", "limit".into()), |v| ("", v.to_string()));
    format!("(data: &mut Vec<impl Copy>{param}) {{\n    data.truncate({x});\n}}\n")
}
fn read_vec(which: &str) -> String {
    let extra = if which == "get(index)" {
        ", index: usize"
    } else {
        ""
    };
    scalar(
        &format!("data: &Vec<u32>{extra}"),
        "Option<u32>",
        format!("data.{which}.copied()"),
    )
}
pub(super) fn arm_data(pc: u64, a: &[u32]) -> Option<String> {
    Some(match *a {
        [k, 0x9ba87c01, 0xf2607c3f, 0x1a9f17e0, RET] if k & !0x1fffe0 == 0x52800008 => scalar(
            "x: u32",
            "Option<u32>",
            format!("x.checked_mul({})", imm16(k)),
        ),
        [0x2a0003e1, 0x52800020, RET] => scalar("x: u32", "Option<u32>", "Some(x)"),
        [0x2a0003e8, 0x52800020, shift, RET]
            if shift & !0x1f7c00 == 0x53000101
                && ((shift >> 16) & 31) == ((shift >> 10) & 31) + 1 =>
        {
            scalar(
                "x: u32",
                "Option<u32>",
                format!("Some(x << {})", 32 - ((shift >> 16) & 31)),
            )
        }
        [k, 0x7200001f, 0x1a881020, RET] if k & !0x1fffe0 == 0x52800008 => default(imm16(k)),
        [0x29402009, add, 0x7100053f, 0x1a88014a, 0x7100013f, 0x1a881540, RET]
            if add & !0x7c00 == 0x0b08010a =>
        {
            tag(pc, (1u32 << ((add >> 10) & 31)) + 1)
        }
        [0xf9400808, 0xeb08003f, 0x54000048, 0xf9000801, RET] => truncate(None),
        [0xf9400808, cmp, 0x54000063, k, 0xf9000808, RET]
            if cmp & !0x3ffc00 == 0xf100011f
                && k & !0x1fffe0 == 0x52800008
                && imm12(cmp) == imm16(k) =>
        {
            truncate(Some(imm16(k)))
        }
        [0xf9400808, 0xb40000a8, 0xf9400408, 0x52800020, 0xb9400101, RET, 0x2a1f03e0, RET] => {
            read_vec("first()")
        }
        [0xf9400808, 0xeb08003f, 0x540000a2, 0xf9400408, 0x52800020, 0xb8617901, RET, 0x2a1f03e0, RET] => {
            read_vec("get(index)")
        }
        [0xf9400808, 0xb40000c8, 0xf9400409, 0x52800020, 0x8b080928, 0xb85fc101, RET, 0x2a1f03e0, RET] => {
            read_vec("last()")
        }
        _ => return None,
    })
}
pub(super) fn intel_data(pc: u64, mut c: Code) -> Option<String> {
    c.matches(&[0xf3, 0x0f, 0x1e, 0xfa]);
    let s = if c.matches(&[0x89, 0xf8, 0xba]) {
        let k = c.u32()?;
        c.expect(&[
            0x31, 0xc9, 0xf7, 0xe2, 0x89, 0xc2, 15, 0x91, 0xc1, 0x89, 0xc8, 0xc3,
        ])?;
        scalar("x: u32", "Option<u32>", format!("x.checked_mul({k})"))
    } else if c.matches(&[0xb8, 1, 0, 0, 0, 0x89, 0xfa, 0xc3]) {
        scalar("x: u32", "Option<u32>", "Some(x)")
    } else if c.matches(&[0xc1, 0xe7]) {
        let k = c.u8()? & 31;
        c.expect(&[0xb8, 1, 0, 0, 0, 0x89, 0xfa, 0xc3])?;
        scalar("x: u32", "Option<u32>", format!("Some(x << {k})"))
    } else if c.matches(&[0x40, 0xf6, 0xc7, 1, 0xb8]) {
        let k = c.u32()?;
        c.expect(&[0x0f, 0x45, 0xc6, 0xc3])?;
        default(k)
    } else if c.matches(&[
        0x8b, 0x0f, 0x8b, 0x47, 4, 0x85, 0xc9, 0x74, 9, 0x83, 0xf9, 1, 0x75, 3, 0x8d, 4,
    ]) {
        let index = c.u8()?;
        if index & 63 != 0 {
            return None;
        }
        c.expect(&[0xc3, 0xff, 0xc0, 0xc3])?;
        tag(pc, 1 + (1 << (index >> 6)))
    } else if c.matches(&[0x48, 0x3b, 0x77, 16, 0x77, 4, 0x48, 0x89, 0x77, 16, 0xc3]) {
        truncate(None)
    } else if c.matches(&[0x48, 0x83, 0x7f, 16]) {
        let n = c.u8()?;
        if n == 0 {
            c.expect(&[
                0x74, 12, 0x48, 0x8b, 0x47, 8, 0x8b, 0x10, 0xb8, 1, 0, 0, 0, 0xc3, 0x31, 0xc0, 0xc3,
            ])?;
            read_vec("first()")
        } else {
            c.expect(&[0x72, 8, 0x48, 0xc7, 0x47, 16])?;
            if n >= 128 || c.u32()? != n as u32 {
                return None;
            }
            c.expect(&[0xc3])?;
            truncate(Some(n as u32))
        }
    } else {
        let which = if c.matches(&[
            0x48, 0x3b, 0x77, 16, 0x73, 13, 0x48, 0x8b, 0x47, 8, 0x8b, 0x14, 0xb0,
        ]) {
            "get(index)"
        } else {
            c.expect(&[
                0x48, 0x8b, 0x47, 16, 0x48, 0x85, 0xc0, 0x74, 14, 0x48, 0x8b, 0x4f, 8, 0x8b, 0x54,
                0x81, 0xfc,
            ])?;
            "last()"
        };
        c.expect(&[0xb8, 1, 0, 0, 0, 0xc3, 0x31, 0xc0, 0xc3])?;
        read_vec(which)
    };
    c.finish()?;
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_requires_guard_and_matching_value() {
        let mut a = [
            0xf9400808, 0xf100251f, 0x54000063, 0x52800128, 0xf9000808, RET,
        ];
        assert!(arm_data(0, &a).unwrap().contains("truncate(9)"));
        a[2] ^= 1;
        assert!(arm_data(0, &a).is_none());
        a[2] ^= 1;
        a[3] ^= 32;
        assert!(arm_data(0, &a).is_none());
        let parse = |bytes: &[u8]| intel_data(0, Code { bytes, at: 0 });
        let mut x = [
            0x48, 0x83, 0x7f, 16, 9, 0x72, 8, 0x48, 0xc7, 0x47, 16, 9, 0, 0, 0, 0xc3,
        ];
        assert!(parse(&x).unwrap().contains("truncate(9)"));
        x[11] = 8;
        assert!(parse(&x).is_none());
        x[11] = 9;
        x[6] = 7;
        assert!(parse(&x).is_none());
    }

    #[test]
    fn tag_and_payload_must_come_from_the_expected_fields() {
        let mut ops = [
            0x29402009, 0x0b08050a, 0x7100053f, 0x1a88014a, 0x7100013f, 0x1a881540, RET,
        ];
        assert!(arm_data(0x444, &ops).unwrap().contains("wrapping_mul(3)"));
        ops[0] ^= 1;
        assert!(arm_data(0x444, &ops).is_none());
        ops[0] ^= 1;
        ops[4] ^= 0x400;
        assert!(arm_data(0x444, &ops).is_none());
    }
}
