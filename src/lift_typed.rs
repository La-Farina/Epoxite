//! Richer source types and structured code only when an entire path matches.
use super::*;
#[path = "lift_packed.rs"]
mod packed;
#[path = "lift_unroll.rs"]
mod unroll;
#[path = "lift_query.rs"]
mod query;

pub(super) fn recover(im: &Image, g: &Graph) -> Option<String> {
    if g.map.len() > 180 {
        return None;
    }
    if let Some(result)=query::recover(g,im.abi) {return Some(result)}
    if g.map.values().any(|i| i.predicate.is_some()) {
        return predicate(g, im.abi, 32).or_else(|| predicate(g, im.abi, 64));
    }
    if g.map.values().any(|i| i.vector.is_some()) {
        return lanes(g, im.abi).or_else(|| packed::recover(g, im.abi));
    }
    if g.map.values().any(|i| i.load.is_some()) {
        if im.abi == 1 && g.map.values().filter(|i| i.load.is_some()).count() >= 3 {
            if let Some(code) = unroll::slice(g) {
                return Some(code);
            }
        }
        return fixed(g, im.abi)
            .or_else(|| fold(g, im.abi))
            .or_else(|| fixed_loop(g, im.abi));
    }
    if g.map
        .values()
        .filter(|i| matches!(i.flow, Flow::Branch(..)))
        .count()
        >= 4
    {
        if im.abi == 1 {
            if let Some(code) = unroll::grid(g) {
                return Some(code);
            }
        }
        if let Some(s) = nested(g, im.abi) {
            return Some(s);
        }
    }
    constant_string(im, g)
}

fn constant_string(im: &Image, g: &Graph) -> Option<String> {
    if im.b.raw || g.map.len() > 8 {
        return None;
    }
    let mut address = None;
    for i in g.map.values() {
        match i.flow {
            Flow::Next if matches!(i.action, Action::Nop) => (),
            Flow::Next if i.written == [0] => {
                let (_, addr) = i.known?;
                if im.abi != 0 && i.pc_address.is_none() && read(&im.b.data, 16, 2) != Some(2) {
                    return None;
                }
                if !matches!(i.action, Action::Assign(_, _, _, false)) && i.pc_address.is_none() {
                    return None;
                }
                address = Some(addr);
            }
            Flow::Return => {
                let s = im.readonly_string(address?)?;
                if s.is_empty()
                    || s.chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
                {
                    return None;
                }
                return Some(format!("() -> &'static str {{\n    {s:?}\n}}\n"));
            }
            _ => return None,
        }
    }
    None
}

// A subtract followed by an unsigned comparison tests a closed interval
// when the upper bound does not wrap.
fn interval(t: &Test, w: u8) -> Option<String> {
    if t.signed {
        return None;
    }
    let (Bin(Sub, a, b), K(end)) = (&t.a, &t.b) else {
        return None;
    };
    let (Arg(0), K(first)) = (a.as_ref(), b.as_ref()) else {
        return None;
    };
    let span = match t.op {
        "<" | ">=" => end.checked_sub(1)?,
        "<=" | ">" => *end,
        _ => return None,
    };
    let last = first.checked_add(span)?;
    if last > mask(w) {
        return None;
    }
    let invert = if matches!(t.op, ">=" | ">") { "!" } else { "" };
    Some(format!(
        "(x: u{w}) -> bool {{\n    {invert}({first}..={last}).contains(&x)\n}}\n"
    ))
}
// Extract min/max from a selection of its own two comparison operands.
fn extrema(e: &E) -> Option<(bool, bool, &E, &E)> {
    let Pick(t, a, b) = e else { return None };
    let less = match t.op {
        "<" | "<=" => true,
        ">" | ">=" => false,
        _ => return None,
    };
    let min = if *a.as_ref() == t.a && *b.as_ref() == t.b {
        less
    } else if *a.as_ref() == t.b && *b.as_ref() == t.a {
        !less
    } else {
        return None;
    };
    Some((min, t.signed, a, b))
}
fn bound(e: &E) -> Option<(bool, bool, &E, u64)> {
    let (min, signed, a, b) = extrema(e)?;
    match (a, b) {
        (x, K(limit)) | (K(limit), x) => Some((min, signed, x, *limit)),
        _ => None,
    }
}
pub(super) fn scalar(e: &E, w: u8) -> Option<String> {
    let Pick(t, a, b) = e else { return None };
    if !t.signed && matches!((&t.a, &t.b), (Arg(0), Arg(1)) | (Arg(1), Arg(0))) {
        let sub = binary(Sub, t.a.clone(), t.b.clone());
        let rev = binary(Sub, t.b.clone(), t.a.clone());
        let diff = match t.op {
            "<" | "<=" => **a == rev && **b == sub,
            ">" | ">=" => **a == sub && **b == rev,
            _ => false,
        };
        if diff {
            return Some(format!(
                "(x: u{w}, y: u{w}) -> u{w} {{\n    x.abs_diff(y)\n}}\n"
            ));
        }
    }
    let (min, signed, l, r) = extrema(e)?;
    let ty = if signed { "i" } else { "u" };
    let method = if min { "min" } else { "max" };
    if matches!((l, r), (Arg(0), Arg(1)) | (Arg(1), Arg(0))) {
        return Some(format!(
            "(x: {ty}{w}, y: {ty}{w}) -> {ty}{w} {{\n    x.{method}(y)\n}}\n"
        ));
    }
    let (_, _, inner, limit) = bound(e)?;
    let cast = |n: u64| {
        if !signed {
            n as i128
        } else if w == 32 {
            n as i32 as i128
        } else {
            n as i64 as i128
        }
    };
    let expr = if *inner == Arg(0) {
        format!("x.{method}({})", cast(limit))
    } else {
        let (second, sign, x, k) = bound(inner)?;
        if sign != signed || min == second || *x != Arg(0) {
            return None;
        }
        let (lo, hi) = if min {
            (cast(k), cast(limit))
        } else {
            (cast(limit), cast(k))
        };
        if lo > hi {
            return None;
        }
        format!("x.clamp({lo}, {hi})")
    };
    Some(format!("(x: {ty}{w}) -> {ty}{w} {{\n    {expr}\n}}\n"))
}
fn predicate(g: &Graph, abi: u8, w: u8) -> Option<String> {
    let mut s = State::new(abi, w);
    let mut predicate = None;
    for i in g.map.values() {
        if matches!(i.flow, Flow::Return) && s.stack.is_empty() {
            let t: Test = predicate?;
            if let Some(sig) = interval(&t, w) {
                return Some(sig);
            }
            // The final CSET or SETcc materializes a predicate, even if a
            // mask, rotation or other unsigned computation precedes the test.
            if !t.signed && (!matches!(t.a,Arg(_) | K(_)) || !matches!(t.b,Arg(_) | K(_))) {
                if t.a.size()+t.b.size()>64 {return None}
                let mut p=Printer{w,labels:BTreeMap::new(),used:BTreeSet::new()};
                let (a,b)=(p.value(&t.a,true)?,p.value(&t.b,true)?);
                if p.used!=BTreeSet::from([0]) {return None}
                return Some(format!("(x: u{w}) -> bool {{\n    {a} {} {b}\n}}\n", t.op));
            }
            let ty = if t.signed { "i" } else { "u" };
            let mut max = None;
            let mut operand = |e: &E| -> Option<String> {
                match *e {
                    Arg(k) => {
                        max = Some(k.max(max.unwrap_or(0)));
                        Some(
                            ["x", "y", "z", "p", "q", "r", "s", "t"]
                                .get(k as usize)?
                                .to_string(),
                        )
                    }
                    K(x) => Some(if t.signed {
                        if w == 32 {
                            (x as i32).to_string()
                        } else {
                            (x as i64).to_string()
                        }
                    } else {
                        x.to_string()
                    }),
                    _ => None,
                }
            };
            let (a, b) = (operand(&t.a)?, operand(&t.b)?);
            let args = ["x", "y", "z", "p", "q", "r", "s", "t"][..=max? as usize]
                .iter()
                .map(|name| {
                    let prefix = if *name == a || *name == b { "" } else { "_" };
                    format!("{prefix}{name}: {ty}{w}")
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Some(format!("({args}) -> bool {{\n    {a} {} {b}\n}}\n", t.op));
        }
        if !matches!(i.flow, Flow::Next) || predicate.is_some() {
            return None;
        }
        if let Some((0, k)) = i.predicate {
            predicate = Some(s.test(k)?)
        } else {
            s.run(i)?
        }
    }
    None
}

// Partition the full integer domain at every comparison boundary, including
// the sign change. Every path is constant within one partition. Fold only
// when all non-singleton ranges have the same default expression.
fn cases<'a>(e: &'a E, w: u8) -> Option<(E, Vec<(u64, &'a E)>, &'a E)> {
    let Pick(t, ..) = e else { return None };
    let x = &t.a;
    if !matches!(x, Arg(_)) {
        return None;
    }
    let mut cuts = BTreeSet::from([0u128, 1u128 << (w - 1), 1u128 << w]);
    let mut todo = vec![e];
    while let Some(node) = todo.pop() {
        if let Pick(t, a, b) = node {
            if t.a != *x {
                return None;
            }
            let K(k) = t.b else { return None };
            if k > mask(w) {
                return None;
            }
            cuts.insert(k as u128);
            cuts.insert(k as u128 + 1);
            todo.push(a);
            todo.push(b)
        }
    }
    let cuts = cuts.into_iter().collect::<Vec<_>>();
    let mut other = None;
    let mut list = vec![];
    for span in cuts.windows(2) {
        let key = span[0] as u64;
        let mut leaf = e;
        while let Pick(t, a, b) = leaf {
            let K(k) = t.b else { return None };
            let flip = if t.signed { 1u64 << (w - 1) } else { 0 };
            let (n, c) = (key ^ flip, k ^ flip);
            let ok = match t.op {
                "==" => n == c,
                "!=" => n != c,
                "<" => n < c,
                ">" => n > c,
                ">=" => n >= c,
                "<=" => n <= c,
                _ => return None,
            };
            leaf = if ok { a } else { b }
        }
        if span[1] - span[0] == 1 {
            list.push((key, leaf))
        } else if other.replace(leaf).is_some_and(|v| v != leaf) {
            return None;
        }
    }
    let default = other?;
    list.retain(|(_, v)| *v != default);
    (list.len() >= 2).then_some((x.clone(), list, default))
}
pub(super) fn decision(p: &mut Printer, e: &E) -> Option<String> {
    let Pick(_, a, b) = e else { return None };
    if let Some((key, arms, default)) = cases(e, p.w) {
        let mut code = format!("match {} {{\n", p.value(&key, false)?);
        for (k, v) in arms {
            let value = if let K(n) = v {
                n.to_string()
            } else {
                p.value(v, false)?
            };
            writeln!(code, "        {k} => {value},").ok()?
        }
        write!(code, "        _ => {},\n    }}", p.value(default, false)?).ok()?;
        return Some(code);
    }
    if !matches!(**a, Pick(..)) && !matches!(**b, Pick(..)) {
        return None;
    }
    fn emit(p: &mut Printer, e: &E, pad: &str) -> Option<String> {
        let Pick(t, a, b) = e else {
            return p.value(e, false);
        };
        let x = p.value(&t.a, true)?;
        let y = match t.b {
            K(n) if !t.signed && matches!(t.a, Arg(_)) => n.to_string(),
            _ => p.value(&t.b, true)?,
        };
        let cmp = if t.signed {
            format!("({x} as i{}) {} ({y} as i{})", p.w, t.op, p.w)
        } else {
            format!("{x} {} {y}", t.op)
        };
        let next = format!("{pad}    ");
        let yes = emit(p, a, &next)?;
        let no = if matches!(**b, Pick(..)) {
            emit(p, b, pad)?
        } else {
            format!("{{\n{next}{}\n{pad}}}", emit(p, b, &next)?)
        };
        Some(format!("if {cmp} {{\n{next}{yes}\n{pad}}} else {no}"))
    }
    emit(p, e, "    ")
}

fn printer() -> Printer {
    Printer {
        w: 32,
        labels: BTreeMap::new(),
        used: BTreeSet::new(),
    }
}
fn fixed(g: &Graph, abi: u8) -> Option<String> {
    let mut s = State::new(abi, 32);
    let mut p = printer();
    let mut width = None;
    let mut indexed = false;
    let mut len = 0;
    for i in g.map.values() {
        if matches!(i.flow, Flow::Return) && s.stack.is_empty() {
            let out = s.get(0)?;
            let w = width?;
            if len == 1 && out == Local(0, 0) {
                let (sig, index) = if indexed {
                    (", index: usize", "index")
                } else {
                    ("", "0")
                };
                return Some(format!(
                    "(data: &[u{w}]{sig}) -> Option<u{w}> {{\n    data.get({index}).copied()\n}}\n"
                ));
            }
            if indexed || w != 32 || len < 2 {
                return None;
            }
            if (4..128).contains(&len) && summands(&out) == Some((1u128 << len) - 1) {
                return Some(array_sum(len));
            }
            fn xor_set(e: &E) -> Option<u128> {
                match e {
                    Local(0, k) => Some(1u128 << k),
                    Bin(Xor, l, r) => merge(xor_set(l)?, xor_set(r)?),
                    _ => None,
                }
            }
            if (4..128).contains(&len) && xor_set(&out) == Some((1u128 << len) - 1) {
                return Some(format!("(data: &[u32; {len}]) -> u32 {{\n    data.iter().fold(0, |acc, &item| acc ^ item)\n}}\n"));
            }
            let expr = p.value(&out, false)?;
            if !p.used.is_empty() || !expr.contains("data[") {
                return None;
            }
            return Some(format!("(data: &[u32; {len}]) -> u32 {{\n    {expr}\n}}\n"));
        }
        if !matches!(i.flow, Flow::Next) {
            return None;
        }
        if let Some(l) = i.load {
            if !matches!(l.bits, 8 | 16 | 32 | 64) {
                return None;
            }
            let bytes = i64::from(l.bits / 8);
            if indexed
                || s.get(l.base)? != Arg(0)
                || l.post != 0
                || l.offset < 0
                || l.offset % bytes != 0
                || width.replace(l.bits).is_some_and(|w| w != l.bits)
            {
                return None;
            }
            if let Some((r, scale)) = l.index {
                if len != 0 || l.offset != 0 || scale != bytes as u64 || s.get(r)? != Arg(1) {
                    return None;
                }
                indexed = true;
            }
            for (j, dst) in [Some(l.dst), l.pair].into_iter().flatten().enumerate() {
                let idx = (l.offset / bytes) as usize + j;
                if idx >= 128 || (abi != 0 && dst == 4) {
                    return None;
                }
                len = len.max(idx + 1);
                let key = Local(0, idx as u8);
                p.labels.insert(key.clone(), format!("data[{idx}]"));
                s.regs[dst as usize] = Some(if let Some(op) = l.op {
                    simplify(op, s.get(dst)?, key, 32)
                } else {
                    key
                });
            }
            s.flags = None;
        } else {
            if !matches!(
                i.action,
                Action::Assign(..) | Action::Nop | Action::Push(_) | Action::Pop(_)
            ) {
                return None;
            }
            s.run(i)?;
            if abi != 2 {
                // A 32-bit copy cannot carry a full-width address or index.
                for &r in &i.written {
                    if matches!(s.get(r), Some(Arg(0 | 1))) {
                        return None;
                    }
                }
            }
        }
    }
    None
}

fn step(s: &mut State, i: &Inst) -> Option<()> {
    match i.action {
        Action::Assign(_, w @ (32 | 64), _, _) | Action::Zero(_, w @ (32 | 64), _) => s.w = w,
        Action::Nop | Action::Push(_) | Action::Pop(_) => (),
        _ => return None,
    }
    s.run(i)
}
fn finish(g: &Graph, mut pc: u64, mut s: State) -> Option<E> {
    for _ in 0..24 {
        let i = g.map.get(&pc)?;
        step(&mut s, i)?;
        match i.flow {
            Flow::Return if s.stack.is_empty() => return s.get(0),
            Flow::Next => pc = i.next,
            Flow::Jump(t) => pc = t,
            _ => return None,
        }
    }
    None
}
fn guard(g: &Graph, mut pc: u64, s: &mut State, arg: u8, w: u8) -> Option<(u64, u64, u64)> {
    for _ in 0..32 {
        let i = g.map.get(&pc)?;
        step(s, i)?;
        match &i.flow {
            Flow::Branch(c, t) => {
                let test = s.branch(i, c)?;
                if s.w != w || test.a != Arg(arg) || test.b != K(0) {
                    return None;
                }
                return match test.op {
                    "==" => Some((pc, *t, i.next)),
                    "!=" => Some((pc, i.next, *t)),
                    _ => None,
                };
            }
            Flow::Next => pc = i.next,
            Flow::Jump(t) => pc = *t,
            _ => return None,
        }
    }
    None
}
fn before(g: &Graph, mut pc: u64, head: u64, s: &mut State) -> Option<()> {
    for _ in 0..40 {
        if pc == head {
            return Some(());
        }
        let i = g.map.get(&pc)?;
        step(s, i)?;
        pc = match i.flow {
            Flow::Next => i.next,
            Flow::Jump(t) => t,
            _ => return None,
        };
    }
    None
}
fn only_locals(expr: &E, allowed: &[E]) -> bool {
    let mut ok = true;
    expr.leaves(&mut |v| {
        if !matches!(v, K(_)) && !allowed.contains(v) {
            ok = false
        }
    });
    ok
}
fn fold(g: &Graph, abi: u8) -> Option<String> {
    if g.map
        .values()
        .filter(|i| matches!(i.flow, Flow::Branch(..)))
        .count()
        != 2
    {
        return None;
    }
    let ptr = if abi == 2 { 32 } else { 64 };
    let mut s = State::new(abi, 32);
    let (_, zero, hot) = guard(g, g.start, &mut s, 1, ptr)?;
    let K(seed) = finish(g, zero, s.clone())? else {
        return None;
    };
    let (&last, tail) = g
        .map
        .iter()
        .find(|&(&at, i)| matches!(&i.flow,Flow::Branch(c,t) if *t<at && condition(c)==Some(5)))?;
    let Flow::Branch(_, head) = tail.flow else {
        return None;
    };
    before(g, hot, head, &mut s)?;
    let body = g.map.range(head..=last).map(|(_, i)| i).collect::<Vec<_>>();
    let mut loads = body.iter().filter_map(|i| i.load);
    let l = loads.next()?;
    if loads.next().is_some()
        || !matches!(l.bits, 8 | 16 | 32)
        || l.pair.is_some()
        || s.get(l.base)? != Arg(0)
        || l.dst == l.base
        || (abi != 0 && l.dst == 4)
    {
        return None;
    }
    let stride = u64::from(l.bits / 8);
    // GCC also walks an advancing pointer to an invariant end address.
    let end = simplify(Add, Arg(0), simplify(Mul, Arg(1), K(stride), ptr), ptr);
    let limit = s
        .regs
        .iter()
        .position(|v| v.as_ref() == Some(&end))
        .filter(|_| l.index.is_none());
    let cnt = limit.or_else(|| s.regs.iter().position(|v| *v == Some(Arg(1))))? as u8;
    if l.offset != 0 && (limit.is_none() || l.offset != -(stride as i64)) {
        return None;
    }
    let mut changed = BTreeSet::new();
    for i in &body {
        changed.extend(i.written.iter().copied())
    }
    let acc = Local(1, 0);
    let item = Local(1, 1);
    let cur = Local(1, 2);
    let addr = Local(1, 3);
    let len = Local(1, 4);
    let mut results = vec![];
    for &r in &changed {
        if s.get(r) != Some(K(seed)) || l.index.is_some_and(|(k, _)| r == k) {
            continue;
        }
        let attempt = || -> Option<E> {
            let mut t = s.clone();
            t.flags = None;
            for &d in &changed {
                t.regs[d as usize] = None
            }
            t.regs[r as usize] = Some(acc.clone());
            t.regs[cnt as usize] = Some(len.clone());
            t.regs[l.base as usize] = Some(addr.clone());
            if let Some((ix, scale)) = l.index {
                if scale != stride || s.get(ix)? != K(0) {
                    return None;
                }
                t.regs[ix as usize] = Some(cur.clone())
            }
            for i in &body {
                if !matches!(i.flow, Flow::Next) && i.next != tail.next {
                    return None;
                }
                if i.load.is_some() {
                    let wanted = if l.offset == 0 {
                        addr.clone()
                    } else {
                        binary(Add, addr.clone(), K(stride))
                    };
                    if t.get(l.base)? != wanted || l.post != 0 && l.post != stride as i64 {
                        return None;
                    }
                    if let Some((k, _)) = l.index {
                        if t.get(k)? != cur {
                            return None;
                        }
                    }
                    t.regs[l.dst as usize] = Some(if let Some(op) = l.op {
                        t.flags = None;
                        simplify(op, t.get(l.dst)?, item.clone(), 32)
                    } else {
                        item.clone()
                    });
                    if l.post != 0 {
                        t.regs[l.base as usize] = Some(binary(Add, addr.clone(), K(stride)))
                    }
                } else {
                    if matches!(i.action, Action::Push(_) | Action::Pop(_)) {
                        return None;
                    }
                    if let Action::Assign(_, w, ref e, _) = i.action {
                        let requires_ptr = set_of(e).iter().any(|&k| {
                            t.get(k).is_some_and(|x| {
                                let mut pointer = false;
                                x.leaves(&mut |v| pointer |= *v == cur || *v == addr || *v == len);
                                pointer
                            })
                        });
                        if requires_ptr && w != ptr {
                            return None;
                        }
                        if w == 64
                            && set_of(e).iter().any(|&k| {
                                t.get(k).is_some_and(|x| {
                                    only_locals(&x, &[acc.clone(), item.clone()])
                                        && !matches!(x, K(_))
                                })
                            })
                        {
                            return None;
                        }
                    }
                    step(&mut t, i)?
                }
            }
            let flags = t.flags.as_ref()?.1.clone();
            if let Some((k, _)) = l.index {
                let next = binary(Add, cur.clone(), K(1));
                if t.get(k)? != next
                    || t.get(l.base)? != addr
                    || t.get(cnt)? != len
                    || (flags != binary(Sub, next.clone(), len.clone())
                        && flags != binary(Sub, len.clone(), next))
                {
                    return None;
                }
            } else if limit.is_some() {
                let next = binary(Add, addr.clone(), K(stride));
                if t.get(l.base)? != next
                    || t.get(cnt)? != len
                    || (flags != binary(Sub, next.clone(), len.clone())
                        && flags != binary(Sub, len.clone(), next))
                {
                    return None;
                }
            } else {
                let next = binary(Sub, len.clone(), K(1));
                if t.get(l.base)? != binary(Add, addr.clone(), K(stride))
                    || t.get(cnt)? != next
                    || flags != next
                {
                    return None;
                }
            }
            let expr = t.get(r)?;
            if !only_locals(&expr, &[acc.clone(), item.clone()]) || finish(g, tail.next, t)? != expr
            {
                return None;
            }
            Some(expr)
        };
        if let Some(e) = attempt() {
            results.push(e)
        }
    }
    if results.len() != 1 {
        return None;
    }
    if seed == 0
        && l.bits == 32
        && (results[0] == binary(Add, acc.clone(), item.clone())
            || results[0] == binary(Add, item.clone(), acc.clone()))
    {
        return Some(
            "(data: &[u32]) -> u32 {\n    data.iter().copied().fold(0, u32::wrapping_add)\n}\n"
                .into(),
        );
    }
    let mut p = printer();
    p.labels.insert(acc, "value".into());
    p.labels.insert(
        item,
        if l.bits == 32 {
            "item".into()
        } else {
            "u32::from(item)".into()
        },
    );
    let step = p.value(&results[0], false)?;
    if !step.contains("item") {
        return None;
    }
    Some(format!("(data: &[u{}]) -> u32 {{\n    let mut value = {seed}u32;\n    for &item in data {{\n        value = {step};\n    }}\n    value\n}}\n",l.bits))
}
// Check both empty dimensions and the back edges of a counted loop nest.
// A single accumulator can flow into and out of the inner loop.
fn nested(g: &Graph, abi: u8) -> Option<String> {
    if g.map
        .values()
        .filter(|i| matches!(i.flow, Flow::Branch(..)))
        .count()
        != 4
        || g.map
            .values()
            .any(|i| matches!(i.action, Action::Assign(_, 64, ..) | Action::Zero(_, 64, _)))
    {
        return None;
    }
    let mut entry = State::new(abi, 32);
    let (_, empty, outer) = guard(g, g.start, &mut entry, 0, 32)?;
    let K(seed) = finish(g, empty, entry.clone())? else {
        return None;
    };
    let (guard_pc, cold, mut hot) = guard(g, outer, &mut entry, 1, 32)?;
    // With loop-invariant guard hoisting, both zero lengths leave via
    // a common exit and the outer back edge bypasses the zero check.
    let hoisted = finish(g, cold, entry.clone()) == Some(K(seed));
    if hoisted {
        let outer_head = g
            .map
            .iter()
            .filter_map(|(&pc, i)| match &i.flow {
                Flow::Branch(c, t) if *t < pc && *t >= hot && condition(c) == Some(5) => Some(*t),
                _ => None,
            })
            .min()?;
        before(g, hot, outer_head, &mut entry)?;
        hot = outer_head;
    }
    let (&last,branch)=g.map.iter().find(|&(&pc,i)|matches!(&i.flow,Flow::Branch(c,t) if *t<pc && *t>=hot && condition(c)==Some(5)))?;
    let Flow::Branch(_, head) = branch.flow else {
        return None;
    };
    let acc = Local(0, 1);
    let index = Local(0, 2);
    let new = Local(0, 3);
    let mut solutions = vec![];
    for ctr in 0..32u8 {
        if entry.get(ctr) != Some(K(0)) {
            continue;
        }
        for dest in 0..32u8 {
            if dest == ctr || entry.get(dest) != Some(K(seed)) {
                continue;
            }
            let attempt = || -> Option<E> {
                let mut s = entry.clone();
                for r in 0..32 {
                    if !matches!(s.regs[r], Some(Arg(0 | 1))) {
                        s.regs[r] = None
                    }
                }
                s.regs[ctr as usize] = Some(index.clone());
                s.regs[dest as usize] = Some(acc.clone());
                s.flags = None;
                let transition = |mut pc: u64, mut t: State, expected: E| -> Option<()> {
                    for _ in 0..32 {
                        let i = g.map.get(&pc)?;
                        if matches!(i.action, Action::Push(_) | Action::Pop(_)) {
                            return None;
                        }
                        t.run(i)?;
                        match &i.flow {
                            Flow::Next => pc = i.next,
                            Flow::Jump(a) => pc = *a,
                            Flow::Branch(c, a) => {
                                let test = t.branch(i, c)?;
                                let next = binary(Add, index.clone(), K(1));
                                if !((test.a == next && test.b == Arg(0))
                                    || (test.b == next && test.a == Arg(0)))
                                {
                                    return None;
                                }
                                let (exit, back) = match test.op {
                                    "==" => (*a, i.next),
                                    "!=" => (i.next, *a),
                                    _ => return None,
                                };
                                if finish(g, exit, t.clone())? != expected {
                                    return None;
                                }
                                let (site, z, h) = if hoisted {
                                    if back != hot {
                                        return None;
                                    }
                                    (guard_pc, cold, hot)
                                } else {
                                    guard(g, back, &mut t, 1, 32)?
                                };
                                if (site, z, h) != (guard_pc, cold, hot)
                                    || t.stack != s.stack
                                    || t.get(ctr)? != next
                                    || t.get(dest)? != expected
                                {
                                    return None;
                                }
                                for r in 0..32 {
                                    if matches!(s.regs[r], Some(Arg(_))) && s.regs[r] != t.regs[r] {
                                        return None;
                                    }
                                }
                                return Some(());
                            }
                            _ => return None,
                        }
                    }
                    None
                };
                if !hoisted {
                    transition(cold, s.clone(), acc.clone())?;
                }
                let mut inner = s.clone();
                before(g, hot, head, &mut inner)?;
                let l = loop_body(g, head, last, &mut inner)?;
                if l.vars.len() != 1
                    || l.count != Arg(1)
                    || l.init != [acc.clone()]
                    || l.down
                    || l.stride != 1
                    || l.guard.is_some()
                {
                    return None;
                }
                let token = Local(l.id, l.vars[0]);
                let expr = l.step[0].map(
                    &|v| {
                        if *v == token {
                            Some(acc.clone())
                        } else {
                            Some(v.clone())
                        }
                    },
                    32,
                )?;
                if !only_locals(&expr, &[Index, index.clone(), acc.clone()]) {
                    return None;
                }
                for v in inner.regs.iter_mut().flatten() {
                    if *v == token {
                        *v = new.clone()
                    }
                }
                transition(branch.next, inner, new.clone())?;
                Some(expr)
            };
            if let Some(e) = attempt() {
                solutions.push(e)
            }
        }
    }
    if solutions.len() != 1 {
        return None;
    }
    let mut p = printer();
    p.labels.insert(acc, "value".into());
    p.labels.insert(index, "i".into());
    p.labels.insert(Index, "j".into());
    let expr = p.value(&solutions[0], false)?;
    Some(format!("(n: u32, m: u32) -> u32 {{\n    let mut value = {seed}u32;\n    for i in 0..n {{\n        for j in 0..m {{\n            value = {expr};\n        }}\n    }}\n    value\n}}\n"))
}

fn array_sum(n: usize) -> String {
    format!(
        "(data: &[u32; {n}]) -> u32 {{\n    data.iter().copied().fold(0, u32::wrapping_add)\n}}\n"
    )
}
fn merge(a: u128, b: u128) -> Option<u128> {
    (a & b == 0).then_some(a | b)
}
fn summands(e: &E) -> Option<u128> {
    match e {
        Local(0, k) => Some(1u128 << k),
        Bin(Add, a, b) => merge(summands(a)?, summands(b)?),
        _ => None,
    }
}
// Prove a packed addition or XOR by tracking precisely which input words reach
// each lane. Overlap, gaps or untracked operations invalidate the reduction.
fn lanes(g: &Graph, abi: u8) -> Option<String> {
    let mut s = State::new(abi, 32);
    let mut v: [Option<[Option<u128>; 4]>; 32] = [None; 32];
    let mut result = None;
    let mut width = 0;
    let mut logic = None;
    for i in g.map.values() {
        let k = match i.vector {
            Some(LaneOp::XorLanes(..)) => Xor,
            Some(LaneOp::Logic(_,_,_,k) | LaneOp::LogicPair(_,_,_,k)) => k,
            Some(LaneOp::Add(..) | LaneOp::Horizontal(..)) => Add,
            _ => continue,
        };
        if logic.replace(k).is_some_and(|prev|prev!=k) {return None;}
    }
    let op = logic?;
    let mut halves = [None; 32];
    let mut pairs = false;
    for i in g.map.values() {
        if matches!(i.flow, Flow::Return) && s.stack.is_empty() {
            if width > 0 && result? == (1u128 << width) - 1 {
                if op == Add {return Some(array_sum(width));}
                let (seed,symbol) = match op {
                    Xor => ("0","^"), And => ("u32::MAX","&"), Or => ("0","|"), _ => return None,
                };
                return Some(format!("(data: &[u32; {width}]) -> u32 {{\n    data.iter().fold({seed}, |acc, &item| acc {symbol} item)\n}}\n"));
            }
            return None;
        }
        if !matches!(i.flow, Flow::Next) || result.is_some() {
            return None;
        }
        match i.vector {
            Some(LaneOp::Load(d, b, off)) => {
                if s.get(b)? != Arg(0) || !(0..=488).contains(&off) || off % 4 != 0 {
                    return None;
                }
                let base = off as usize / 4;
                width = width.max(base + 4);
                v[d as usize] = Some(std::array::from_fn(|j| Some(1u128 << (base + j))));
            }
            Some(LaneOp::Pair(d, e, b, off, 0)) => {
                if s.get(b)? != Arg(0) || !(0..=472).contains(&off) || off % 4 != 0 {
                    return None;
                }
                let base = off as usize / 4;
                width = width.max(base + 8);
                for (ix, dst) in [d, e].into_iter().enumerate() {
                    v[dst as usize] =
                        Some(std::array::from_fn(|j| Some(1u128 << (base + ix * 4 + j))));
                }
            }
            Some(LaneOp::Horizontal(d, r)) => {
                let mut all = 0;
                for x in v[r as usize]? {
                    all = merge(all, x?)?
                }
                v[d as usize] = Some([Some(all), None, None, None])
            }
            Some(LaneOp::HighPair(d, r)) => {
                let a = v[r as usize]?;
                v[d as usize] = Some([a[2], a[3], None, None])
            }
            Some(LaneOp::ToPair(d, r)) if op!=Add => {
                let a = v[r as usize]?;
                halves[d as usize] = Some((a[0]?, a[1]?));
                pairs = true
            }
            None if pairs => match &i.action {
                Action::Assign(Some(d), 64, Shift(1, a, b), false) if **b == K(32) => {
                    let RegIn(r) = **a else { return None };
                    halves[*d as usize] = Some((halves[r as usize]?.1, 0))
                }
                Action::Assign(Some(0), 32, Bin(k, a, b), false) if *k==op => {
                    let (RegIn(l), RegIn(r)) = (a.as_ref(), b.as_ref()) else {
                        return None;
                    };
                    result = merge(halves[*l as usize]?.0, halves[*r as usize]?.0)
                }
                _ => return None,
            },
            Some(LaneOp::XorLanes(d, l, r, false) | LaneOp::LogicPair(d,l,r,_)) => {
                let (x, y) = (v[l as usize]?, v[r as usize]?);
                v[d as usize] = Some([merge(x[0]?, y[0]?), merge(x[1]?, y[1]?), None, None])
            }
            Some(LaneOp::Add(d, l, r) | LaneOp::XorLanes(d, l, r, true) | LaneOp::Logic(d,l,r,_)) => {
                let (x, y) = (v[l as usize]?, v[r as usize]?);
                v[d as usize] = Some(std::array::from_fn(|j| merge(x[j]?, y[j]?)));
            }
            Some(LaneOp::Shuffle(d, r, imm)) => {
                let x = v[r as usize]?;
                v[d as usize] = Some(std::array::from_fn(|j| {
                    x[usize::from((imm >> (2 * j)) & 3)]
                }));
            }
            Some(LaneOp::Low(0, r)) => result = v[r as usize]?[0],
            None if matches!(i.action, Action::Nop)
                || abi == 2 && matches!(i.action, Action::Assign(_, 32, _, _)) =>
            {
                s.run(i)?
            }
            _ => return None,
        }
    }
    None
}

// Prove a fixed-size reduction by following each actual constant index,
// including compilers which count negative byte offsets up to zero.
fn fixed_loop(g: &Graph, abi: u8) -> Option<String> {
    if g.map.len() > 40
        || g.map.values().filter(|i| i.load.is_some()).count() != 1
        || g.map
            .values()
            .filter(|i| matches!(i.flow, Flow::Branch(..)))
            .count()
            != 1
    {
        return None;
    }
    let (&last, tail) = g
        .map
        .iter()
        .find(|(_, i)| matches!(i.flow, Flow::Branch(..)))?;
    let Flow::Branch(c, head) = &tail.flow else {
        return None;
    };
    if *head >= last || condition(c) != Some(5) {
        return None;
    }
    let mut s = State::new(abi, 32);
    before(g, g.start, *head, &mut s)?;
    let mut index = 0;
    loop {
        let mut accessed = false;
        for (&pc, i) in g.map.range(*head..=last) {
            if pc != last && !matches!(i.flow, Flow::Next) {
                return None;
            }
            if let Some(l) = i.load {
                if l.bits != 32
                    || l.post != 0
                    || l.pair.is_some()
                    || s.get(l.base)? != Arg(0)
                    || abi != 0 && l.dst == 4
                {
                    return None;
                }
                let (ix, scale) = l.index?;
                let K(n) = s.get(ix)? else { return None };
                let offset = n.wrapping_mul(scale).wrapping_add_signed(l.offset)
                    & mask(if abi == 2 { 32 } else { 64 });
                if offset != index * 4 || index >= 48 {
                    return None;
                }
                let elem = Local(0, index as u8);
                s.regs[l.dst as usize] = Some(if let Some(op) = l.op {
                    s.flags = None;
                    simplify(op, s.get(l.dst)?, elem, 32)
                } else {
                    elem
                });
                accessed = true;
            } else {
                if matches!(i.action, Action::Push(_) | Action::Pop(_)) {
                    return None;
                }
                step(&mut s, i)?
            }
        }
        if !accessed {
            return None;
        }
        index += 1;
        let K(diff) = s.flags.as_ref()?.1 else {
            return None;
        };
        if diff == 0 {
            break;
        }
    }
    let ret = finish(g, tail.next, s)?;
    if summands(&ret)? != (1u128 << index) - 1 {
        return None;
    }
    Some(array_sum(index as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn code(arch: &str, hex: &str) -> Option<String> {
        let bytes = crate::machine::parse(hex, false).unwrap();
        let b = crate::machine::input(std::path::Path::new("x.raw"), Some(arch), 0, Some(&bytes))
            .unwrap();
        let im = Image::new(&b, abi(&b)?);
        recover(&im, &decode(&im, &b.funcs[0]).ok()?)
    }
    #[test]
    fn typed_signedness() {
        for (arch, pos, neg) in [
            (
                "aarch64",
                "1fa80071e0279f1ac0035fd6",
                "1f00016be0a79f1ac0035fd6",
            ),
            ("x86", "837c24042a0f92c0c3", "8b4424043b4424080f9cc0c3"),
            ("x86_64", "83ff2a0f92c0c3", "39f70f9cc0c3"),
        ] {
            assert!(code(arch, pos).unwrap().contains("(x: u32) -> bool"));
            assert!(code(arch, neg)
                .unwrap()
                .contains("(x: i32, y: i32) -> bool"));
        }
        // SETcc is followed by a different return value.
        assert!(code("x86_64", "39f70f9cc031c0c3").is_none());
    }
    #[test]
    fn index_and_offset() {
        for (arch, get, array) in [
            (
                "aarch64",
                "00686138c0035fd6",
                "082440290a0840b92801080b00010a4ac0035fd6",
            ),
            (
                "x86",
                "8b4424088b4c24048a0401c3",
                "8b4c24048b41040301334108c3",
            ),
            ("x86_64", "8a0437c3", "8b47040307334708c3"),
        ] {
            assert!(code(arch, get)
                .unwrap()
                .contains("data.get(index).copied()"));
            assert!(code(arch, array).unwrap().contains("data: &[u32; 3]"));
        }
        assert!(code("x86_64", "8b47040307334707c3").is_none());
        assert!(code("x86_64", "89ff8a0437c3").is_none());
    }
    #[test]
    fn loop_must_read_the_expected_indices() {
        let sum = "31c031c903048f48ffc14883f90875f4c3";
        assert!(code("x86_64", sum).unwrap().contains("data: &[u32; 8]"));
        assert!(code("x86_64", &sum.replace("048f", "044f")).is_none());
        assert!(code("x86_64", &sum.replace("75f4", "74f4")).is_none());
        let hash = "b8070000004885f6741731c989c2c1e20501c20fb6040f48ffc131d04839ce75ebc3";
        assert!(code("x86_64", hash).unwrap().contains("for &item in data"));
        assert!(code("x86_64", &hash.replace("7417", "7517")).is_none());
        assert!(code("x86_64", &hash.replace("040f", "044f")).is_none());
    }
    #[test]
    fn end_pointer_must_match_element_width() {
        let sum = "4885f6741b488d14b731c00f1f44000003074883c7044839d775f5c30f1f400031c0c3";
        assert!(code("x86_64", sum).unwrap().contains("&[u32]"));
        assert!(code("x86_64", &sum.replace("c704", "c702")).is_none());
        assert!(code("x86_64", &sum.replace("14b7", "1477")).is_none());
    }
    #[test]
    fn folded_range_must_not_wrap() {
        let expr = |first| Test {
            a: binary(Sub, Arg(0), K(first)),
            b: K(89),
            op: "<=",
            signed: false,
        };
        assert!(interval(&expr(10), 32).unwrap().contains("10..=99"));
        assert!(interval(&expr(0xfffffff0), 32).is_none());
    }
    #[test]
    fn case_ranges_are_preserved() {
        let branch = |op, b, v, rest| {
            Pick(
                Box::new(Test {
                    a: Arg(0),
                    b: K(b),
                    signed: false,
                    op,
                }),
                Box::new(K(v)),
                Box::new(rest),
            )
        };
        let tree = branch("==", 1, 2, branch("==", 1000, 3, K(4)));
        assert!(decision(&mut printer(), &tree).unwrap().contains("match x"));
        let tree = branch("<", 5, 2, branch("==", 1000, 3, K(4)));
        assert!(cases(&tree, 32).is_none());
    }
}
