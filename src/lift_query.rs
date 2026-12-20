//! Slice queries. Recover only complete, bounded control-flow shapes.
//! A byte length and an element count must agree at the access and back edge.
use super::*;

fn ordinary(i: &Inst) -> bool {
    matches!(i.flow, Flow::Next)
}
fn plain(i: &Inst) -> bool {
    ordinary(i) && matches!(i.action, Action::Nop) && i.text.is_empty()
}
fn branch(i: &Inst, code: u8, to: u64) -> bool {
    matches!(&i.flow,Flow::Branch(c,t) if condition(c)==Some(code)&&*t==to)
}
fn compare(i: &Inst, w: u8, l: u8, r: E) -> bool {
    ordinary(i)
        && matches!(&i.action,Action::Assign(None,b,Bin(Sub,x,y),true)
    if *b==w && **x==RegIn(l)&&**y==r)
}
fn zero(i: &Inst, r: u8) -> bool {
    ordinary(i)
        && matches!(&i.action,Action::Assign(Some(d),32|64,e,_) if *d==r &&
  (matches!(e,K(0)) || matches!(e,Bin(Xor,l,r) if l==r) || matches!(e,Bin(Or,l,r) if **l==K(0)&&**r==K(0))))
}
fn copy(i: &Inst, d: u8, r: u8) -> bool {
    ordinary(i)
        && matches!(&i.action,Action::Assign(Some(dst),64,e,false) if *dst==d &&
    (e==&RegIn(r)||matches!(e,Bin(Or,l,b) if **l==K(0)&&**b==RegIn(r))))
}
fn test_expr(bits: u8, k: u8, c: u64, all: bool) -> Option<String> {
    if !matches!(bits, 8 | 16 | 32) || c > mask(bits) {
        return None;
    }
    let mut op = if all { k } else { k ^ 1 };
    let mut n = c;
    if matches!(op, 8 | 9 | 12 | 13) && c == 0 {
        n = 1u64 << (bits - 1);
        op = if op % 2 == 0 { 3 } else { 2 };
    }
    let sign = match op {
        2 => "<",
        3 => ">=",
        4 => "==",
        5 => "!=",
        6 => "<=",
        7 => ">",
        _ => return None,
    };
    let expr = match (sign, all) {
        ("==", false) => format!("data.contains(&{n})"),
        ("!=", true) => format!("!data.contains(&{n})"),
        ("<", true) if bits == 8 && n == 128 => "data.is_ascii()".into(),
        (">=", false) if bits == 8 && n == 128 => "!data.is_ascii()".into(),
        _ => format!(
            "data.iter().{}(|&item| item {sign} {n})",
            if all { "all" } else { "any" }
        ),
    };
    Some(format!("(data: &[u{bits}]) -> bool {{\n    {expr}\n}}\n"))
}
fn scale(i: &Inst, r: u8, step: u64) -> bool {
    ordinary(i)
        && matches!(&i.action,Action::Assign(Some(dst),64,Shift(0,val,k),_)
       if *dst==r && **val==RegIn(1) && **k==K(u64::from(step.trailing_zeros())))
}
fn scan(g: &Graph, abi: u8) -> Option<String> {
    let ops = g
        .map
        .iter()
        .filter(|(_, i)| !plain(i))
        .map(|(&pc, i)| (pc, i))
        .collect::<Vec<_>>();
    let [init @ .., (head, mov), (_, cmp), (_, end), (_, next), (_, read), (_, back), (exit, final_cmp), (_, flag), (_, ret)] =
        ops.as_slice()
    else {
        return None;
    };
    if !matches!(ret.flow, Flow::Return) || !ordinary(flag) {
        return None;
    }
    let (0, k @ (4 | 5)) = flag.predicate? else {
        return None;
    };
    if abi == 1 {
        let (7, idx, 1, 0, bits, c) = read.indexed_cmp? else {
            return None;
        };
        let (cursor, base, step, 64) = next.lea_step? else {
            return None;
        };
        if !matches!(bits, 8 | 16 | 32)
            || step != i64::from(bits / 8)
            || base != idx
            || ![0, 1, 2, 8, 9, 10, 11].contains(&idx)
            || ![0, 1, 2, 8, 9, 10, 11].contains(&cursor)
            || idx == cursor
            || !copy(mov, idx, cursor)
            || !compare(cmp, 64, 6, RegIn(cursor))
            || !branch(end, 4, *exit)
            || !ordinary(read)
            || !ordinary(next)
            || !compare(final_cmp, 64, 6, RegIn(idx))
        {
            return None;
        }
        match init {
            [(_, z)] if bits == 8 && zero(z, cursor) => (),
            [(_, shift), (_, z)]
                if bits > 8
                    && zero(z, cursor)
                    && matches!(&shift.action,Action::Assign(Some(6),64,Shift(0,x,n),_) if **x==RegIn(6)&&**n==K(u64::from(bits/8).trailing_zeros() as u64))
                    && ordinary(shift) =>
            {
                ()
            }
            _ => return None,
        }
        let Flow::Branch(cond, t) = &back.flow else {
            return None;
        };
        if *t != *head {
            return None;
        }
        return test_expr(bits, condition(cond)?, c, k == 4);
    }
    None
}
fn arm_scan(g: &Graph) -> Option<String> {
    let ops = g
        .map
        .iter()
        .filter(|(_, i)| !plain(i))
        .map(|(&pc, i)| (pc, i))
        .collect::<Vec<_>>();
    let [init @ .., (head, mov), (_, end), (_, read), (_, a), (_, b), (_, back), (exit, final_cmp), (_, flag), (_, ret)] =
        ops.as_slice()
    else {
        return None;
    };
    let (0, k @ (4 | 5)) = flag.predicate? else {
        return None;
    };
    let Action::Zero(count, 64, true) = end.action else {
        return None;
    };
    let Action::Assign(Some(saved), 64, _, false) = mov.action else {
        return None;
    };
    let Load {
        base: 0,
        index: None,
        offset: 0,
        post,
        bits,
        dst,
        pair: None,
        op: None,
    } = read.load?
    else {
        return None;
    };
    if !matches!(bits, 8 | 16 | 32)
        || post != i64::from(bits / 8)
        || saved == count
        || saved == dst
        || ![count, dst, saved].iter().all(|r| (1..=17).contains(r))
        || !copy(mov, saved, count)
        || !matches!(end.flow,Flow::Branch(_,t) if t==*exit)
        || !ordinary(read)
        || !ordinary(a)
        || !ordinary(b)
        || !compare(final_cmp, 64, saved, K(0))
        || !ordinary(flag)
        || !matches!(ret.flow, Flow::Return)
    {
        return None;
    }
    match init {
        [] if bits == 8 && count == 1 => (),
        [(_, s)] if bits > 8 && scale(s, count, post as u64) => (),
        _ => return None,
    }
    let (dec, cmp) = if matches!(a.action, Action::Assign(None, ..)) {
        (b, a)
    } else {
        (a, b)
    };
    if !matches!(&dec.action,Action::Assign(Some(d),64,Bin(Sub,x,y),false)
        if *d==count&&**x==RegIn(saved)&&**y==K(post as u64))
        || (dst == count && std::ptr::eq(*dec, *a))
    {
        return None;
    }
    let Action::Assign(None, 32, Bin(Sub, x, c), true) = &cmp.action else {
        return None;
    };
    let K(n) = **c else { return None };
    let Flow::Branch(cond, t) = &back.flow else {
        return None;
    };
    if **x != RegIn(dst) || *t != *head {
        return None;
    }
    let cc = condition(cond)?;
    if cc > 7 {
        return None;
    }
    test_expr(bits, cc, n, k == 4)
}

// Follow the nonempty and empty arms independently. A returned Some must
// have a payload sourced exactly at ptr + len * sizeof(T) - sizeof(T).
fn last(g: &Graph, abi: u8) -> Option<String> {
    let ptr = if abi == 2 { 32 } else { 64 };
    let mut state = State::new(abi, ptr);
    let (_, empty, hot) = guard(g, g.start, &mut state, 1, ptr)?;
    let payload = if abi == 0 { 1 } else { 2 };
    let mut width = 0;
    for (mut pc, present) in [(hot, true), (empty, false)] {
        let mut s = state.clone();
        let mut loaded = false;
        let mut flags_w = ptr;
        let mut done = false;
        let item = Local(1, 2);
        for _ in 0..16 {
            let i = g.map.get(&pc)?;
            match i.flow {
                Flow::Return => {
                    if loaded != present
                        || s.get(0)? != K(u64::from(present))
                        || (present && s.get(payload)? != item)
                        || !s.stack.is_empty()
                    {
                        return None;
                    }
                    done = true;
                    break;
                }
                Flow::Next => (),
                Flow::Jump(t) if t >= i.next && i.indirect.is_none() => {
                    pc = t;
                    continue;
                }
                _ => return None,
            }
            if let Some(l) = i.load {
                if !present
                    || loaded
                    || l.op.is_some()
                    || l.post != 0
                    || l.pair.is_some()
                    || !matches!(l.bits, 8 | 16 | 32)
                {
                    return None;
                }
                let scale = u64::from(l.bits / 8);
                if l.offset != -(scale as i64) {
                    return None;
                }
                if let Some((ix, m)) = l.index {
                    if s.get(l.base)? != Arg(0) || s.get(ix)? != Arg(1) || m != scale {
                        return None;
                    }
                } else {
                    let amount = if scale == 1 {
                        Arg(1)
                    } else {
                        shift(0, Arg(1), K(scale.trailing_zeros() as u64))
                    };
                    if s.get(l.base)? != simplify(Add, Arg(0), amount, ptr) {
                        return None;
                    }
                }
                width = l.bits;
                loaded = true;
                s.regs[l.dst as usize] = Some(item.clone());
            } else if let Some((0, 5)) = i.predicate {
                let t = s.test(5)?;
                if t.a != Arg(1) || t.b != K(0) || flags_w != ptr {
                    return None;
                }
                s.regs[0] = Some(K(u64::from(present)));
            } else if !present
                && abi == 0
                && matches!(&i.action,Action::Assign(Some(1),32,Bin(Or,z,r),false) if **z==K(0)&&matches!(**r,RegIn(8..=17)))
            {
                s.regs[1] = None;
            } else {
                if let Action::Assign(_, w, _, true) = i.action {
                    flags_w = w;
                }
                step(&mut s, i)?;
                if s.w != ptr
                    && i.written
                        .iter()
                        .any(|&r| matches!(s.get(r), Some(Arg(0 | 1))))
                {
                    return None;
                }
            }
            pc = i.next;
        }
        if !done {
            return None;
        }
    }
    Some(format!(
        "(data: &[u{width}]) -> Option<u{width}> {{\n    data.last().copied()\n}}\n"
    ))
}
fn suffix(g: &Graph, abi: u8) -> Option<String> {
    let mut s = State::new(abi, 64);
    let mut pc = g.start;
    let mut value = None;
    let mut loaded = false;
    let mut size = 0;
    for _ in 0..18 {
        let i = g.map.get(&pc)?;
        if let Flow::Branch(c, fail) = &i.flow {
            let t = s.branch(i, c)?;
            let K(n @ (1 | 2 | 4 | 8)) = t.b else {
                return None;
            };
            if size != 0 || t.a != Arg(1) || t.signed || s.w != 64 {
                return None;
            }
            let (empty, read) = match t.op {
                "<" => (*fail, i.next),
                ">=" => (i.next, *fail),
                _ => return None,
            };
            if finish(g, empty, s.clone())? != K(0) {
                return None;
            }
            size = n;
            pc = read;
            continue;
        } else if !ordinary(i) {
            return None;
        } else if let Some((7, 6, 1, off, bits, v)) = i.indexed_cmp {
            if abi != 1
                || s.get(7)? != Arg(0)
                || s.get(6)? != Arg(1)
                || off != -(size as i64)
                || bits as u64 != size * 8
                || value.is_some()
            {
                return None;
            }
            value = Some(v)
        } else if let Some(l) = i.load {
            if abi != 0
                || loaded
                || size == 0
                || l.index.is_some()
                || l.post != 0
                || l.pair.is_some()
                || l.op.is_some()
                || l.offset != -(size as i64)
                || l.bits as u64 != size * 8
                || s.get(l.base)? != binary(Add, Arg(0), Arg(1))
            {
                return None;
            }
            loaded = true;
            s.regs[l.dst as usize] = Some(Local(1, 0));
        } else if let Some((0, 4)) = i.predicate {
            if size == 0 || !matches!(g.map.get(&i.next)?.flow, Flow::Return) {
                return None;
            }
            let v = if abi == 1 {
                value?
            } else {
                let t = s.test(4)?;
                if t.a != Local(1, 0) || s.w != if size == 8 { 64 } else { 32 } {
                    return None;
                }
                let K(n) = t.b else { return None };
                n
            };
            if v > mask((size * 8) as u8) {
                return None;
            }
            let literal = paths::literal(&v.to_le_bytes()[..size as usize]);
            return Some(format!(
                "(data: &[u8]) -> bool {{\n    data.ends_with({literal})\n}}\n"
            ));
        } else {
            if value.is_some() {
                return None;
            }
            step(&mut s, i)?;
            if s.w != 64
                && i.written.iter().any(|&r| {
                    s.get(r).is_some_and(|e| {
                        let mut p = false;
                        e.leaves(&mut |v| p |= matches!(v, Arg(_)));
                        p
                    })
                })
            {
                return None;
            }
        }
        pc = i.next;
    }
    None
}
// A position result uses a tag plus a full-width index. Require the exact
// cursor, both None exits and equality test, including the loop back edge.
fn position(g: &Graph, abi: u8) -> Option<String> {
    let ops = g
        .map
        .iter()
        .filter(|(_, i)| !plain(i))
        .map(|(&pc, i)| (pc, i))
        .collect::<Vec<_>>();
    let one =
        |i: &Inst| ordinary(i) && matches!(i.action, Action::Assign(Some(0), 32 | 64, K(1), false));
    let inc = |i: &Inst, r: u8| {
        ordinary(i)
            && matches!(&i.action,Action::Assign(Some(d),64,Bin(Add|Inc,x,k),_)if *d==r&&**x==RegIn(r)&&**k==K(1))
    };
    let ret = |i: &Inst| matches!(i.flow, Flow::Return);
    let value = match (abi, ops.as_slice()) {
        (
            1,
            [(_, test), (_, guard), (_, z0), (_, z2), (head, read), (_, found), (_, next), (_, cmp), (_, back), (_, end), (_, r1), (empty, e2), (_, e0), (_, r2), (hit, tag), (_, r3)],
        ) => {
            let (7, 2, 1, 0, 8, v) = read.indexed_cmp? else {
                return None;
            };
            if !ordinary(test)
                || !matches!(&test.action,Action::Assign(None,64,Bin(And,a,b),true) if **a==RegIn(6)&&a==b)
                || !branch(guard, 4, *empty)
                || !zero(z0, 0)
                || !zero(z2, 2)
                || !ordinary(read)
                || !branch(found, 4, *hit)
                || !inc(next, 2)
                || !compare(cmp, 64, 6, RegIn(2))
                || !branch(back, 5, *head)
                || !copy(end, 2, 6)
                || !ret(r1)
                || !zero(e2, 2)
                || !zero(e0, 0)
                || !ret(r2)
                || !one(tag)
                || !ret(r3)
            {
                return None;
            }
            v
        }
        (
            0,
            [(_, guard), (_, len), (_, ptr), (_, idx), (_, tag), (head, read), (_, test), (_, found), (_, next), (_, cmp), (_, back), (_, end), (_, size), (hit, r1), (empty, z), (_, r2)],
        ) => {
            let Load {
                base,
                index: Some((1, 1)),
                offset: 0,
                post: 0,
                bits: 8,
                dst,
                pair: None,
                op: None,
            } = read.load?
            else {
                return None;
            };
            let Action::Assign(Some(count), 64, _, false) = len.action else {
                return None;
            };
            let Action::Assign(None, 32, Bin(Sub, _, c), true) = &test.action else {
                return None;
            };
            let K(v) = **c else { return None };
            if !matches!(guard.action, Action::Zero(1, 64, true))
                || !matches!(guard.flow,Flow::Branch(_,t) if t==*empty)
                || ![base, dst, count].iter().all(|r| (2..=17).contains(r))
                || base == count
                || base == dst
                || count == dst
                || !copy(len, count, 1)
                || !copy(ptr, base, 0)
                || !zero(idx, 1)
                || !one(tag)
                || !ordinary(read)
                || !compare(test, 32, dst, K(v))
                || !branch(found, 4, *hit)
                || !inc(next, 1)
                || !compare(cmp, 64, count, RegIn(1))
                || !branch(back, 5, *head)
                || !zero(end, 0)
                || !copy(size, 1, count)
                || !ret(r1)
                || !zero(z, 0)
                || !ret(r2)
            {
                return None;
            }
            v
        }
        _ => return None,
    };
    let byte = u8::try_from(value).ok()?;
    Some(format!(
        "(data: &[u8]) -> Option<usize> {{\n    data.iter().position(|&byte| byte == {byte})\n}}\n"
    ))
}

fn constant_get(g: &Graph, abi: u8) -> Option<String> {
    if abi != 1 {
        return None;
    }
    let ops = g.map.iter().map(|(&pc, i)| (pc, i)).collect::<Vec<_>>();
    let [(_, cmp), (_, guard), (_, read), (target, check), (_, tag), (_, ret)] = ops.as_slice()
    else {
        return None;
    };
    let Load {
        base: 7,
        index: None,
        offset,
        post: 0,
        bits: bits @ (8 | 16 | 32),
        dst: 2,
        pair: None,
        op: None,
    } = read.load?
    else {
        return None;
    };
    let size = i64::from(bits / 8);
    if offset < 0 || offset % size != 0 {
        return None;
    }
    let idx = (offset / size) as u64;
    let bound = K(idx + 1);
    if !compare(cmp, 64, 6, bound.clone())
        || !branch(guard, 2, *target)
        || !ordinary(read)
        || !compare(check, 64, 6, bound)
        || tag.predicate != Some((0, 3))
        || !ordinary(tag)
        || !matches!(ret.flow, Flow::Return)
    {
        return None;
    }
    Some(format!(
        "(data: &[u{bits}]) -> Option<u{bits}> {{\n    data.get({idx}).copied()\n}}\n"
    ))
}

fn bit_test(g: &Graph, abi: u8) -> Option<String> {
    if abi != 1 || g.map.len() != 3 {
        return None;
    }
    let mut ops = g.map.values();
    let (test, set, ret) = (ops.next()?, ops.next()?, ops.next()?);
    if !ordinary(test) || !ordinary(set) || !matches!(ret.flow, Flow::Return) {
        return None;
    }
    let (7, mask_value @ 1..=0xffff_ffff) = test.tested_bits? else {
        return None;
    };
    let (0, k @ (4 | 5)) = set.predicate? else {
        return None;
    };
    let op = if k == 4 { "==" } else { "!=" };
    Some(format!(
        "(x: u32) -> bool {{\n    x & {mask_value:#x} {op} 0\n}}\n"
    ))
}

pub(super) fn recover(g: &Graph, abi: u8) -> Option<String> {
    if let Some(code) = bit_test(g, abi) {
        return Some(code);
    }
    if g.map.len() > 30 || !g.map.values().any(|i| matches!(i.flow, Flow::Branch(..))) {
        return None;
    }
    if let Some(code) = position(g, abi).or_else(|| constant_get(g, abi)) {
        return Some(code);
    }
    let has_end = g
        .map
        .values()
        .any(|i| i.load.is_some_and(|l| l.offset < 0) || i.indexed_cmp.is_some_and(|l| l.3 < 0));
    if has_end {
        if let Some(s) = last(g, abi) {
            return Some(s);
        }
        if abi != 2 {
            return suffix(g, abi);
        }
    }
    if abi == 0 {
        arm_scan(g)
    } else {
        scan(g, abi)
    }
}
