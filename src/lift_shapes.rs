//! Recovery from a complete call path or one guarded, immutable data access.
use super::*;

fn printer() -> Printer {
    Printer {
        w: 32,
        labels: BTreeMap::new(),
        used: BTreeSet::new(),
    }
}

pub(super) fn data(im: &Image, g: &Graph) -> Option<String> {
    if g.map.len() > 96 {
        return None;
    }
    if g.map.values().any(|i| i.table.is_some()) {
        if let Some((code, ..)) = lookup(im, g, g.map.values().map(|i| i.next).max()?) {
            return Some(code);
        }
    }
    if g.map.values().any(|i| i.load.is_some_and(|l| l.bits < 32)) {
        return record(g, im.abi);
    }
    None
}

// Require naturally aligned, non-overlapping fields of different widths.
// Preserve gaps explicitly and never reinterpret a host pointer.
fn record(g: &Graph, abi: u8) -> Option<String> {
    let mut fields = BTreeMap::new();
    let mut p = printer();
    let mut s = State::new(abi, 32);
    for i in g.map.values() {
        if matches!(i.flow, Flow::Return) && s.stack.is_empty() {
            if fields.len() < 2
                || fields.len() > 16
                || fields.values().collect::<BTreeSet<_>>().len() < 2
            {
                return None;
            }
            let result = s.get(0)?;
            let expr = p.value(&result, false)?;
            if !p.used.is_empty() || result.size() > 90 {
                return None;
            }
            let name = format!("Record{:X}", g.start);
            let mut out = format!(
                "(record: &{name}) -> u32 {{\n    {expr}\n}}\n\n#[repr(C)]\npub struct {name} {{\n"
            );
            let mut cursor = 0;
            for (off, bits) in fields {
                if off < cursor || !expr.contains(&format!("record.field_{off}")) {
                    return None;
                }
                if off > cursor {
                    writeln!(out, "    pub padding_{cursor}: [u8; {}],", off - cursor).ok()?
                }
                writeln!(out, "    pub field_{off}: u{bits},").ok()?;
                cursor = off + bits / 8;
            }
            out.push_str("}\n");
            return Some(out);
        }
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        if let Some(l) = i.load {
            if !matches!(l.bits, 8 | 16 | 32)
                || l.index.is_some()
                || l.post != 0
                || l.pair.is_some()
                || s.get(l.base)? != Arg(0)
                || l.dst == 4 && abi != 0
                || l.op.is_some() && l.bits != 32
                || !(0..=240).contains(&l.offset)
            {
                return None;
            }
            let off = l.offset as u8;
            if off % (l.bits / 8) != 0 || fields.insert(off, l.bits).is_some_and(|w| w != l.bits) {
                return None;
            }
            let key = Local(0, off);
            let mut value = format!("record.field_{off}");
            if l.bits < 32 {
                // Plain subregister loads retain high bytes on x86.
                if abi != 0 && i.text.contains("& !mask(") {
                    return None;
                }
                value = format!("u32::from({value})");
            }
            p.labels.insert(key.clone(), value);
            s.regs[l.dst as usize] = Some(if let Some(op) = l.op {
                simplify(op, s.get(l.dst)?, key, 32)
            } else {
                key
            });
        } else {
            if !matches!(
                i.action,
                Action::Assign(_, 32, ..) | Action::Push(_) | Action::Pop(_) | Action::Nop
            ) {
                return None;
            }
            s.run(i)?;
            if abi != 2 && i.written.iter().any(|&r| s.get(r) == Some(Arg(0))) {
                return None;
            }
        }
    }
    None
}

// Follow an unsigned upper bound to a read-only table. The other edge
// must return a constant. Unbounded index or an unknown base fails closed.
pub(super) fn tables(im: &Image, g: &mut Graph, end: u64) {
    if let Some((_, pc, reg, values)) = lookup(im, g, end) {
        let Some(ins) = g.map.get_mut(&pc) else {
            return;
        };
        let index = if im.abi == 1 {
            format!("s.r[{reg}]")
        } else {
            format!("s.r[{reg}] as u32 as u64")
        };
        ins.text=format!("                s.r[0]=*{values:?}.get({index} as usize).ok_or(\"lookup outside table\")?;\n");
        if ins.table_jump {
            ins.flow = Flow::Return
        }
    }
}
fn lookup(im: &Image, g: &Graph, end: u64) -> Option<(String, u64, u8, Vec<u64>)> {
    if im.b.raw
        || g.map.len() > 24
        || g.map
            .values()
            .filter(|i| matches!(i.flow, Flow::Branch(..)))
            .count()
            != 1
    {
        return None;
    }
    let mut s = State::new(im.abi, 32);
    let mut pc = g.start;
    let (mut hit, mut miss, n) = loop {
        let i = g.map.get(&pc)?;
        match &i.flow {
            Flow::Next => {
                s.run(i)?;
                pc = i.next
            }
            Flow::Branch(c, t) => {
                let test = s.branch(i, c)?;
                let K(k) = test.b else { return None };
                if test.signed || test.a != Arg(0) || k > 64 {
                    return None;
                }
                break match test.op {
                    ">" => (i.next, *t, k + 1),
                    ">=" => (i.next, *t, k),
                    "<" => (*t, i.next, k),
                    "<=" => (*t, i.next, k + 1),
                    _ => return None,
                };
            }
            _ => return None,
        }
    };
    if !(2..=64).contains(&n) {
        return None;
    }
    let mut other = s.clone();
    for _ in 0..8 {
        let i = g.map.get(&miss)?;
        if matches!(i.flow, Flow::Return) {
            break;
        }
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        other.run(i)?;
        miss = i.next;
    }
    if !matches!(g.map.get(&miss)?.flow, Flow::Return) || !other.stack.is_empty() {
        return None;
    }
    let K(default) = other.get(0)? else {
        return None;
    };
    for _ in 0..12 {
        let i = g.map.get(&hit)?;
        if !matches!(i.flow, Flow::Next) && !i.table_jump {
            return None;
        }
        if let Some((r, base, bits, 0)) = i.table {
            if !matches!(bits, 8 | 16 | 32)
                || !i.table_jump && !matches!(g.map.get(&i.next)?.flow, Flow::Return)
                || !s.stack.is_empty()
                || s.get(r)? != Arg(0)
            {
                return None;
            }
            // AArch64 uses UXTW. AMD64 needs a preceding zero-extending write.
            if im.abi == 1
                && !g
                    .map
                    .range(..hit)
                    .any(|(_, v)| matches!(v.action,Action::Assign(Some(d),32,..) if d==r))
            {
                return None;
            }
            let stride = if i.table_jump {
                if im.abi == 1 {
                    8
                } else {
                    4
                }
            } else {
                usize::from(bits / 8)
            };
            let mut values = Vec::new();
            let mut groups = BTreeMap::<u64, Vec<String>>::new();
            for k in 0..n {
                let addr = base.checked_add(k * stride as u64)?;
                if im.relocations.contains_key(&addr) {
                    return None;
                }
                let mut value = im.constant(addr, stride)?;
                if i.table_jump {
                    if value < i.next
                        || value.checked_add(6)? > end
                        || !im.ranges.iter().any(|&(v, d, p)| {
                            p & 1 != 0 && value >= v && value + 6 - v <= d.len() as u64
                        })
                    {
                        return None;
                    }
                    if im.literal(value, 1)? != 0xb8 || im.literal(value + 5, 1)? != 0xc3 {
                        return None;
                    }
                    value = im.literal(value + 1, 4)?;
                }
                values.push(value);
                if value != default {
                    groups.entry(value).or_default().push(k.to_string());
                }
            }
            let mut out = String::from("(x: u32) -> u32 {\n    match x {\n");
            let mut entries = groups.into_iter().collect::<Vec<_>>();
            entries.sort_by_key(|(_, v)| v[0].parse::<u32>().ok());
            for (v, keys) in entries {
                writeln!(out, "        {} => {v},", keys.join(" | ")).ok()?
            }
            writeln!(out, "        _ => {default},\n    }}\n}}").ok()?;
            return Some((out, hit, r, values));
        }
        if let Some((d, val)) = i.known {
            if !matches!(i.action, Action::Assign(..)) || i.slot.is_some() {
                return None;
            }
            s.regs[d as usize] = Some(K(val))
        } else {
            s.run(i)?
        }
        hit = i.next;
    }
    None
}

fn recursive(g: &Graph, abi: u8, name: &str) -> Option<String> {
    if g.map
        .values()
        .filter(|i| matches!(i.flow, Flow::Branch(..)))
        .count()
        != 1
    {
        return None;
    }
    let K(base) = summary(g, abi, &BTreeMap::new(), None, Some(true))? else {
        return None;
    };
    let sig = BTreeMap::from([(g.start, (name.into(), 1u8))]);
    let mut trace = Calls {
        signatures: &sig,
        sites: vec![],
    };
    let result = summary(g, abi, &BTreeMap::new(), Some(&mut trace), Some(false))?;
    let [(site, _, args)] = trace.sites.as_slice() else {
        return None;
    };
    let [Shift(1, x, k)] = args.as_slice() else {
        return None;
    };
    let K(shift) = **k else { return None };
    if **x != Arg(0) || !(1..32).contains(&shift) {
        return None;
    }
    let mut p = printer();
    let result_key = Local(*site, 0);
    let mut used = false;
    result.leaves(&mut |v| used |= *v == result_key);
    if !used {
        return None;
    }
    p.labels.insert(Arg(0), "n".into());
    p.labels.insert(result_key, "previous".into());
    let expr = p.value(&result, false)?;
    if p.used.iter().any(|&k| k != 0) {
        return None;
    }
    let prefix = if matches!(name, "n" | "previous") {
        "self::"
    } else {
        ""
    };
    Some(format!("(n: u32) -> u32 {{\n    if n == 0 {{\n        return {base};\n    }}\n    let previous = {prefix}{name}(n >> {shift});\n    {expr}\n}}\n"))
}

fn forward(g: &Graph, im: &Image, target: u64, name: &str, n: u8) -> Option<String> {
    if n > if im.abi == 1 { 6 } else { 8 } || g.map.len() > 8 {
        return None;
    }
    let word = if im.abi == 2 { 4 } else { 8 };
    let mut known = [None; 32];
    for i in g.map.values() {
        let checked =
            |a| im.constant(a, word) == Some(target) && im.literal(a, word) == Some(target);
        match i.flow {
            Flow::Next if matches!(i.action, Action::Nop) => (),
            Flow::Next => {
                let (d, v) = i.known?;
                let temp = match im.abi {
                    0 => (n..=17).contains(&d),
                    1 => {
                        matches!(d, 0 | 10 | 11)
                            || ![7, 6, 2, 1, 8, 9][..n as usize].contains(&d)
                                && matches!(d, 1 | 2 | 6..=9)
                    }
                    _ => matches!(d, 0..=2),
                };
                if !temp {
                    return None;
                }
                if let Some(slot) = i.slot {
                    if !checked(slot) {
                        return None;
                    }
                } else if !matches!(i.action, Action::Assign(_, 32 | 64, _, false)) {
                    return None;
                }
                known[d as usize] = Some(v)
            }
            Flow::Jump(t) if t == target && !i.via_got => {
                if let Some(r) = i.indirect {
                    if known[r as usize] != Some(t) {
                        return None;
                    }
                } else if let Some(slot) = i.slot {
                    if !checked(slot) {
                        return None;
                    }
                } else if !i.text.is_empty() {
                    return None;
                }
                let args = (0..n).map(|k| format!("arg{k}")).collect::<Vec<_>>();
                let sig = args
                    .iter()
                    .map(|x| format!("{x}: u32"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let prefix = if args.iter().any(|s| s == name) {
                    "self::"
                } else {
                    ""
                };
                return Some(format!(
                    "({sig}) -> u32 {{\n    {prefix}{name}({})\n}}\n",
                    args.join(", ")
                ));
            }
            _ => return None,
        }
    }
    None
}
pub(super) fn link(
    b: &BinaryInfo,
    im: &Image,
    units: &mut BTreeMap<u64, Unit>,
    graphs: &BTreeMap<u64, Graph>,
) {
    let names = b
        .funcs
        .iter()
        .map(|f| (f.address, ident(f)))
        .collect::<BTreeMap<_, _>>();
    let mut replacements = Vec::new();
    for (&addr, u) in units.iter() {
        if u.guard.is_some() || u.calls.len() != 1 || u.pretty.is_some() {
            continue;
        }
        let t = *u.calls.first().unwrap();
        let g = &graphs[&addr];
        let new = if t == addr {
            recursive(g, im.abi, &names[&addr])
        } else {
            units
                .get(&t)
                .and_then(arity)
                .and_then(|n| forward(g, im, t, &names[&t], n))
        };
        if let Some(src) = new {
            replacements.push((addr, src))
        }
    }
    for (a, src) in replacements {
        if let Some(u) = units.get_mut(&a) {
            u.pretty = Some(src);
            u.linked = true
        }
    }
}
